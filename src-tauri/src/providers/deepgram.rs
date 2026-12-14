//! Deepgram live streaming adapter, and its file service for stored recordings.
//! Docs: https://developers.deepgram.com/reference/speech-to-text/listen-streaming
//! and https://developers.deepgram.com/reference/speech-to-text/listen-pre-recorded

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Message};

use super::{
  languages, pcm_bytes, AudioMsg, FileTranscript, ModelInfo, ProviderDescriptor, ProviderError, StreamCtx, SttAdapter,
  SttEvent, SttOptions, TimedWord, SAMPLE_RATE,
};

pub type KeySource = Arc<dyn Fn() -> Option<String> + Send + Sync>;

pub const DEFAULT_MODEL: &str = "nova-3";

pub fn descriptor() -> ProviderDescriptor {
  ProviderDescriptor {
    id: "deepgram".into(),
    name: "Deepgram".into(),
    models: vec![
      ModelInfo {
        id: DEFAULT_MODEL.into(),
        name: "Nova-3".into(),
        languages: languages::DEEPGRAM_NOVA3.iter().map(|s| s.to_string()).collect(),
        keyterms: true,
      },
      ModelInfo {
        id: "nova-2".into(),
        name: "Nova-2".into(),
        languages: languages::DEEPGRAM_NOVA2.iter().map(|s| s.to_string()).collect(),
        keyterms: false,
      },
    ],
    default_model: DEFAULT_MODEL.into(),
    multi_key: false,
  }
}

pub struct Deepgram {
  key: KeySource,
  base_url: String,
  file_url: String,
}

impl Deepgram {
  pub fn new(key: KeySource) -> Self {
    Self {
      key,
      base_url: "wss://api.deepgram.com/v1/listen".into(),
      file_url: "https://api.deepgram.com/v1/listen".into(),
    }
  }

  #[cfg(test)]
  pub fn with_base_url(key: KeySource, base_url: String) -> Self {
    Self {
      key,
      base_url,
      file_url: "http://127.0.0.1:9/v1/listen".into(),
    }
  }

  #[cfg(test)]
  pub fn with_file_url(key: KeySource, file_url: String) -> Self {
    Self {
      key,
      base_url: "ws://127.0.0.1:9/v1/listen".into(),
      file_url,
    }
  }
}

/// Keyterm prompting (nova-3): repeated param, 500 token budget. Keep a safe subset.
fn keyterms(terms: &[String]) -> impl Iterator<Item = &String> {
  let mut budget = 0usize;
  terms.iter().take_while(move |term| {
    budget += term.split_whitespace().count() + 1;
    budget <= 400
  })
}

pub fn build_url(base: &str, o: &SttOptions) -> String {
  let mut url = url::Url::parse(base).expect("static base url");
  {
    let mut q = url.query_pairs_mut();
    q.append_pair("model", &o.model)
      .append_pair("language", &o.language)
      .append_pair("encoding", "linear16")
      .append_pair("sample_rate", &SAMPLE_RATE.to_string())
      .append_pair("channels", "1")
      .append_pair("interim_results", "true")
      .append_pair("punctuate", "true")
      .append_pair("smart_format", "true")
      .append_pair("endpointing", "300");
    for term in keyterms(&o.keyterms) {
      q.append_pair("keyterm", term);
    }
  }
  url.to_string()
}

/// The file service reads the format from the file itself, so only the transcript options go
/// in the query.
pub fn file_request_url(base: &str, o: &SttOptions) -> String {
  let mut url = url::Url::parse(base).expect("static base url");
  {
    let mut q = url.query_pairs_mut();
    q.append_pair("model", &o.model)
      .append_pair("language", &o.language)
      .append_pair("punctuate", "true")
      .append_pair("smart_format", "true");
    for term in keyterms(&o.keyterms) {
      q.append_pair("keyterm", term);
    }
  }
  url.to_string()
}

