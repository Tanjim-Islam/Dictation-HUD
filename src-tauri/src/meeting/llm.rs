//! Chat model calls for the Notetaker: titles, summaries and the Ask box.
//!
//! The same providers as AI refinement (OpenRouter, Ollama, LM Studio, a custom
//! OpenAI-compatible server), streamed so an answer shows up while it is written. Only the
//! reply text is used: reasoning blocks are dropped and never shown or stored.

use std::time::Duration;

use futures_util::StreamExt;
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};
use tokio_util::sync::CancellationToken;

use crate::local_llm::LocalApp;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wire {
  /// `chat/completions` with server-sent events.
  OpenAi,
  /// Ollama's `/api/chat` with one JSON object per line.
  Ollama,
}

/// A resolved chat model: where to send the request and how.
#[derive(Clone)]
pub struct Endpoint {
  pub provider: String,
  pub url: String,
  pub key: Option<String>,
  pub model: String,
  pub wire: Wire,
  pub local: bool,
  /// The model reasons by default; the request turns that off.
  pub thinking: bool,
  /// How much meeting text (in bytes) a request may carry.
  pub budget: usize,
}

/// Text budgets. Hosted models take long transcripts; local ones run with a small context.
pub const CLOUD_BUDGET: usize = 120_000;
pub const CUSTOM_BUDGET: usize = 60_000;
pub const LOCAL_BUDGET: usize = 24_000;
/// Context window requested from Ollama so `LOCAL_BUDGET` fits with room for the answer.
const OLLAMA_CONTEXT: u32 = 16_384;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatError {
  MissingKey,
  NoModel,
  NotConfigured,
  NotRunning,
  ContextLimit,
  Auth,
  Credits,
  RateLimited,
  Http(u16),
  Network,
  Timeout,
  Malformed,
  Empty,
  Cancelled,
}

impl ChatError {
  /// Short code for logs and stored rows.
  pub fn code(&self) -> String {
    match self {
      ChatError::Http(status) => format!("http_{status}"),
      other => format!("{other:?}").to_lowercase(),
    }
  }

  /// What the user reads.
  pub fn message(&self) -> String {
    match self {
      ChatError::MissingKey => "Add an API key for the chat model in Settings.".into(),
      ChatError::NoModel => "Choose a chat model in Notetaker settings.".into(),
      ChatError::NotConfigured => "Set the URL and model of your custom server in Settings.".into(),
      ChatError::NotRunning => "The local model app is not running and could not be started.".into(),
      ChatError::ContextLimit => {
        "This is too much text for the chosen model. Try a model with a larger context.".into()
      }
      ChatError::Auth => "The chat provider rejected the API key.".into(),
      ChatError::Credits => "The chat provider refused the request for quota or credits.".into(),
      ChatError::RateLimited => "The chat provider is rate limiting requests. Try again shortly.".into(),
      ChatError::Http(404) => "The chat model was not found. Choose another model in Notetaker settings.".into(),
      ChatError::Http(status) => format!("The chat provider returned an error (HTTP {status})."),
      ChatError::Network => "Could not reach the chat model.".into(),
      ChatError::Timeout => "The chat model took too long to answer.".into(),
      ChatError::Malformed => "The chat model sent a reply that could not be read.".into(),
      ChatError::Empty => "The chat model returned an empty answer.".into(),
      ChatError::Cancelled => "Stopped.".into(),
    }
  }
}

impl std::fmt::Display for ChatError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(&self.code())
  }
}

fn classify(status: u16, body: &str) -> ChatError {
  match status {
    401 | 403 => ChatError::Auth,
    402 => ChatError::Credits,
    408 | 504 => ChatError::Timeout,
    429 => ChatError::RateLimited,
    400 | 413 | 422 => {
      let message = body.to_ascii_lowercase();
      let context = [
        "context length",
        "context window",
        "context size",
        "n_ctx",
        "maximum context",
        "too many tokens",
        "prompt is too long",
      ];
      if context.iter().any(|hint| message.contains(hint)) {
        ChatError::ContextLimit
      } else {
        ChatError::Http(status)
      }
    }
    other => ChatError::Http(other),
  }
}

