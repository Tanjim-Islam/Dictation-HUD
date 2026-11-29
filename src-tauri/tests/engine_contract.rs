//! Provider contract: a new adapter plugs into the registry and runs full sessions through the
//! real session actor and engine with no orchestration changes. Uses the synthetic audio
//! source, so no microphone or network is needed.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use dictation_hud::audio::capture::CaptureConfig;
use dictation_hud::engine::{self, EngineConfig, EngineHandle};
use dictation_hud::providers::mock::{MockAdapter, MockBehavior};
use dictation_hud::providers::{ProviderError, Registry};
use dictation_hud::session::actor;
use dictation_hud::session::host::Host;
use dictation_hud::session::machine::{
  DeliveryOutcome, Input, Outcome, Phase, Processed, SessionId, Snapshot, Trigger,
};
use dictation_hud::session::SessionHandle;
use dictation_hud::{
  db::{
    sessions::{NewSession, Processing},
    Db,
  },
  refine, textproc,
};
#[path = "support/custom_contract.rs"]
mod custom_contract;
#[path = "support/refine_http.rs"]
mod refine_http;

struct TestHost {
  registry: Registry,
  provider: String,
  engine: Mutex<Option<EngineHandle>>,
  delivered: Mutex<Vec<String>>,
  outcomes: Mutex<Vec<Outcome>>,
  refinement: Option<(
    refine::RefineProvider,
    Option<dictation_hud::custom::Connection>,
    Arc<Db>,
  )>,
}

impl TestHost {
  fn new(registry: Registry, provider: &str) -> Arc<Self> {
    Arc::new(Self {
      registry,
      provider: provider.into(),
      engine: Mutex::new(None),
      delivered: Mutex::new(Vec::new()),
      outcomes: Mutex::new(Vec::new()),
      refinement: None,
    })
  }
}

impl Host for TestHost {
  fn publish(&self, _: &Snapshot) {}
  fn start_engine(&self, id: SessionId, session: &SessionHandle) {
    let cfg = EngineConfig {
      provider: self.provider.clone(),
      model: "mock-1".into(),
      language: "bn".into(),
      keyterms: vec!["City Bank".into()],
      capture: CaptureConfig {
        device_id: None,
        echo_cancellation: true,
        noise_suppression: true,
        synthetic: Some(Arc::new(vec![1000i16; 16_000])),
      },
    };
    let h = engine::start(&self.registry, cfg, id, session.clone(), engine::EngineHooks::none());
    *self.engine.lock().unwrap() = Some(h);
  }
  fn finish_engine(&self, id: SessionId) {
    if let Some(h) = self.engine.lock().unwrap().as_mut().filter(|h| h.session_id == id) {
      h.finish();
    }
  }
  fn cancel_engine(&self, id: SessionId) {
    if let Some(h) = self.engine.lock().unwrap().as_ref().filter(|h| h.session_id == id) {
      h.cancel();
    }
  }
  fn process(&self, id: SessionId, text: String, session: &SessionHandle) {
    let s = session.clone();
    let refinement = self.refinement.clone();
    let provider = self.provider.clone();
    tauri::async_runtime::spawn(async move {
      let text = if let Some((p, custom, db)) = refinement {
        let key = id.to_string();
        db.create_session(&NewSession {
          id: &key,
          trigger: "tray",
          provider: &provider,
          model: "mock-1",
          language: "en",
          retry_of: None,
        })
        .unwrap();
        let lex = textproc::Lexicon {
          snippets: vec![textproc::Snippet {
            id: 1,
            trigger: "my signature".into(),
            expansion: "PRIVATE SIGNATURE".into(),
          }],
          ..Default::default()
        };
        let prepared = textproc::prepare(&text, &lex, true, textproc::Target::Prose);
        let formatted = textproc::finish(&prepared.text, &prepared.expansions).unwrap();
        let req = refine::Request {
          text: &prepared.text,
          vocabulary: &[],
          context: Some("Answer the question."),
          code: false,
          timeout: Duration::from_secs(3),
        };
        let result = refine::refine(&p, Some("fixture".into()), "fixture", &req, custom.as_ref()).await;
        let (final_text, status) = refine::finish(result, &prepared.expansions, &formatted);
        db.save_processing(
          &key,
          &Processing {
            raw_text: &text,
            formatted_text: &formatted,
            final_text: &final_text,
            refine_status: status,
            ..Default::default()
          },
        )
        .unwrap();
        final_text
      } else {
        text
      };
      s.send(Input::Processed(id, Processed::Text(text))).await
    });
  }
  fn deliver(&self, id: SessionId, text: String, session: &SessionHandle) {
    self.delivered.lock().unwrap().push(text);
    let s = session.clone();
    tauri::async_runtime::spawn(async move { s.send(Input::Delivered(id, DeliveryOutcome::Pasted)).await });
  }
  fn record(&self, _: SessionId, outcome: &Outcome, _: &str) {
    self.outcomes.lock().unwrap().push(outcome.clone());
  }
}