/// Every word of a file transcript with its time. `punctuated_word` carries the formatting;
/// joined with spaces, the words give back the transcript.
pub fn parse_file_words(v: &serde_json::Value) -> Result<Vec<TimedWord>, ProviderError> {
  let Some(channel) = v["results"]["channels"].get(0) else {
    return Err(ProviderError::Protocol("unexpected file response".into()));
  };
  let ms = |w: &serde_json::Value, field: &str| (w[field].as_f64().unwrap_or(0.0) * 1000.0).round() as i64;
  Ok(
    channel["alternatives"][0]["words"]
      .as_array()
      .map(|words| {
        words
          .iter()
          .filter_map(|w| {
            let text = w["punctuated_word"].as_str().or(w["word"].as_str())?.trim();
            (!text.is_empty()).then(|| TimedWord {
              start_ms: ms(w, "start"),
              end_ms: ms(w, "end"),
              text: text.to_string(),
            })
          })
          .collect()
      })
      .unwrap_or_default(),
  )
}

async fn transcribe_file(url: String, key: String, path: PathBuf) -> Result<Vec<TimedWord>, ProviderError> {
  let body = tokio::fs::read(&path)
    .await
    .map_err(|_| ProviderError::Protocol("could not read the recording".into()))?;
  let bytes = body.len() as u64;
  // Deepgram needs seconds for a long recording; most of this allows a slow upload (128 kbit/s).
  let limit = (Duration::from_secs(120) + Duration::from_secs(bytes / 16_000)).min(Duration::from_secs(20 * 60));
  let client = reqwest::Client::builder()
    .connect_timeout(Duration::from_secs(10))
    .timeout(limit)
    .redirect(reqwest::redirect::Policy::none())
    .build()
    .map_err(|_| ProviderError::Network)?;
  let started = Instant::now();
  let response = client
    .post(url)
    .header("Authorization", format!("Token {key}"))
    .header("Content-Type", "audio/ogg")
    .body(body)
    .send()
    .await
    .map_err(|e| {
      if e.is_timeout() {
        ProviderError::Timeout
      } else {
        ProviderError::Network
      }
    })?;
  let status = response.status().as_u16();
  let reply: serde_json::Value = match response.json().await {
    Ok(v) => v,
    Err(e) if e.is_timeout() => return Err(ProviderError::Timeout),
    Err(_) if (200..300).contains(&status) => return Err(ProviderError::Protocol("unreadable file response".into())),
    Err(_) => serde_json::Value::Null,
  };
  if !(200..300).contains(&status) {
    let code = reply["err_code"].as_str().unwrap_or("");
    tracing::warn!(provider = "deepgram", status, code = %super::sanitize_for_log(code), "file request failed");
    // 504: the recording took Deepgram longer than its limit to work through.
    return Err(match status {
      504 => ProviderError::Timeout,
      _ => ProviderError::from_status(status),
    });
  }
  let words = parse_file_words(&reply)?;
  tracing::info!(
    provider = "deepgram",
    ms = started.elapsed().as_millis() as u64,
    bytes,
    words = words.len(),
    "file transcribed"
  );
  Ok(words)
}

#[derive(Debug, PartialEq)]
pub enum Parsed {
  Transcript { text: String, is_final: bool },
  Metadata,
  Error(String),
  Other,
}

pub fn parse_message(text: &str) -> Parsed {
  let Ok(v) = serde_json::from_str::<serde_json::Value>(text) else {
    return Parsed::Other;
  };
  match v.get("type").and_then(|t| t.as_str()) {
    Some("Results") => Parsed::Transcript {
      text: v["channel"]["alternatives"][0]["transcript"]
        .as_str()
        .unwrap_or("")
        .to_string(),
      // is_final: this span will not change. speech_final only marks a pause.
      is_final: v["is_final"].as_bool().unwrap_or(false),
    },
    Some("Metadata") => Parsed::Metadata,
    Some("Error") => Parsed::Error(
      v["variant"]
        .as_str()
        .or(v["err_code"].as_str())
        .unwrap_or("error")
        .to_string(),
    ),
    _ => Parsed::Other,
  }
}