/// An `error` object inside an otherwise successful stream.
fn stream_error(error: &Value) -> ChatError {
  let text = error["message"].as_str().or_else(|| error.as_str()).unwrap_or_default();
  let status = error["code"]
    .as_u64()
    .or_else(|| error["code"].as_str().and_then(|c| c.parse().ok()))
    .unwrap_or(0) as u16;
  if (400..600).contains(&status) {
    return classify(status, text);
  }
  match classify(400, text) {
    ChatError::ContextLimit => ChatError::ContextLimit,
    _ if text.to_ascii_lowercase().contains("not found") => ChatError::Http(404),
    _ => ChatError::Malformed,
  }
}

#[derive(Debug, PartialEq)]
enum Event {
  Text(String),
  Done,
}

#[derive(PartialEq)]
enum Mode {
  Unknown,
  Events,
  /// The server ignored `stream` and sent one JSON body.
  Whole,
}

/// Turns response bytes into text pieces. Bytes may split anywhere, including inside a
/// multi-byte character, so lines are cut on raw bytes before decoding.
struct Parser {
  wire: Wire,
  buf: Vec<u8>,
  mode: Mode,
  whole: Vec<u8>,
}

impl Parser {
  fn new(wire: Wire) -> Self {
    Self {
      wire,
      buf: Vec::new(),
      mode: Mode::Unknown,
      whole: Vec::new(),
    }
  }

  fn push(&mut self, bytes: &[u8]) -> Result<Vec<Event>, ChatError> {
    self.buf.extend_from_slice(bytes);
    let mut events = Vec::new();
    while let Some(end) = self.buf.iter().position(|b| *b == b'\n') {
      let line: Vec<u8> = self.buf.drain(..=end).collect();
      self.line(&line[..line.len() - 1], &mut events)?;
    }
    Ok(events)
  }

  fn finish(&mut self) -> Result<Vec<Event>, ChatError> {
    let mut events = Vec::new();
    let rest = std::mem::take(&mut self.buf);
    if !rest.is_empty() {
      self.line(&rest, &mut events)?;
    }
    if self.mode == Mode::Whole {
      let v: Value = serde_json::from_slice(&self.whole).map_err(|_| ChatError::Malformed)?;
      if !v["error"].is_null() {
        return Err(stream_error(&v["error"]));
      }
      let text = v["choices"][0]["message"]["content"]
        .as_str()
        .ok_or(ChatError::Malformed)?;
      events.push(Event::Text(text.to_string()));
      events.push(Event::Done);
    }
    Ok(events)
  }

  fn line(&mut self, raw: &[u8], events: &mut Vec<Event>) -> Result<(), ChatError> {
    let line = String::from_utf8_lossy(raw);
    let line = line.trim_end_matches('\r');
    match self.wire {
      Wire::Ollama => {
        if line.trim().is_empty() {
          return Ok(());
        }
        let v: Value = serde_json::from_str(line).map_err(|_| ChatError::Malformed)?;
        if !v["error"].is_null() {
          return Err(stream_error(&v["error"]));
        }
        if let Some(text) = v["message"]["content"].as_str().filter(|t| !t.is_empty()) {
          events.push(Event::Text(text.to_string()));
        }
        if v["done"].as_bool() == Some(true) {
          events.push(Event::Done);
        }
      }
      Wire::OpenAi => {
        if self.mode == Mode::Unknown {
          if line.trim().is_empty() {
            return Ok(());
          }
          let field = ["data:", ":", "event:", "id:", "retry:"];
          self.mode = if field.iter().any(|f| line.starts_with(f)) {
            Mode::Events
          } else {
            Mode::Whole
          };
        }
        if self.mode == Mode::Whole {
          self.whole.extend_from_slice(raw);
          self.whole.push(b'\n');
          return Ok(());
        }
        let Some(data) = line.strip_prefix("data:").map(str::trim) else {
          return Ok(());
        };
        if data == "[DONE]" {
          events.push(Event::Done);
          return Ok(());
        }
        // Providers send keep-alive and usage chunks; anything unreadable is skipped.
        let Ok(v) = serde_json::from_str::<Value>(data) else {
          return Ok(());
        };
        if !v["error"].is_null() {
          return Err(stream_error(&v["error"]));
        }
        if let Some(text) = v["choices"][0]["delta"]["content"].as_str().filter(|t| !t.is_empty()) {
          events.push(Event::Text(text.to_string()));
        }
      }
    }
    Ok(())
  }
}

