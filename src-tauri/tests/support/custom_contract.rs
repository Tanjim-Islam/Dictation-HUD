use super::*;
use dictation_hud::{
  credentials::{CredentialError, MemorySecretStore, SecretStore},
  custom::{Connection, Operation},
  providers::{custom::CustomSpeech, replay, AudioMsg, StreamCtx, SttAdapter, SttEvent},
  settings::Settings,
};
use serde_json::json;
use tokio::{net::TcpListener, sync::mpsc, time::timeout};
use tokio_util::sync::CancellationToken;

const AUDIO: &str = "/v1/audio/transcriptions";
const CHAT: &str = "/v1/chat/completions";

fn config(base: &str, model: &str) -> Connection {
  Connection {
    base_url: base.to_owned(),
    model: model.to_owned(),
  }
}

fn adapter(config: Connection, key: Option<&str>) -> Arc<CustomSpeech> {
  let secrets = Arc::new(MemorySecretStore::default());
  if let Some(key) = key {
    secrets
      .set(&config.secret_name(Operation::Speech).unwrap(), key)
      .unwrap();
  }
  Arc::new(CustomSpeech { config, secrets })
}

async fn replay_audio(base: &str, key: Option<&str>, language: &str, pcm: &[i16]) -> Result<String, ProviderError> {
  let stt = adapter(config(base, "private-asr"), key);
  let options = stt.descriptor().resolve("private-asr", language, vec![]).unwrap();
  replay::transcribe(
    stt,
    options,
    pcm,
    replay::Pace {
      speed: 0,
      finalize_timeout: Duration::from_secs(2),
    },
    CancellationToken::new(),
  )
  .await
}

#[test]
fn routes_credentials_and_loaded_settings_are_independent() {
  let speech = Operation::Speech;
  let chat = Operation::Refinement;
  let a = config("https://example.org/team/v1/", "asr");
  let b = config("https://example.org/team/v1/audio/transcriptions", "other-model");
  assert_eq!(a.endpoint(speech), b.endpoint(speech));
  assert_eq!(a.secret_name(speech), b.secret_name(speech));
  assert_ne!(a.secret_name(chat), a.secret_name(speech));
  assert_ne!(
    a.secret_name(speech),
    config("https://other.test/team/v1", "asr").secret_name(speech)
  );
  assert_ne!(
    a.secret_name(speech),
    config("https://example.org/other/v1", "asr").secret_name(speech)
  );
  assert_eq!(config("http://[::1]:8080", "m").endpoint(chat).unwrap().path(), CHAT);
  assert!(b.endpoint(chat).is_err());
  for url in [
    "",
    "relative",
    "file:///c:/tmp",
    "https://u:p@host/v1",
    "https://host/v1?token=example",
    "https://host/v1#key",
  ] {
    assert!(config(url, "model").endpoint(chat).is_err());
  }
  assert!(config("https://host", " ").endpoint(chat).is_err());
  let old = Settings::from_stored(json!({"version":3,"ai_provider":"ollama","stt_provider":"elevenlabs"}));
  assert_eq!(old.stt_provider, "elevenlabs");
  assert_eq!(old.ai_provider, "ollama");
  assert!(old.custom_refinement.base_url.is_empty());
  let saved = Settings {
    stt_provider: "custom".into(),
    ai_provider: "custom".into(),
    custom_speech: a.clone(),
    custom_refinement: config("http://localhost:9000", "llm"),
    ..old
  };
  let restored = Settings::from_stored(serde_json::to_value(&saved).unwrap());
  assert_eq!(restored, saved);
  assert_eq!(restored.stt_model(), "asr");
  assert_eq!(restored.refine_model(), "llm");
  let corrupt =
    Settings::from_stored(json!({"stt_provider":"custom","ai_provider":"custom","audio_retention_days":"invalid"}));
  assert_eq!(corrupt.stt_provider, "custom");
  assert_eq!(corrupt.ai_provider, "custom");
  assert!(corrupt.custom_speech.endpoint(speech).is_err());
}

struct Locked;
impl SecretStore for Locked {
  fn get(&self, _: &str) -> Option<String> {
    None
  }
  fn read(&self, _: &str) -> Result<Option<String>, CredentialError> {
    Err(CredentialError::Store("locked".into()))
  }
  fn set(&self, _: &str, _: &str) -> Result<(), CredentialError> {
    panic!("replaced unknown key")
  }
  fn delete(&self, _: &str) -> Result<(), CredentialError> {
    panic!("removed unknown key")
  }
}

#[test]
fn denied_keychain_read_cannot_report_success_or_replace_an_unknown_key() {
  for op in [Operation::Speech, Operation::Refinement] {
    assert!(config("http://localhost:9001", "test").key(op, &Locked).is_err());
  }
  for input in ["", "replacement"] {
    let result =
      config("http://localhost:9001", "stt").save(Operation::Speech, Some(input), &Locked, |_| -> Result<(), String> {
        panic!("persisted an unverified change")
      });
    assert!(result.unwrap_err().contains("locked"));
  }
}