fn map_ws_error(e: &tokio_tungstenite::tungstenite::Error) -> ProviderError {
  use tokio_tungstenite::tungstenite::Error as E;
  match e {
    E::Http(resp) => ProviderError::from_status(resp.status().as_u16()),
    E::Io(_) | E::Tls(_) | E::ConnectionClosed | E::AlreadyClosed => ProviderError::Network,
    _ => ProviderError::Protocol("handshake".into()),
  }
}

impl SttAdapter for Deepgram {
  fn descriptor(&self) -> ProviderDescriptor {
    descriptor()
  }

  fn configured(&self) -> bool {
    (self.key)().is_some()
  }

  /// Far below the documented streaming limit per project, and enough to finish an hour-long
  /// meeting in a couple of minutes.
  fn parallel_streams(&self) -> usize {
    6
  }

  /// `endpointing` ends a sentence after 300 ms of silence and KeepAlive holds a quiet socket.
  fn finals_at_pauses(&self) -> bool {
    true
  }

  /// The pre-recorded service works through a recording in seconds, where the streaming service
  /// only keeps a little ahead of real time.
  fn transcribes_files(&self) -> bool {
    true
  }

  fn transcribe_file(&self, path: &Path, options: &SttOptions) -> FileTranscript {
    let key = (self.key)();
    let (url, path) = (file_request_url(&self.file_url, options), path.to_path_buf());
    Box::pin(async move {
      let key = key.ok_or(ProviderError::MissingKey)?;
      transcribe_file(url, key, path).await
    })
  }

  fn spawn(&self, ctx: StreamCtx) {
    let key = (self.key)();
    let base = self.base_url.clone();
    tauri::async_runtime::spawn(async move {
      match key {
        None => ctx.emit(SttEvent::Failed(ProviderError::MissingKey)).await,
        Some(key) => run(base, key, ctx).await,
      }
    });
  }
}