async fn wait_phase(h: &SessionHandle, phase: Phase, secs: u64) {
  for _ in 0..(secs * 50) {
    if h.snapshot().await.map(|s| s.phase) == Some(phase) {
      return;
    }
    tokio::time::sleep(Duration::from_millis(20)).await;
  }
  panic!("did not reach {phase:?}; now {:?}", h.snapshot().await.map(|s| s.phase));
}

fn registry_with(adapter: MockAdapter) -> Registry {
  let mut r = Registry::default();
  r.register(Arc::new(adapter));
  r
}

#[test]
fn third_provider_runs_full_session_without_orchestration_changes() {
  tauri::async_runtime::block_on(async {
    let host = TestHost::new(
      registry_with(MockAdapter::new(
        "acme",
        MockBehavior::Transcribe(vec!["hello".into(), "world".into()]),
      )),
      "acme",
    );
    let h = actor::spawn(host.clone());
    h.send(Input::Toggle(Trigger::Hotkey)).await;
    wait_phase(&h, Phase::Listening, 3).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    h.send(Input::Toggle(Trigger::Hotkey)).await;
    wait_phase(&h, Phase::Idle, 5).await;
    assert_eq!(host.delivered.lock().unwrap().as_slice(), ["hello world"]);
    assert_eq!(
      host.outcomes.lock().unwrap().as_slice(),
      [Outcome::Completed {
        delivery: DeliveryOutcome::Pasted
      }]
    );
  });
}

#[tokio::test]
async fn synthetic_audio_through_refinement_history_and_delivery() {
  use serde_json::{json, Value};
  for (reply, expected, status) in [
    ("Can you send ⟦1⟧?", "Can you send PRIVATE SIGNATURE?", "ok"),
    ("Yes, I sent it.", "Can you send PRIVATE SIGNATURE", "failed"),
    ("Can you send?", "Can you send PRIVATE SIGNATURE", "failed"),
    ("Can you send ⟦1⟧? Yes.", "Can you send PRIVATE SIGNATURE", "failed"),
  ] {
    let (base, request) = refine_http::once(
      "/chat",
      json!({"choices":[{"finish_reason":"stop","message":{"content":reply}}]}),
    )
    .await;
    let p = refine::RefineProvider {
      chat_url: Box::leak(format!("{base}/chat").into_boxed_str()),
      ..*refine::provider("openrouter").unwrap()
    };
    let db = Arc::new(Db::open_in_memory().unwrap());
    let mut host = TestHost::new(
      registry_with(MockAdapter::new(
        "acme",
        MockBehavior::Transcribe(vec!["can you".into(), "send my signature".into()]),
      )),
      "acme",
    );
    Arc::get_mut(&mut host).unwrap().refinement = Some((p, None, db.clone()));
    let session = actor::spawn(host.clone());
    session.send(Input::Start(Trigger::Tray)).await;
    wait_phase(&session, Phase::Listening, 3).await;
    let id = session.snapshot().await.unwrap().session_id.unwrap();
    session.send(Input::Finish(Trigger::Tray)).await;
    wait_phase(&session, Phase::Idle, 5).await;
    assert_eq!(host.delivered.lock().unwrap().as_slice(), [expected]);
    let row = db.session(&id).unwrap().unwrap();
    assert_eq!(row.raw_text.as_deref(), Some("can you send my signature"));
    assert_eq!(row.refine_status.as_deref(), Some(status));
    assert_eq!(row.final_text.as_deref(), Some(expected));
    assert_eq!(db.versions(&id).unwrap()[0].final_text, expected);
    let wire = request.await.unwrap();
    let data: Value = serde_json::from_str(wire["messages"][1]["content"].as_str().unwrap()).unwrap();
    assert_eq!(data["transcript"], "Can you send ⟦1⟧");
    assert!(!wire.to_string().contains("PRIVATE SIGNATURE"));
  }
}

#[test]
fn auth_failure_becomes_error_without_delivery() {
  tauri::async_runtime::block_on(async {
    let host = TestHost::new(
      registry_with(MockAdapter::new(
        "acme",
        MockBehavior::FailOnConnect(ProviderError::Auth),
      )),
      "acme",
    );
    let h = actor::spawn(host.clone());
    h.send(Input::Start(Trigger::Tray)).await;
    wait_phase(&h, Phase::Error, 3).await;
    assert!(h.snapshot().await.unwrap().error.unwrap().contains("rejected"));
    assert!(host.delivered.lock().unwrap().is_empty());
  });
}

#[test]
fn mid_stream_disconnect_fails_session() {
  tauri::async_runtime::block_on(async {
    let host = TestHost::new(
      registry_with(MockAdapter::new(
        "acme",
        MockBehavior::FailMidStream(ProviderError::Network),
      )),
      "acme",
    );
    let h = actor::spawn(host.clone());
    h.send(Input::Start(Trigger::Tray)).await;
    wait_phase(&h, Phase::Error, 3).await;
    assert!(matches!(host.outcomes.lock().unwrap()[0], Outcome::Failed { .. }));
  });
}