/// Drops leading `<think>...</think>` blocks, also when the tags are split across pieces.
#[derive(Default)]
struct ThinkFilter {
  hold: String,
  state: Think,
}

#[derive(Default, PartialEq)]
enum Think {
  #[default]
  Start,
  Inside,
  Body,
}

const OPEN: &str = "<think>";
const CLOSE: &str = "</think>";

impl ThinkFilter {
  fn push(&mut self, piece: &str) -> String {
    if self.state == Think::Body {
      return piece.to_string();
    }
    self.hold.push_str(piece);
    loop {
      match self.state {
        Think::Start => {
          let trimmed = self.hold.trim_start();
          if let Some(rest) = trimmed.strip_prefix(OPEN) {
            self.hold = rest.to_string();
            self.state = Think::Inside;
          } else if OPEN.starts_with(trimmed) {
            // Could still become a tag (or is only whitespace so far).
            return String::new();
          } else {
            self.state = Think::Body;
            return std::mem::take(&mut self.hold).trim_start().to_string();
          }
        }
        Think::Inside => match self.hold.find(CLOSE) {
          Some(at) => {
            self.hold = self.hold[at + CLOSE.len()..].to_string();
            self.state = Think::Start;
          }
          None => {
            // Keep only enough to recognize a closing tag that arrives in two pieces.
            let keep = self.hold.len().saturating_sub(CLOSE.len());
            let keep = (keep..=self.hold.len())
              .find(|i| self.hold.is_char_boundary(*i))
              .unwrap_or(self.hold.len());
            self.hold.drain(..keep);
            return String::new();
          }
        },
        Think::Body => unreachable!("handled above"),
      }
    }
  }

  /// Text still held at the end. Unfinished reasoning is never passed on.
  fn finish(&mut self) -> String {
    match self.state {
      Think::Start => std::mem::take(&mut self.hold).trim_start().to_string(),
      _ => String::new(),
    }
  }
}

#[derive(Debug, Clone, Copy)]
pub struct Limits {
  /// Until the first byte of the reply (a local model may load from disk first).
  pub first: Duration,
  /// Between pieces of the reply.
  pub idle: Duration,
}

impl Limits {
  pub fn for_endpoint(ep: &Endpoint) -> Self {
    if ep.local {
      Self {
        first: Duration::from_secs(180),
        idle: Duration::from_secs(90),
      }
    } else {
      Self {
        first: Duration::from_secs(60),
        idle: Duration::from_secs(45),
      }
    }
  }
}

fn body(ep: &Endpoint, messages: &[Value]) -> Value {
  match ep.wire {
    Wire::OpenAi => {
      let mut body = json!({ "model": ep.model, "messages": messages, "stream": true });
      if ep.thinking {
        body["reasoning_effort"] = json!("none");
      }
      body
    }
    Wire::Ollama => {
      let mut body = json!({
        "model": ep.model, "messages": messages, "stream": true, "keep_alive": "10m",
        "options": { "num_ctx": OLLAMA_CONTEXT }
      });
      if ep.thinking {
        body["think"] = json!(false);
      }
      body
    }
  }
}