async fn run(base: String, key: String, mut ctx: StreamCtx) {
  let url = build_url(&base, &ctx.options);
  let mut req = match url.as_str().into_client_request() {
    Ok(r) => r,
    Err(_) => {
      return ctx
        .emit(SttEvent::Failed(ProviderError::Protocol("request".into())))
        .await
    }
  };
  match format!("Token {key}").parse() {
    Ok(v) => {
      req.headers_mut().insert("Authorization", v);
    }
    Err(_) => return ctx.emit(SttEvent::Failed(ProviderError::Auth)).await,
  }
  let started = Instant::now();
  let connect = tokio::time::timeout(Duration::from_secs(10), tokio_tungstenite::connect_async(req));
  let ws = tokio::select! {
    _ = ctx.cancel.cancelled() => return,
    r = connect => match r {
      Err(_) => return ctx.emit(SttEvent::Failed(ProviderError::Timeout)).await,
      Ok(Err(e)) => {
        let err = map_ws_error(&e);
        tracing::warn!(provider = "deepgram", error = %err, "connect failed");
        return ctx.emit(SttEvent::Failed(err)).await;
      }
      Ok(Ok((ws, _))) => ws,
    },
  };
  tracing::info!(provider = "deepgram", ms = started.elapsed().as_millis() as u64, model = %ctx.options.model, language = %ctx.options.language, keyterms = ctx.options.keyterms.len(), "connected");
  ctx.emit(SttEvent::Connected).await;

  let (mut sink, mut stream) = ws.split();
  let mut finishing = false;
  let mut last_send = Instant::now();
  let mut keepalive = tokio::time::interval(Duration::from_secs(4));
  loop {
    tokio::select! {
      _ = ctx.cancel.cancelled() => {
        let _ = sink.send(Message::Close(None)).await;
        return;
      }
      msg = ctx.audio.recv(), if !finishing => match msg {
        Some(AudioMsg::Pcm(pcm)) => {
          if sink.send(Message::Binary(pcm_bytes(&pcm).into())).await.is_err() {
            return ctx.emit(SttEvent::Failed(ProviderError::Network)).await;
          }
          last_send = Instant::now();
        }
        Some(AudioMsg::Finish) | None => {
          // Server flushes, sends final results and Metadata, then closes.
          let _ = sink.send(Message::Text(r#"{"type":"CloseStream"}"#.into())).await;
          finishing = true;
        }
      },
      _ = keepalive.tick() => {
        if !finishing && last_send.elapsed() >= Duration::from_secs(4) {
          let _ = sink.send(Message::Text(r#"{"type":"KeepAlive"}"#.into())).await;
          last_send = Instant::now();
        }
      }
      frame = stream.next() => match frame {
        Some(Ok(Message::Text(t))) => match parse_message(&t) {
          Parsed::Transcript { text, is_final } => {
            ctx.emit(if is_final { SttEvent::Final(text) } else { SttEvent::Interim(text) }).await;
          }
          Parsed::Metadata if finishing => return ctx.emit(SttEvent::Finalized).await,
          Parsed::Error(kind) => {
            tracing::warn!(provider = "deepgram", kind = %super::sanitize_for_log(&kind), "provider error message");
            return ctx.emit(SttEvent::Failed(ProviderError::Protocol(kind.chars().take(40).collect()))).await;
          }
          _ => {}
        },
        Some(Ok(Message::Close(_))) if finishing => return ctx.emit(SttEvent::Finalized).await,
        Some(Ok(Message::Close(frame))) => {
          let code = frame.as_ref().map(|f| u16::from(f.code)).unwrap_or(0);
          tracing::warn!(provider = "deepgram", code, "closed by server");
          let err = if code == 1008 { ProviderError::Auth } else { ProviderError::Network };
          return ctx.emit(SttEvent::Failed(err)).await;
        }
        None | Some(Err(_)) => {
          return ctx.emit(if finishing { SttEvent::Finalized } else { SttEvent::Failed(ProviderError::Network) }).await;
        }
        _ => {}
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn opts(model: &str, lang: &str, terms: &[&str]) -> SttOptions {
    SttOptions {
      model: model.into(),
      language: lang.into(),
      keyterms: terms.iter().map(|s| s.to_string()).collect(),
    }
  }

  #[test]
  fn url_carries_model_language_and_keyterms() {
    let u = build_url(
      "wss://api.deepgram.com/v1/listen",
      &opts("nova-3", "bn", &["City Bank", "src-tauri"]),
    );
    assert!(u.contains("model=nova-3"));
    assert!(u.contains("language=bn"));
    assert!(u.contains("encoding=linear16"));
    assert!(u.contains("sample_rate=16000"));
    assert!(u.contains("keyterm=City+Bank"));
    assert!(u.contains("keyterm=src-tauri"));
    assert!(!u.contains("token"), "credentials never go in the URL");
  }

  #[tokio::test]
  async fn replay_streams_pcm_and_waits_for_final_metadata() {
    use super::super::replay::{transcribe, Pace};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/v1/listen", listener.local_addr().unwrap());
    let provider = Arc::new(Deepgram::with_base_url(Arc::new(|| Some("fixture".into())), url));
    let server = tokio::spawn(async move {
      let (socket, _) = listener.accept().await.unwrap();
      let mut ws = tokio_tungstenite::accept_async(socket).await.unwrap();
      let mut bytes = Vec::new();
      while let Some(frame) = ws.next().await {
        match frame.unwrap() {
          Message::Binary(chunk) => bytes.extend_from_slice(&chunk),
          Message::Text(text) if text.contains("CloseStream") => break,
          _ => {}
        }
      }
      assert_eq!(bytes, pcm_bytes(&[512; 3200]));
      let result = r#"{"type":"Results","is_final":true,"channel":{"alternatives":[{"transcript":"local fixture"}]}}"#;
      ws.send(Message::Text(result.into())).await.unwrap();
      ws.send(Message::Text(r#"{"type":"Metadata"}"#.into())).await.unwrap();
    });
    let text = transcribe(
      provider,
      opts("nova-3", "en", &[]),
      &[512; 3200],
      Pace::default(),
      Default::default(),
    )
    .await
    .unwrap();
    assert_eq!(text, "local fixture");
    server.await.unwrap();
  }

  #[test]
  fn file_requests_carry_the_transcript_options_but_no_stream_format() {
    let u = file_request_url(
      "https://api.deepgram.com/v1/listen",
      &opts("nova-3", "multi", &["City Bank"]),
    );
    for part in [
      "model=nova-3",
      "language=multi",
      "punctuate=true",
      "smart_format=true",
      "keyterm=City+Bank",
    ] {
      assert!(u.contains(part), "{part} in {u}");
    }
    for part in ["encoding", "sample_rate", "interim_results", "endpointing", "token"] {
      assert!(!u.contains(part), "{part} in {u}");
    }
  }

  #[test]
  fn file_words_keep_their_formatting_and_times() {
    let v = serde_json::json!({"results": {"channels": [{"alternatives": [{"transcript": "Hi, 20 litres.", "words": [
      {"word": "hi", "punctuated_word": "Hi,", "start": 0.48, "end": 0.7},
      {"word": "20", "punctuated_word": "20", "start": 0.9, "end": 1.2},
      {"word": "litres", "start": 1.2, "end": 1.6455},
      {"word": "", "start": 1.7, "end": 1.8}
    ]}]}]}});
    let words = parse_file_words(&v).unwrap();
    let shape: Vec<(i64, i64, &str)> = words.iter().map(|w| (w.start_ms, w.end_ms, w.text.as_str())).collect();
    assert_eq!(shape, [(480, 700, "Hi,"), (900, 1_200, "20"), (1_200, 1_646, "litres")]);
    let silent = serde_json::json!({"results": {"channels": [{"alternatives": [{"transcript": "", "words": []}]}]}});
    assert_eq!(parse_file_words(&silent), Ok(vec![]));
    assert!(matches!(
      parse_file_words(&serde_json::json!({"err_code": "x"})),
      Err(ProviderError::Protocol(_))
    ));
  }

  /// Answers one request per reply and hands back what each request carried.
  async fn file_server(
    replies: Vec<(&'static str, String)>,
  ) -> (String, tokio::task::JoinHandle<Vec<(String, Vec<String>, Vec<u8>)>>) {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1/listen", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
      let mut seen = Vec::new();
      for (status, body) in replies {
        let (socket, _) = listener.accept().await.unwrap();
        let mut reader = BufReader::new(socket);
        let (mut request, mut headers, mut length) = (String::new(), Vec::new(), 0usize);
        reader.read_line(&mut request).await.unwrap();
        loop {
          let mut line = String::new();
          if reader.read_line(&mut line).await.unwrap() == 0 || line == "\r\n" {
            break;
          }
          if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
              length = value.trim().parse().unwrap();
            }
          }
          headers.push(line.trim().to_ascii_lowercase());
        }
        let mut bytes = vec![0; length];
        reader.read_exact(&mut bytes).await.unwrap();
        seen.push((request.trim().to_string(), headers, bytes));
        let head = format!(
          "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
          body.len()
        );
        let socket = reader.get_mut();
        let _ = socket.write_all(head.as_bytes()).await;
        let _ = socket.write_all(body.as_bytes()).await;
        let _ = socket.shutdown().await;
      }
      seen
    });
    (url, task)
  }

  #[tokio::test]
  async fn a_stored_recording_is_uploaded_once_and_failures_keep_their_meaning() {
    let dir = std::env::temp_dir().join(format!("dh-deepgram-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("take-1.mic.ogg");
    std::fs::write(&file, b"OggS stand-in audio").unwrap();
    let ok = r#"{"results":{"channels":[{"alternatives":[{"transcript":"Hello there.","words":[
      {"word":"hello","punctuated_word":"Hello","start":0.5,"end":0.8},
      {"word":"there","punctuated_word":"there.","start":0.8,"end":1.1}]}]}]}}"#;
    let (url, server) = file_server(vec![
      ("200 OK", ok.into()),
      ("401 Unauthorized", r#"{"err_code":"INVALID_AUTH"}"#.into()),
      ("402 Payment Required", "{}".into()),
      ("429 Too Many Requests", "{}".into()),
      ("500 Internal Server Error", "not json".into()),
      ("504 Gateway Timeout", "{}".into()),
    ])
    .await;
    let key: KeySource = Arc::new(|| Some("test-key".into()));
    let dg = Deepgram::with_file_url(key, url);
    assert!(dg.transcribes_files());
    let o = opts("nova-3", "en", &[]);
    let words = dg.transcribe_file(&file, &o).await.unwrap();
    assert_eq!(
      words
        .iter()
        .map(|w| (w.start_ms, w.end_ms, w.text.as_str()))
        .collect::<Vec<_>>(),
      [(500, 800, "Hello"), (800, 1_100, "there.")]
    );
    for expected in [
      ProviderError::Auth,
      ProviderError::QuotaExceeded,
      ProviderError::RateLimited,
      ProviderError::Protocol("http 500".into()),
      ProviderError::Timeout,
    ] {
      assert_eq!(dg.transcribe_file(&file, &o).await, Err(expected));
    }
    let seen = server.await.unwrap();
    let (request, headers, body) = &seen[0];
    assert!(
      request.starts_with("POST /v1/listen?model=nova-3&language=en"),
      "{request}"
    );
    assert!(headers.contains(&"authorization: token test-key".to_string()));
    assert!(headers.contains(&"content-type: audio/ogg".to_string()));
    assert_eq!(
      body.as_slice(),
      b"OggS stand-in audio",
      "the stored file is sent as it is"
    );

    // No key: nothing is sent.
    let none = Deepgram::with_file_url(Arc::new(|| None), "http://127.0.0.1:9/v1/listen".into());
    assert_eq!(none.transcribe_file(&file, &o).await, Err(ProviderError::MissingKey));
    // A recording that is gone is reported, not sent.
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(matches!(
      dg.transcribe_file(&file, &o).await,
      Err(ProviderError::Protocol(_))
    ));
  }

  #[test]
  fn keyterm_budget_is_enforced() {
    let many: Vec<String> = (0..500).map(|i| format!("term{i}")).collect();
    let o = SttOptions {
      model: "nova-3".into(),
      language: "en".into(),
      keyterms: many,
    };
    let u = build_url("wss://x.test/v1/listen", &o);
    assert!(u.matches("keyterm=").count() <= 200);
  }

  #[test]
  fn parses_results_using_is_final() {
    let m = r#"{"type":"Results","is_final":true,"speech_final":false,"channel":{"alternatives":[{"transcript":"hello world"}]}}"#;
    assert_eq!(
      parse_message(m),
      Parsed::Transcript {
        text: "hello world".into(),
        is_final: true
      }
    );
    let m =
      r#"{"type":"Results","is_final":false,"speech_final":true,"channel":{"alternatives":[{"transcript":"hel"}]}}"#;
    assert_eq!(
      parse_message(m),
      Parsed::Transcript {
        text: "hel".into(),
        is_final: false
      }
    );
    assert_eq!(
      parse_message(r#"{"type":"Metadata","request_id":"x"}"#),
      Parsed::Metadata
    );
    assert_eq!(parse_message("not json"), Parsed::Other);
    assert!(matches!(
      parse_message(r#"{"type":"Error","variant":"DATA-0000"}"#),
      Parsed::Error(_)
    ));
  }
}