#[tokio::test]
async fn denied_credential_access_never_sends_the_recording_anonymously() {
  let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
  let cfg = config(&format!("http://{}", listener.local_addr().unwrap()), "test");
  let adapter: Arc<dyn SttAdapter> = Arc::new(CustomSpeech {
    config: cfg,
    secrets: Arc::new(Locked),
  });
  let options = adapter.descriptor().resolve("test", "en", vec![]).unwrap();
  assert!(replay::transcribe(
    adapter,
    options,
    &[1; 1600],
    replay::Pace::default(),
    CancellationToken::new()
  )
  .await
  .is_err());
  assert!(timeout(Duration::from_millis(100), listener.accept()).await.is_err());
}

#[test]
fn saving_a_connection_keeps_keys_write_only_and_rolls_back_on_failure() {
  let store = MemorySecretStore::default();
  let speech = Operation::Speech;
  let connection = config("http://localhost:9001/v1", "stt");
  let other = config("http://localhost:9002/v1", "stt");
  let saved = connection.clone().save(speech, Some(" fixture "), &store, Ok).unwrap();
  assert!(!serde_json::to_string(&saved).unwrap().contains("fixture"));
  assert_eq!(saved.key(speech, &store).unwrap().as_deref(), Some("fixture"));
  assert!(saved.key(Operation::Refinement, &store).unwrap().is_none());
  other.clone().save(speech, None, &store, Ok).unwrap();
  assert!(other.key(speech, &store).unwrap().is_none());
  let failed = connection.clone().save(speech, Some("replacement"), &store, |_| {
    Err::<(), _>("disk full".into())
  });
  assert!(failed.is_err());
  connection.clone().save(speech, None, &store, Ok).unwrap();
  assert_eq!(connection.key(speech, &store).unwrap().as_deref(), Some("fixture"));
  connection.clone().save(speech, Some(""), &store, Ok).unwrap();
  assert!(connection.key(speech, &store).unwrap().is_none());
}

#[tokio::test]
async fn refinement_uses_keyless_chat_and_handles_error_responses() {
  let p = refine::provider("custom").unwrap();
  let request = refine::Request {
    text: "can you help",
    vocabulary: &[],
    context: None,
    code: false,
    timeout: Duration::from_secs(2),
  };
  let response = json!({"choices":[{"message":{"content":"Can you help?"}}]}).to_string();
  for (status, body, expected) in [
    ("200 OK", response, Ok("Can you help?".to_owned())),
    ("403 Forbidden", "{}".into(), Err(refine::RefineError::Http(403))),
    ("200 OK", "not JSON".into(), Err(refine::RefineError::Malformed)),
  ] {
    let (base, received) = refine_http::exchange(CHAT, status, "", body).await;
    let config = config(&format!("{base}{CHAT}"), "small-chat");
    assert_eq!(
      refine::refine(p, None, &config.model, &request, Some(&config)).await,
      expected
    );
    assert!(!received.await.unwrap().0.to_lowercase().contains("authorization"));
  }
  assert_eq!(
    refine::refine(p, None, "", &request, None).await,
    Err(refine::RefineError::NotConfigured)
  );
}

#[tokio::test]
async fn speech_connection_test_sends_one_second_of_generated_silence() {
  let (base, received) = refine_http::exchange(AUDIO, "200 OK", "", json!({"text":""}).to_string()).await;
  dictation_hud::providers::custom::test_connection(&config(&base, "speech-model"), None)
    .await
    .unwrap();
  let (_, body) = received.await.unwrap();
  let offset = body.windows(4).position(|w| w == b"RIFF").unwrap();
  let mut wav = hound::WavReader::new(&body[offset..]).unwrap();
  assert_eq!(wav.duration(), 16000);
  assert!(wav.samples::<i16>().all(|s| s.unwrap() == 0));
}

#[tokio::test]
async fn replay_uploads_exact_wav_model_language_and_optional_auth() {
  let pcm = [-32768, -11, 0, 19, 32767].repeat(600);
  for (language, key) in [("en-US", Some("test-token")), ("multi", None)] {
    let (base, received) = refine_http::exchange(AUDIO, "200 OK", "", json!({"text":"এটা ঠিক?"}).to_string()).await;
    assert_eq!(replay_audio(&base, key, language, &pcm).await.unwrap(), "এটা ঠিক?");
    let (headers, body) = received.await.unwrap();
    assert!(headers.contains("multipart/form-data; boundary="));
    assert_eq!(
      headers.to_lowercase().contains("authorization: bearer test-token"),
      key.is_some()
    );
    let wire = String::from_utf8_lossy(&body);
    assert!(wire.contains("name=\"model\"\r\n\r\nprivate-asr"));
    assert!(wire.contains("name=\"file\"; filename=\"dictation.wav\""));
    assert_eq!(wire.contains("name=\"language\""), language != "multi");
    if language == "en-US" {
      assert!(wire.contains("name=\"language\"\r\n\r\nen\r\n"));
    }
    let offset = body.windows(4).position(|w| w == b"RIFF").unwrap();
    let mut wav = hound::WavReader::new(&body[offset..]).unwrap();
    assert_eq!(
      (wav.spec().channels, wav.spec().sample_rate, wav.spec().bits_per_sample),
      (1, 16_000, 16)
    );
    assert_eq!(wav.samples::<i16>().collect::<Result<Vec<_>, _>>().unwrap(), pcm);
  }
}