/// Sends one chat request and calls `on_text` with each piece of the answer. Returns the whole
/// answer. On [`ChatError::Cancelled`] the pieces already delivered are the partial answer.
pub async fn stream(
  ep: &Endpoint,
  messages: &[Value],
  limits: Limits,
  cancel: &CancellationToken,
  mut on_text: impl FnMut(&str) + Send,
) -> Result<String, ChatError> {
  let client = reqwest::Client::builder()
    .connect_timeout(Duration::from_secs(15))
    .redirect(reqwest::redirect::Policy::none())
    .build()
    .map_err(|_| ChatError::Network)?;
  let mut request = client
    .post(&ep.url)
    .header("X-Title", "Dictation HUD")
    .json(&body(ep, messages));
  if let Some(key) = &ep.key {
    request = request.bearer_auth(key);
  }
  let sent = tokio::select! {
    _ = cancel.cancelled() => return Err(ChatError::Cancelled),
    r = tokio::time::timeout(limits.first, request.send()) => r,
  };
  let response = match sent {
    Err(_) => return Err(ChatError::Timeout),
    Ok(Err(e)) if e.is_timeout() => return Err(ChatError::Timeout),
    Ok(Err(_)) => return Err(ChatError::Network),
    Ok(Ok(r)) => r,
  };
  let status = response.status();
  if !status.is_success() {
    let text = tokio::time::timeout(Duration::from_secs(10), response.text())
      .await
      .ok()
      .and_then(Result::ok)
      .unwrap_or_default();
    return Err(classify(status.as_u16(), &text));
  }

  let mut parser = Parser::new(ep.wire);
  let mut filter = ThinkFilter::default();
  let mut out = String::new();
  let mut bytes = response.bytes_stream();
  let mut wait = limits.first;
  let mut emit = |events: Vec<Event>, out: &mut String, filter: &mut ThinkFilter| -> bool {
    let mut done = false;
    for event in events {
      match event {
        Event::Text(piece) => {
          let shown = filter.push(&piece);
          if !shown.is_empty() {
            on_text(&shown);
            out.push_str(&shown);
          }
        }
        Event::Done => done = true,
      }
    }
    done
  };
  loop {
    let next = tokio::select! {
      _ = cancel.cancelled() => return Err(ChatError::Cancelled),
      n = tokio::time::timeout(wait, bytes.next()) => n,
    };
    let chunk = match next {
      Err(_) => return Err(ChatError::Timeout),
      Ok(None) => break,
      Ok(Some(Err(_))) => return Err(ChatError::Network),
      Ok(Some(Ok(chunk))) => chunk,
    };
    wait = limits.idle;
    if emit(parser.push(&chunk)?, &mut out, &mut filter) {
      break;
    }
  }
  emit(parser.finish()?, &mut out, &mut filter);
  let rest = filter.finish();
  if !rest.is_empty() {
    on_text(&rest);
    out.push_str(&rest);
  }
  let text = out.trim();
  if text.is_empty() {
    return Err(ChatError::Empty);
  }
  Ok(text.to_string())
}

/// One request without streaming callbacks (titles, summaries).
pub async fn complete(ep: &Endpoint, messages: &[Value], cancel: &CancellationToken) -> Result<String, ChatError> {
  stream(ep, messages, Limits::for_endpoint(ep), cancel, |_| {}).await
}