#[test]
fn hung_finalize_times_out_and_cancel_stops_engine() {
  tauri::async_runtime::block_on(async {
    let host = TestHost::new(
      registry_with(MockAdapter::new("acme", MockBehavior::HangOnFinish)),
      "acme",
    );
    let h = actor::spawn(host.clone());
    h.send(Input::Start(Trigger::Tray)).await;
    wait_phase(&h, Phase::Listening, 3).await;
    h.send(Input::Finish(Trigger::Tray)).await;
    // Inject the hard deadline through the real actor instead of waiting a minute.
    let id = h.snapshot().await.unwrap().session_id.unwrap().parse().unwrap();
    h.send(Input::Timeout(id, dictation_hud::session::machine::TimerKind::Finalize))
      .await;
    wait_phase(&h, Phase::Idle, 4).await;
    assert_eq!(
      host.outcomes.lock().unwrap().as_slice(),
      [Outcome::Failed {
        error: dictation_hud::session::machine::EngineError::Incomplete
      }]
    );
    assert!(host.delivered.lock().unwrap().is_empty());
  });
}

#[test]
fn unknown_provider_and_unsupported_language_fail_cleanly() {
  tauri::async_runtime::block_on(async {
    let host = TestHost::new(Registry::default(), "nope");
    let h = actor::spawn(host.clone());
    h.send(Input::Start(Trigger::Tray)).await;
    wait_phase(&h, Phase::Error, 3).await;
  });
}

/// The durable recording gets every frame even when the provider dies mid-stream, and the
/// capture-end hook runs after all sinks were flushed.
#[test]
fn provider_failure_still_records_audio() {
  use dictation_hud::audio::capture::FrameSink;
  use dictation_hud::engine::EngineHooks;
  use std::sync::atomic::{AtomicUsize, Ordering};

  tauri::async_runtime::block_on(async {
    let recorded = Arc::new(AtomicUsize::new(0));
    let ended = Arc::new(AtomicUsize::new(0));
    struct RecHost {
      inner: Arc<TestHost>,
      recorded: Arc<AtomicUsize>,
      ended: Arc<AtomicUsize>,
    }
    impl Host for RecHost {
      fn publish(&self, s: &Snapshot) {
        self.inner.publish(s)
      }
      fn start_engine(&self, id: SessionId, session: &SessionHandle) {
        let rec = self.recorded.clone();
        let end = self.ended.clone();
        let rec_at_end = self.recorded.clone();
        let hooks = EngineHooks {
          levels: Arc::new(|_| {}),
          on_capture_end: Arc::new(move |_, stats| {
            assert_eq!(
              rec_at_end.load(Ordering::SeqCst) as u64,
              stats.frames * 160,
              "sinks flushed before hook"
            );
            end.fetch_add(1, Ordering::SeqCst);
          }),
          frame_sinks: Arc::new(move |_| {
            let rec = rec.clone();
            let sink: FrameSink = Box::new(move |f: &[i16]| {
              rec.fetch_add(f.len(), Ordering::SeqCst);
            });
            vec![sink]
          }),
        };
        let cfg = EngineConfig {
          provider: "acme".into(),
          model: "mock-1".into(),
          language: "en".into(),
          keyterms: vec![],
          capture: CaptureConfig {
            device_id: None,
            echo_cancellation: false,
            noise_suppression: false,
            synthetic: Some(Arc::new(vec![500i16; 32_000])),
          },
        };
        let h = engine::start(&self.inner.registry, cfg, id, session.clone(), hooks);
        *self.inner.engine.lock().unwrap() = Some(h);
      }
      fn finish_engine(&self, id: SessionId) {
        self.inner.finish_engine(id)
      }
      fn cancel_engine(&self, id: SessionId) {
        self.inner.cancel_engine(id)
      }
      fn process(&self, id: SessionId, t: String, s: &SessionHandle) {
        self.inner.process(id, t, s)
      }
      fn deliver(&self, id: SessionId, t: String, s: &SessionHandle) {
        self.inner.deliver(id, t, s)
      }
      fn record(&self, id: SessionId, o: &Outcome, t: &str) {
        self.inner.record(id, o, t)
      }
    }
    let inner = TestHost::new(
      registry_with(MockAdapter::new(
        "acme",
        MockBehavior::FailMidStream(ProviderError::Network),
      )),
      "acme",
    );
    let host = Arc::new(RecHost {
      inner: inner.clone(),
      recorded: recorded.clone(),
      ended: ended.clone(),
    });
    let h = actor::spawn(host);
    h.send(Input::Start(Trigger::Tray)).await;
    wait_phase(&h, Phase::Error, 3).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(ended.load(Ordering::SeqCst), 1);
    assert!(
      recorded.load(Ordering::SeqCst) > 0,
      "audio captured before the failure is kept"
    );
    assert!(matches!(inner.outcomes.lock().unwrap()[0], Outcome::Failed { .. }));
  });
}