#[tokio::test]
async fn speech_failures_do_not_produce_text_or_follow_redirects() {
  let other = TcpListener::bind("127.0.0.1:0").await.unwrap();
  let location = format!("Location: http://{}/secret\r\n", other.local_addr().unwrap());
  for (status, body, expected) in [
    ("401 Unauthorized", "{}", ProviderError::Auth),
    ("429 Too Many Requests", "{}", ProviderError::RateLimited),
    ("307 Temporary Redirect", "{}", ProviderError::from_status(307)),
    (
      "200 OK",
      "{}",
      ProviderError::Protocol("Expected a JSON transcription with a text field.".into()),
    ),
  ] {
    let (base, received) = refine_http::exchange(AUDIO, status, &location, body.into()).await;
    assert_eq!(
      replay_audio(&base, Some("test-token"), "multi", &[123; 1600]).await,
      Err(expected)
    );
    received.await.unwrap();
  }
  assert!(timeout(Duration::from_millis(30), other.accept()).await.is_err());
}

#[tokio::test]
async fn cancel_and_empty_recordings_never_upload_audio() {
  let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
  let base = format!("http://{}", listener.local_addr().unwrap());
  let stt = adapter(config(&base, "private-asr"), None);
  let options = stt.descriptor().resolve("private-asr", "multi", vec![]).unwrap();
  let (tx, audio) = mpsc::channel(3);
  let (events, mut rx) = mpsc::channel(4);
  let cancel = CancellationToken::new();
  stt.spawn(StreamCtx {
    session_id: SessionId::new_v4(),
    options,
    audio,
    events,
    cancel: cancel.clone(),
  });
  assert_eq!(rx.recv().await.unwrap().1, SttEvent::Connected);
  tx.send(AudioMsg::Pcm(vec![99; 3200])).await.unwrap();
  cancel.cancel();
  assert!(timeout(Duration::from_secs(1), rx.recv()).await.unwrap().is_none());
  assert!(replay_audio(&base, None, "multi", &[]).await.unwrap().is_empty());
  assert!(timeout(Duration::from_millis(30), listener.accept()).await.is_err());
}

#[tokio::test]
async fn custom_speech_and_refinement_run_through_engine_history_and_delivery() {
  for (reply, expected, status) in [
    ("Can you help?", "Can you help?", "ok"),
    ("Of course.", "Can you help", "failed"),
  ] {
    let (speech, audio) = refine_http::exchange(AUDIO, "200 OK", "", json!({"text":"can you help"}).to_string()).await;
    let (chat, request) = refine_http::exchange(
      CHAT,
      "200 OK",
      "",
      json!({"choices":[{"message":{"role":"assistant","content":reply}}]}).to_string(),
    )
    .await;
    let mut registry = Registry::default();
    registry.register(adapter(config(&speech, "mock-1"), None));
    let db = Arc::new(Db::open_in_memory().unwrap());
    let mut host = TestHost::new(registry, "custom");
    Arc::get_mut(&mut host).unwrap().refinement = Some((
      *refine::provider("custom").unwrap(),
      Some(config(&chat, "private-chat")),
      db.clone(),
    ));
    let session = actor::spawn(host.clone());
    session.send(Input::Start(Trigger::Tray)).await;
    wait_phase(&session, Phase::Listening, 3).await;
    let id = session.snapshot().await.unwrap().session_id.unwrap();
    tokio::time::sleep(Duration::from_millis(150)).await;
    session.send(Input::Finish(Trigger::Tray)).await;
    wait_phase(&session, Phase::Idle, 5).await;
    assert_eq!(host.delivered.lock().unwrap().as_slice(), [expected]);
    let row = db.session(&id).unwrap().unwrap();
    assert_eq!(row.raw_text.as_deref(), Some("can you help"));
    assert_eq!(row.refine_status.as_deref(), Some(status));
    assert_eq!(db.versions(&id).unwrap()[0].final_text, expected);
    let (headers, body) = request.await.unwrap();
    assert!(headers.to_lowercase().contains("authorization: bearer fixture"));
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["model"], "private-chat");
    assert_eq!(json["messages"][0]["role"], "system");
    assert!(!audio.await.unwrap().0.to_lowercase().contains("authorization"));
  }
}