/// The chat model chosen in settings, ready to call. Starts a local model app when needed.
pub async fn endpoint(app: &AppHandle) -> Result<Endpoint, ChatError> {
  let s = crate::settings::load(app);
  let (provider, model) = s.notetaker_chat();
  let (provider, model) = (provider.to_string(), model.trim().to_string());
  let p = crate::refine::provider(&provider).ok_or(ChatError::NotConfigured)?;
  let services = app.state::<crate::services::Services>();
  if let Some(local) = p.local {
    if model.is_empty() {
      return Err(ChatError::NoModel);
    }
    use crate::local_llm::{detect::SystemProbe, server};
    let base = server::ensure_running(local, &SystemProbe)
      .await
      .map_err(|_| ChatError::NotRunning)?;
    let thinking = server::thinking(local, &base, &model).await;
    let (url, wire) = match local {
      LocalApp::Ollama => (format!("{base}/api/chat"), Wire::Ollama),
      LocalApp::LmStudio => (format!("{base}/v1/chat/completions"), Wire::OpenAi),
    };
    return Ok(Endpoint {
      provider,
      url,
      key: None,
      model,
      wire,
      local: true,
      thinking,
      budget: LOCAL_BUDGET,
    });
  }
  if p.id == "custom" {
    let connection = crate::custom::Connection {
      base_url: s.custom_refinement.base_url.clone(),
      model: model.clone(),
    };
    let url = connection
      .endpoint(crate::custom::Operation::Refinement)
      .map_err(|_| ChatError::NotConfigured)?;
    // A key that cannot be read (a locked or refused Keychain) is never replaced by anything
    // else; the request is not sent.
    let key = connection
      .key(crate::custom::Operation::Refinement, services.secrets.as_ref())
      .map_err(|_| {
        tracing::warn!("custom chat key could not be read");
        ChatError::MissingKey
      })?;
    return Ok(Endpoint {
      provider,
      url: url.to_string(),
      key,
      model,
      wire: Wire::OpenAi,
      local: false,
      thinking: false,
      budget: CUSTOM_BUDGET,
    });
  }
  let key = services.refine_key(p).ok_or(ChatError::MissingKey)?;
  if model.is_empty() {
    return Err(ChatError::NoModel);
  }
  Ok(Endpoint {
    provider,
    url: p.chat_url.to_string(),
    key: Some(key),
    model,
    wire: Wire::OpenAi,
    local: false,
    thinking: false,
    budget: CLOUD_BUDGET,
  })
}

#[cfg(test)]
pub(crate) mod testing {
  //! A one-request HTTP server that answers with a fixed body, sent in pieces.

  use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
  use tokio::net::TcpListener;
  use tokio::task::JoinHandle;

  use super::*;

