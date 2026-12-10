//! Deterministic adapter for tests (and a reference for writing new providers).

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use super::{
  AudioMsg, FileTranscript, ModelInfo, ProviderDescriptor, ProviderError, StreamCtx, SttAdapter, SttEvent, SttOptions,
  TimedWord,
};

/// Answers a whole-file request for the file at the given path.
pub type FileAnswer = Arc<dyn Fn(&Path) -> Result<Vec<TimedWord>, ProviderError> + Send + Sync>;

#[derive(Clone, Debug)]
pub enum MockBehavior {
  /// Emits each phrase as interim then final when audio arrives, then flushes on finish.
  Transcribe(Vec<String>),
  /// Fails right after connecting.
  FailOnConnect(ProviderError),
  /// Fails after the first audio frame.
  FailMidStream(ProviderError),
  /// Never answers the finish request (exercises finalize timeouts).
  HangOnFinish,
}

pub struct MockAdapter {
  pub id: String,
  pub behavior: MockBehavior,
  /// Streams started so far.
  pub streams: Arc<AtomicUsize>,
  /// Whole-file requests made so far.
  pub files: Arc<AtomicUsize>,
  /// Whole-file requests that got their answer (the rest were dropped while waiting).
  pub files_answered: Arc<AtomicUsize>,
  finals_at_pauses: bool,
  file_answer: Option<FileAnswer>,
  file_delay: Duration,
}

impl MockAdapter {
  pub fn new(id: &str, behavior: MockBehavior) -> Self {
    Self {
      id: id.into(),
      behavior,
      streams: Arc::default(),
      files: Arc::default(),
      files_answered: Arc::default(),
      finals_at_pauses: false,
      file_answer: None,
      file_delay: Duration::ZERO,
    }
  }

  /// Like a provider with a file service: each whole-file request gets `answer`.
  pub fn reads_files(
    mut self,
    answer: impl Fn(&Path) -> Result<Vec<TimedWord>, ProviderError> + Send + Sync + 'static,
  ) -> Self {
    self.file_answer = Some(Arc::new(answer));
    self
  }

  /// Whole-file answers arrive after `delay`, like a real upload.
  pub fn file_delay(mut self, delay: Duration) -> Self {
    self.file_delay = delay;
    self
  }

  /// Like a provider that ends sentences on its own, so one stream can serve a whole take.
  pub fn finals_at_pauses(mut self) -> Self {
    self.finals_at_pauses = true;
    self
  }
}

impl SttAdapter for MockAdapter {
  fn descriptor(&self) -> ProviderDescriptor {
    ProviderDescriptor {
      id: self.id.clone(),
      name: format!("Mock {}", self.id),
      models: vec![ModelInfo {
        id: "mock-1".into(),
        name: "Mock".into(),
        languages: vec!["en".into(), "bn".into(), "multi".into()],
        keyterms: true,
      }],
      default_model: "mock-1".into(),
      multi_key: false,
    }
  }

  fn configured(&self) -> bool {
    true
  }

  fn finals_at_pauses(&self) -> bool {
    self.finals_at_pauses
  }

  fn transcribes_files(&self) -> bool {
    self.file_answer.is_some()
  }

  fn transcribe_file(&self, path: &Path, _options: &SttOptions) -> FileTranscript {
    self.files.fetch_add(1, Ordering::SeqCst);
    let result = match &self.file_answer {
      Some(answer) => answer(path),
      None => Err(ProviderError::Unsupported("whole-file transcription".into())),
    };
    let (delay, answered) = (self.file_delay, self.files_answered.clone());
    Box::pin(async move {
      if !delay.is_zero() {
        tokio::time::sleep(delay).await;
      }
      answered.fetch_add(1, Ordering::SeqCst);
      result
    })
  }

  fn spawn(&self, mut ctx: StreamCtx) {
    self.streams.fetch_add(1, Ordering::SeqCst);
    let behavior = self.behavior.clone();
    tauri::async_runtime::spawn(async move {
      if let MockBehavior::FailOnConnect(e) = &behavior {
        return ctx.emit(SttEvent::Failed(e.clone())).await;
      }
      ctx.emit(SttEvent::Connected).await;
      let mut phrases = match &behavior {
        MockBehavior::Transcribe(p) => p.clone().into_iter(),
        _ => Vec::new().into_iter(),
      };
      loop {
        tokio::select! {
          _ = ctx.cancel.cancelled() => return,
          msg = ctx.audio.recv() => match msg {
            Some(AudioMsg::Pcm(_)) => {
              if let MockBehavior::FailMidStream(e) = &behavior {
                return ctx.emit(SttEvent::Failed(e.clone())).await;
              }
              if let Some(p) = phrases.next() {
                ctx.emit(SttEvent::Interim(p.clone())).await;
                ctx.emit(SttEvent::Final(p)).await;
              }
            }
            Some(AudioMsg::Finish) | None => {
              if matches!(behavior, MockBehavior::HangOnFinish) {
                ctx.cancel.cancelled().await;
                return;
              }
              for p in phrases.by_ref() {
                ctx.emit(SttEvent::Final(p)).await;
              }
              return ctx.emit(SttEvent::Finalized).await;
            }
          }
        }
      }
    });
  }
}