  /// Serves `replies` in order, one per connection. Each reply is `(status line, pieces)`.
  pub async fn serve(replies: Vec<(&'static str, Vec<String>)>) -> (String, JoinHandle<Vec<Value>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
      let mut bodies = Vec::new();
      for (status, pieces) in replies {
        let (socket, _) = listener.accept().await.unwrap();
        let mut reader = BufReader::new(socket);
        let mut line = String::new();
        let mut length = 0usize;
        loop {
          line.clear();
          if reader.read_line(&mut line).await.unwrap() == 0 || line == "\r\n" {
            break;
          }
          if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
              length = value.trim().parse().unwrap();
            }
          }
        }
        let mut bytes = vec![0; length];
        reader.read_exact(&mut bytes).await.unwrap();
        bodies.push(serde_json::from_slice(&bytes).unwrap_or(Value::Null));
        let socket = reader.get_mut();
        let head = format!("HTTP/1.1 {status}\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n");
        let _ = socket.write_all(head.as_bytes()).await;
        for piece in pieces {
          if socket.write_all(piece.as_bytes()).await.is_err() {
            break;
          }
          let _ = socket.flush().await;
          tokio::time::sleep(Duration::from_millis(15)).await;
        }
        let _ = socket.shutdown().await;
      }
      bodies
    });
    (base, task)
  }

  pub fn sse(pieces: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = pieces
      .iter()
      .map(|p| format!("data: {}\n\n", json!({ "choices": [{ "delta": { "content": p } }] })))
      .collect();
    out.push("data: [DONE]\n\n".into());
    out
  }

  pub fn test_endpoint(base: &str) -> Endpoint {
    Endpoint {
      provider: "custom".into(),
      url: format!("{base}/v1/chat/completions"),
      key: Some("test-key".into()),
      model: "test-model".into(),
      wire: Wire::OpenAi,
      local: false,
      thinking: false,
      budget: 4_000,
    }
  }

  pub fn limits() -> Limits {
    Limits {
      first: Duration::from_secs(5),
      idle: Duration::from_millis(400),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::testing::*;
  use super::*;

  fn texts(events: Vec<Event>) -> String {
    events
      .into_iter()
      .filter_map(|e| match e {
        Event::Text(t) => Some(t),
        Event::Done => None,
      })
      .collect()
  }

  #[test]
  fn sse_pieces_split_anywhere_are_reassembled() {
    let stream = format!(
      ": keep-alive\n\ndata: {}\n\ndata: {}\r\n\r\ndata: {{\"usage\":{{}}}}\n\ndata: [DONE]\n\n",
      json!({ "choices": [{ "delta": { "role": "assistant", "content": "" } }] }),
      json!({ "choices": [{ "delta": { "content": "হ্যালো world" } }] }),
    );
    let bytes = stream.as_bytes();
    for size in [1, 3, 7, bytes.len()] {
      let mut p = Parser::new(Wire::OpenAi);
      let mut events = Vec::new();
      for chunk in bytes.chunks(size) {
        events.extend(p.push(chunk).unwrap());
      }
      events.extend(p.finish().unwrap());
      assert_eq!(events.last(), Some(&Event::Done), "chunk size {size}");
      assert_eq!(texts(events), "হ্যালো world", "chunk size {size}");
    }
  }

  #[test]
  fn a_server_that_ignores_streaming_still_works() {
    let mut p = Parser::new(Wire::OpenAi);
    let body = "{\n  \"choices\": [{ \"message\": { \"role\": \"assistant\", \"content\": \"All at once.\" } }]\n}";
    let mut events = p.push(body.as_bytes()).unwrap();
    events.extend(p.finish().unwrap());
    assert_eq!(texts(events), "All at once.");
    let mut p = Parser::new(Wire::OpenAi);
    p.push(b"<html>bad gateway</html>").unwrap();
    assert_eq!(p.finish(), Err(ChatError::Malformed));
  }

  #[test]
  fn ollama_lines_and_errors() {
    let mut p = Parser::new(Wire::Ollama);
    let mut events = p
      .push(b"{\"message\":{\"content\":\"Hi \"},\"done\":false}\n{\"message\":{\"content\":\"there\"},\"done\":false}\n{\"message\":{\"content\":\"\"},\"done\":true}\n")
      .unwrap();
    events.extend(p.finish().unwrap());
    assert_eq!(events.last(), Some(&Event::Done));
    assert_eq!(texts(events), "Hi there");
    let mut p = Parser::new(Wire::Ollama);
    assert_eq!(
      p.push(b"{\"error\":\"model 'x' not found\"}\n"),
      Err(ChatError::Http(404))
    );
    let mut p = Parser::new(Wire::OpenAi);
    assert_eq!(
      p.push(b"data: {\"error\":{\"code\":429,\"message\":\"slow down\"}}\n\n"),
      Err(ChatError::RateLimited)
    );
  }

  #[test]
  fn status_codes_map_to_plain_errors() {
    assert_eq!(classify(401, ""), ChatError::Auth);
    assert_eq!(classify(402, ""), ChatError::Credits);
    assert_eq!(classify(429, ""), ChatError::RateLimited);
    assert_eq!(
      classify(
        400,
        "{\"error\":\"This model's maximum context length is 8192 tokens\"}"
      ),
      ChatError::ContextLimit
    );
    assert_eq!(classify(400, "bad request"), ChatError::Http(400));
    assert_eq!(classify(503, ""), ChatError::Http(503));
    assert_eq!(ChatError::Http(503).code(), "http_503");
    assert_eq!(ChatError::RateLimited.code(), "ratelimited");
    for e in [ChatError::Http(404), ChatError::Http(500), ChatError::ContextLimit] {
      assert!(!e.message().contains('\u{2014}'), "no em dashes in user text");
    }
  }

  fn filtered(pieces: &[&str]) -> String {
    let mut f = ThinkFilter::default();
    let mut out: String = pieces.iter().map(|p| f.push(p)).collect();
    out.push_str(&f.finish());
    out
  }

  #[test]
  fn leading_reasoning_is_dropped_even_when_tags_are_split() {
    assert_eq!(filtered(&["Hello", " there"]), "Hello there");
    assert_eq!(filtered(&["<think>plan</think>Answer."]), "Answer.");
    assert_eq!(
      filtered(&["\n<th", "ink>pl", "an</th", "ink>\n\n", "Answer", "."]),
      "Answer."
    );
    assert_eq!(filtered(&["<think>a</think> <think>b</think>Done"]), "Done");
    assert_eq!(
      filtered(&["<think>never finished"]),
      "",
      "unfinished reasoning is not shown"
    );
    assert_eq!(filtered(&["<", "b>bold</b>"]), "<b>bold</b>", "other tags pass through");
    assert_eq!(
      filtered(&["Use <think> in text"]),
      "Use <think> in text",
      "only leading blocks are removed"
    );
    assert_eq!(filtered(&["<think>ভাবনা", "</think>উত্তর"]), "উত্তর");
  }

  #[tokio::test]
  async fn streams_an_answer_piece_by_piece_with_the_key_and_model() {
    let (base, served) = serve(vec![(
      "200 OK",
      sse(&["<think>hm</think>", "The deadline ", "is Friday."]),
    )])
    .await;
    let ep = test_endpoint(&base);
    let mut pieces = Vec::new();
    let messages = [json!({ "role": "user", "content": "When?" })];
    let answer = stream(&ep, &messages, limits(), &CancellationToken::new(), |p| {
      pieces.push(p.to_string())
    })
    .await
    .unwrap();
    assert_eq!(answer, "The deadline is Friday.");
    assert_eq!(pieces, ["The deadline ", "is Friday."]);
    let request = served.await.unwrap().remove(0);
    assert_eq!(request["model"], "test-model");
    assert_eq!(request["stream"], true);
    assert_eq!(request["messages"][0]["content"], "When?");
  }

  #[tokio::test]
  async fn http_errors_empty_answers_stalls_and_cancel_are_reported() {
    let (base, _served) = serve(vec![
      ("401 Unauthorized", vec!["{\"error\":\"bad key\"}".into()]),
      ("200 OK", sse(&["<think>only thinking"])),
      ("200 OK", vec![sse(&["Half"])[0].clone(), "".into(), "".into()]),
    ])
    .await;
    let ep = test_endpoint(&base);
    let messages = [json!({ "role": "user", "content": "q" })];
    let cancel = CancellationToken::new();
    assert_eq!(
      stream(&ep, &messages, limits(), &cancel, |_| {}).await,
      Err(ChatError::Auth)
    );
    assert_eq!(
      stream(&ep, &messages, limits(), &cancel, |_| {}).await,
      Err(ChatError::Empty)
    );
    // The third reply ends without [DONE]: what arrived is still the answer.
    assert_eq!(
      stream(&ep, &messages, limits(), &cancel, |_| {}).await.as_deref(),
      Ok("Half")
    );
    // Nothing is listening any more.
    assert_eq!(
      stream(&ep, &messages, limits(), &cancel, |_| {}).await,
      Err(ChatError::Network)
    );

    // A server that goes quiet mid-answer hits the idle limit; cancel wins over waiting.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let quiet = format!("http://{}", listener.local_addr().unwrap());
    let hold = tokio::spawn(async move {
      let mut sockets = Vec::new();
      while let Ok((socket, _)) = listener.accept().await {
        sockets.push(socket);
      }
    });
    let ep = test_endpoint(&quiet);
    let short = Limits {
      first: Duration::from_millis(300),
      idle: Duration::from_millis(300),
    };
    assert_eq!(
      stream(&ep, &messages, short, &cancel, |_| {}).await,
      Err(ChatError::Timeout)
    );
    let stop = CancellationToken::new();
    let trigger = stop.clone();
    tokio::spawn(async move {
      tokio::time::sleep(Duration::from_millis(100)).await;
      trigger.cancel();
    });
    assert_eq!(
      stream(&ep, &messages, limits(), &stop, |_| {}).await,
      Err(ChatError::Cancelled)
    );
    hold.abort();
  }

  #[test]
  fn request_bodies_per_wire() {
    let mut ep = test_endpoint("http://x");
    ep.thinking = true;
    let messages = [json!({ "role": "user", "content": "q" })];
    assert_eq!(body(&ep, &messages)["reasoning_effort"], "none");
    ep.wire = Wire::Ollama;
    let b = body(&ep, &messages);
    assert_eq!(b["think"], false);
    assert_eq!(b["options"]["num_ctx"], OLLAMA_CONTEXT);
    assert_eq!(b["stream"], true);
  }
}
