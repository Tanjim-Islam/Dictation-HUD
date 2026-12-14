//! The Notetaker service: one recording at a time, the background jobs that turn a stopped
//! recording into a finished note, and the Ask chat.
//!
//! Stop is really pause: every start or resume records a new take, and the job that runs after
//! Stop works through whatever takes are not finished yet. Resuming cancels that job; the next
//! Stop picks the work up again.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager};
use tokio_util::sync::CancellationToken;

use super::llm::{self, ChatError, Endpoint, Limits};
use super::pipeline::{self, CleanPass, Material, PassError, PassOptions, CLEAN_PACE, LIVE_PACE};
use super::prompts::{self, AskContext, NoteDigest};
use super::recorder::{fatal, LiveTail, Stt, Take, TakeConfig, TakeEvents, TakeShared};
use super::store::MeetingStore;
use super::window;
use crate::audio::capture::CaptureConfig;
use crate::db::meetings::{
  audio_state, status, summary_status, MeetingQuery, MessageRow, NewMeeting, NewSegment, SegmentRow, TakeRow,
  CHANNEL_MIC, CHANNEL_SYSTEM,
};
use crate::db::{now_ms, Db};
use crate::providers::replay::Pace;
use crate::providers::ProviderError;
use crate::settings::{self, Settings};

/// A note changed: `{ id }` (`null` when the list itself changed).
pub const CHANGED_EVENT: &str = "meeting://changed";
/// A live transcript segment arrived: `{ meeting_id, segment }`.
pub const SEGMENT_EVENT: &str = "meeting://segment";
/// Words still being worked out for one channel: `{ meeting_id, take, channel, key, text }`.
/// They replace the ones before; empty text takes them away.
pub const INTERIM_EVENT: &str = "meeting://interim";
/// Levels and timer while recording, about twelve times a second.
pub const LEVEL_EVENT: &str = "meeting://level";
/// A piece of a chat answer, or its end: `{ thread, id, delta? , done? }`.
pub const CHAT_EVENT: &str = "meeting://chat";
/// Something the user should know: `{ meeting_id, message }`.
pub const NOTICE_EVENT: &str = "meeting://notice";

/// Chat thread id for questions across all notes.
pub const ALL_NOTES: &str = "all";

/// Live text still in flight at Stop gets this long before the job moves on.
const LIVE_DRAIN: Duration = Duration::from_secs(20);
/// A recording with nobody talking on either channel for this long stops by itself.
const SILENCE_LIMIT: Duration = Duration::from_secs(15 * 60);
const TICK: Duration = Duration::from_millis(80);
/// How many ticks pass between two checks of whether the Notepad is still in view (about a second).
const PILL_CHECK_TICKS: u32 = 12;
/// How many ticks pass between two checks that the "Them" channel is not silenced by a missing
/// permission (about four seconds).
const SYSTEM_CHECK_TICKS: u32 = 50;

pub(crate) fn db_err(e: rusqlite::Error) -> String {
  tracing::warn!(error = %e, "meeting query failed");
  "Notes are unavailable right now.".into()
}

pub fn changed(app: &AppHandle, id: Option<&str>) {
  let _ = app.emit(CHANGED_EVENT, serde_json::json!({ "id": id }));
}

fn notice(app: &AppHandle, meeting: &str, message: &str) {
  let _ = app.emit(
    NOTICE_EVENT,
    serde_json::json!({ "meeting_id": meeting, "message": message }),
  );
}

fn stage(app: &AppHandle, id: &str, name: Option<&str>, progress: Option<f64>) {
  let _ = app.state::<Db>().meeting_set_stage(id, name, progress);
  changed(app, Some(id));
}

/// The recording in progress, as the windows see it.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct LiveInfo {
  pub meeting_id: String,
  pub take: i64,
  /// Recorded time before this take.
  pub offset_ms: i64,
  /// When this take started (ms since the epoch), for a running timer.
  pub started_at: i64,
  /// Text appears while recording.
  pub live_text: bool,
  /// Why live text is off or stopped.
  pub notice: Option<String>,
}

struct Active {
  meeting_id: String,
  take_idx: i64,
  take: Take,
  ticker: CancellationToken,
}

struct Job {
  generation: u64,
  cancel: CancellationToken,
  handle: tauri::async_runtime::JoinHandle<()>,
}

enum JobKind {
  /// After Stop (or after a crash): save audio, clean pass, title, summary.
  Finish {
    live: Option<LiveTail>,
  },
  Summary(Box<Endpoint>),
  Retranscribe,
}

pub struct Notetaker {
  store: MeetingStore,
  active: tokio::sync::Mutex<Option<Active>>,
  live: Mutex<Option<LiveInfo>>,
  jobs: Mutex<HashMap<String, Job>>,
  chats: Mutex<HashMap<String, CancellationToken>>,
  generation: AtomicU64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StopReason {
  MicLost,
  MaxLength,
  Silence,
}

impl StopReason {
  fn message(self) -> &'static str {
    match self {
      StopReason::MicLost => "The microphone was disconnected, so the recording was paused.",
      StopReason::MaxLength => "The recording reached the maximum length and was stopped.",
      StopReason::Silence => "Nobody spoke for 15 minutes, so the recording was stopped.",
    }
  }
}

/// Debug builds only: recorded audio in place of a device (`<16 kHz mono 16-bit WAV>`).
fn test_audio(var: &str) -> Option<Arc<Vec<i16>>> {
  if !cfg!(debug_assertions) {
    return None;
  }
  let path = std::env::var(var).ok()?;
  match crate::audio::capture::load_wav_16k(Path::new(&path)) {
    Ok(samples) => Some(Arc::new(samples)),
    Err(e) => {
      tracing::warn!(error = %e, var, "test audio ignored");
      None
    }
  }
}

/// The speech model picked for meetings, ready to use.
pub fn resolve_stt(app: &AppHandle, s: &Settings, pace: Pace) -> Result<Stt, String> {
  let (provider, model, language) = s.notetaker_stt();
  let adapter = app
    .state::<crate::services::Services>()
    .registry
    .get(provider)
    .ok_or("The selected speech provider is not available.")?;
  if !adapter.configured() {
    return Err(format!(
      "Set up {} in Settings to get a transcript.",
      adapter.descriptor().name
    ));
  }
  let options = adapter
    .resolve(model, language, crate::app_host::lexicon(app).vocabulary)
    .map_err(|e| crate::history::provider_message(&e))?;
  Ok(Stt { adapter, options, pace })
}

/// Stores live segments as they arrive and tells the windows.
struct LiveSink {
  app: AppHandle,
  meeting_id: String,
  take: i64,
  offset_ms: i64,
}

#[derive(Serialize, Clone)]
struct SegmentEvent<'a> {
  meeting_id: &'a str,
  segment: SegmentRow,
}

#[derive(Serialize, Clone)]
struct InterimEvent<'a> {
  meeting_id: &'a str,
  take: i64,
  channel: &'a str,
  /// Start of the utterance these words belong to, on the note's timeline.
  key: i64,
  text: &'a str,
}

impl TakeEvents for LiveSink {
  /// Words in progress go to the windows only. They are never stored or logged.
  fn interim(&self, channel: &'static str, utterance_ms: i64, text: &str) {
    let _ = self.app.emit(
      INTERIM_EVENT,
      InterimEvent {
        meeting_id: &self.meeting_id,
        take: self.take,
        channel,
        key: self.offset_ms + utterance_ms,
        text,
      },
    );
  }

  fn segment(&self, channel: &'static str, start_ms: i64, end_ms: i64, text: &str) {
    let row = self.app.state::<Db>().segment_add_live(
      &self.meeting_id,
      &NewSegment {
        take: self.take,
        channel,
        start_ms: self.offset_ms + start_ms,
        end_ms: self.offset_ms + end_ms,
        text,
      },
    );
    match row {
      Ok(segment) => {
        let _ = self.app.emit(
          SEGMENT_EVENT,
          SegmentEvent {
            meeting_id: &self.meeting_id,
            segment,
          },
        );
      }
      Err(e) => tracing::warn!(error = %e, "live segment could not be stored"),
    }
  }

  fn live_stopped(&self, error: &ProviderError) {
    let message = format!(
      "Live transcript stopped. {} The recording continues.",
      crate::history::provider_message(error)
    );
    let nt = self.app.state::<Notetaker>();
    if let Some(info) = nt.live.lock().unwrap().as_mut() {
      if info.meeting_id == self.meeting_id {
        info.live_text = false;
        info.notice = Some(message.clone());
      }
    }
    notice(&self.app, &self.meeting_id, &message);
    changed(&self.app, Some(&self.meeting_id));
  }
}

#[derive(Serialize, Clone)]
struct LevelEvent<'a> {
  meeting_id: &'a str,
  mic_db: f32,
  system_db: f32,
  mic_speaking: bool,
  system_speaking: bool,
  /// Recorded time of the whole note, this take included.
  elapsed_ms: i64,
  /// Utterances waiting for live text.
  pending: usize,
}

/// Sends levels to the windows and stops the take when it must end by itself.
async fn tick(
  app: AppHandle,
  id: String,
  shared: Arc<TakeShared>,
  started: Instant,
  offset_ms: i64,
  max_ms: i64,
  cancel: CancellationToken,
) {
  let mut last_speech = Instant::now();
  let mut silent_system = super::permissions::SilentSystem::default();
  let (mut mic_db, mut system_db) = (-100.0f32, -100.0f32);
  let mut interval = tokio::time::interval(TICK);
  let mut ticks = 0u32;
  loop {
    tokio::select! {
      _ = cancel.cancelled() => return,
      _ = interval.tick() => {}
    }
    // Another app coming to the front sends the Notepad no event, so about once a second the
    // pill checks whether the Notepad is still in view.
    ticks = ticks.wrapping_add(1);
    if ticks.is_multiple_of(PILL_CHECK_TICKS) {
      window::watch_pill(&app);
    }
    if ticks.is_multiple_of(SYSTEM_CHECK_TICKS) && cfg!(target_os = "macos") {
      let heard = shared.system_heard.load(Ordering::Relaxed);
      let refused = super::permissions::system_audio() == super::permissions::Access::Denied;
      let playing = !heard && super::permissions::other_apps_playing();
      if silent_system.check(heard, playing, refused) {
        tracing::warn!(meeting = %id, refused, "system audio channel is silent while other apps play");
        let message = super::permissions::system_audio_silent();
        if let Some(info) = app.state::<Notetaker>().live.lock().unwrap().as_mut() {
          if info.meeting_id == id {
            info.notice = Some(message.clone());
          }
        }
        notice(&app, &id, &message);
        changed(&app, Some(&id));
      }
    }
    if let Some(level) = shared.mic_levels.take() {
      mic_db = level.rms_db;
    }
    if let Some(level) = shared.system_levels.take() {
      system_db = level.rms_db;
    }
    let mic_speaking = shared.mic_speaking.load(Ordering::Relaxed);
    let system_speaking = shared.system_speaking.load(Ordering::Relaxed);
    if mic_speaking || system_speaking {
      last_speech = Instant::now();
    }
    let elapsed_ms = offset_ms + started.elapsed().as_millis() as i64;
    let _ = app.emit(
      LEVEL_EVENT,
      LevelEvent {
        meeting_id: &id,
        mic_db,
        system_db,
        mic_speaking,
        system_speaking,
        elapsed_ms,
        pending: shared.pending.load(Ordering::Relaxed),
      },
    );
    let reason = if shared.mic_lost.load(Ordering::SeqCst) {
      Some(StopReason::MicLost)
    } else if elapsed_ms >= max_ms {
      Some(StopReason::MaxLength)
    } else if last_speech.elapsed() >= SILENCE_LIMIT {
      Some(StopReason::Silence)
    } else {
      None
    };
    if let Some(reason) = reason {
      tauri::async_runtime::spawn(async move {
        let _ = stop(&app, Some(reason)).await;
      });
      return;
    }
  }
}

impl Notetaker {
  pub fn new(root: impl Into<std::path::PathBuf>) -> Self {
    Self {
      store: MeetingStore::new(root),
      active: tokio::sync::Mutex::new(None),
      live: Mutex::new(None),
      jobs: Mutex::new(HashMap::new()),
      chats: Mutex::new(HashMap::new()),
      generation: AtomicU64::new(0),
    }
  }

  pub fn store(&self) -> &MeetingStore {
    &self.store
  }

  /// The recording in progress, if any.
  pub fn live(&self) -> Option<LiveInfo> {
    self.live.lock().unwrap().clone()
  }

  pub fn recording(&self, id: &str) -> bool {
    self.live.lock().unwrap().as_ref().is_some_and(|l| l.meeting_id == id)
  }

  /// A background job is working on this note.
  pub fn busy(&self, id: &str) -> bool {
    self.jobs.lock().unwrap().contains_key(id)
  }

  fn spawn_job(&self, app: &AppHandle, id: &str, kind: JobKind) {
    let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
    let cancel = CancellationToken::new();
    // Held while spawning so a job that ends at once still finds its own entry to remove.
    let mut jobs = self.jobs.lock().unwrap();
    let handle = tauri::async_runtime::spawn({
      let (app, id, cancel) = (app.clone(), id.to_string(), cancel.clone());
      async move {
        run_job(&app, &id, kind, &cancel).await;
        {
          let nt = app.state::<Notetaker>();
          let mut jobs = nt.jobs.lock().unwrap();
          if jobs.get(&id).is_some_and(|j| j.generation == generation) {
            jobs.remove(&id);
          }
        }
        changed(&app, Some(&id));
      }
    });
    let job = Job {
      generation,
      cancel,
      handle,
    };
    if let Some(previous) = jobs.insert(id.to_string(), job) {
      previous.cancel.cancel();
    }
  }

  /// Stops this note's job and waits until it has let go of the note.
  pub async fn cancel_job(&self, id: &str) {
    let job = self.jobs.lock().unwrap().remove(id);
    if let Some(job) = job {
      job.cancel.cancel();
      if tokio::time::timeout(Duration::from_secs(20), job.handle).await.is_err() {
        tracing::warn!("a meeting job did not stop in time");
      }
    }
  }

  pub fn stop_chat(&self, thread: &str) -> bool {
    match self.chats.lock().unwrap().get(thread) {
      Some(cancel) => {
        cancel.cancel();
        true
      }
      None => false,
    }
  }
}

/// Starts a new note, or a new take of an existing one. Returns the note's id.
pub async fn start(app: &AppHandle, resume: Option<String>) -> Result<String, String> {
  let nt = app.state::<Notetaker>();
  let mut active = nt.active.lock().await;
  if active.is_some() {
    return Err("The Notetaker is already recording.".into());
  }
  if test_audio("DICTATION_TEST_AUDIO").is_none() {
    super::permissions::ensure_microphone().await?;
  }
  let db = app.state::<Db>();
  let s = settings::load(app);
  let max_ms = i64::from(s.notetaker_max_minutes) * 60_000;
  let (id, fresh) = match resume {
    Some(id) => {
      let meeting = db.meeting(&id).map_err(db_err)?.ok_or("This note no longer exists.")?;
      if meeting.recorded_ms >= max_ms {
        return Err("This note already reached the maximum recording length. Change it in Notetaker settings.".into());
      }
      nt.cancel_job(&id).await;
      (id, false)
    }
    None => {
      let id = uuid::Uuid::new_v4().to_string();
      let (provider, model, language) = s.notetaker_stt();
      db.meeting_create(&NewMeeting {
        id: &id,
        stt_provider: provider,
        stt_model: model,
        language,
      })
      .map_err(db_err)?;
      (id, true)
    }
  };
  let (stt, live_notice) = if !s.notetaker_live_transcript {
    (None, None)
  } else {
    match resolve_stt(app, &s, LIVE_PACE) {
      Ok(stt) => (Some(stt), None),
      Err(message) => (None, Some(format!("Live transcript is off. {message}"))),
    }
  };
  let (take_idx, offset_ms) = db.take_start(&id).map_err(db_err)?;

  // If anything fails from here, the take (and a note that never recorded) is removed again.
  let undo = |message: String| -> String {
    for channel in [CHANNEL_MIC, CHANNEL_SYSTEM] {
      if let Some(path) = nt.store.staging(&id, take_idx, channel) {
        let _ = std::fs::remove_file(path);
      }
    }
    let _ = db.take_discard(&id, take_idx);
    if fresh {
      let _ = nt.store.remove(&id);
      let _ = db.meeting_delete(&id);
      changed(app, None);
    } else {
      let _ = db.meeting_set_status(&id, status::PROCESSING);
      nt.spawn_job(app, &id, JobKind::Finish { live: None });
    }
    message
  };
  let (Some(dir), Some(mic_staging), Some(system_staging)) = (
    nt.store.dir(&id),
    nt.store.staging(&id, take_idx, CHANNEL_MIC),
    nt.store.staging(&id, take_idx, CHANNEL_SYSTEM),
  ) else {
    return Err(undo("This note cannot be recorded.".into()));
  };
  if std::fs::create_dir_all(&dir).is_err() {
    return Err(undo("Could not create the folder for this recording.".into()));
  }
  let mic_test = test_audio("DICTATION_TEST_AUDIO");
  // With test audio on the microphone, the system channel never records the real computer.
  let system_test =
    test_audio("DICTATION_TEST_SYSTEM_AUDIO").or_else(|| mic_test.as_ref().map(|_| Arc::new(Vec::new())));
  let config = TakeConfig {
    mic: CaptureConfig {
      device_id: s.input_device.clone(),
      // Always on: without it, speakers leak the other side into the "You" channel.
      echo_cancellation: true,
      noise_suppression: s.noise_suppression,
      synthetic: mic_test,
    },
    system_synthetic: system_test,
    mic_staging,
    system_staging,
    live: stt.clone(),
  };
  let sink: Arc<dyn TakeEvents> = Arc::new(LiveSink {
    app: app.clone(),
    meeting_id: id.clone(),
    take: take_idx,
    offset_ms,
  });
  let started = tauri::async_runtime::spawn_blocking(move || Take::start(config, sink))
    .await
    .unwrap_or_else(|_| Err("Could not start recording.".into()));
  let take = match started {
    Ok(take) => take,
    Err(message) => {
      tracing::warn!(meeting = %id, "meeting take did not start");
      return Err(undo(message));
    }
  };
  tracing::info!(meeting = %id, take = take_idx, live_text = stt.is_some(), "meeting recording started");
  *nt.live.lock().unwrap() = Some(LiveInfo {
    meeting_id: id.clone(),
    take: take_idx,
    offset_ms,
    started_at: now_ms(),
    live_text: stt.is_some(),
    notice: live_notice,
  });
  let ticker = CancellationToken::new();
  tauri::async_runtime::spawn(tick(
    app.clone(),
    id.clone(),
    take.shared(),
    take.started(),
    offset_ms,
    max_ms,
    ticker.clone(),
  ));
  *active = Some(Active {
    meeting_id: id.clone(),
    take_idx,
    take,
    ticker,
  });
  drop(active);
  changed(app, Some(&id));
  window::prepare_pill(app);
  Ok(id)
}

/// Stops the recording and starts the job that finishes the note. Returns the note's id, or
/// `None` when nothing was recording.
pub async fn stop(app: &AppHandle, reason: Option<StopReason>) -> Result<Option<String>, String> {
  let nt = app.state::<Notetaker>();
  let mut guard = nt.active.lock().await;
  let Some(active) = guard.take() else {
    return Ok(None);
  };
  let Active {
    meeting_id: id,
    take_idx,
    take,
    ticker,
  } = active;
  ticker.cancel();
  let stopped = tauri::async_runtime::spawn_blocking(move || take.stop()).await;
  *nt.live.lock().unwrap() = None;
  let db = app.state::<Db>();
  let live = match stopped {
    Ok(stopped) => {
      let _ = db.take_finish(&id, take_idx, stopped.duration_ms);
      Some(stopped.live)
    }
    Err(_) => {
      // The capture thread died. What reached the disk is still the recording.
      tracing::error!(meeting = %id, "meeting capture stopped abnormally; recovering from disk");
      pipeline::level_staging(&nt.store, &id, take_idx);
      let _ = db.take_finish(&id, take_idx, pipeline::staging_ms(&nt.store, &id, take_idx));
      None
    }
  };
  let _ = db.meeting_set_status(&id, status::PROCESSING);
  nt.spawn_job(app, &id, JobKind::Finish { live });
  drop(guard);
  if let Some(reason) = reason {
    tracing::info!(meeting = %id, ?reason, "meeting recording stopped automatically");
    notice(app, &id, reason.message());
  }
  changed(app, Some(&id));
  window::sync_pill(app);
  Ok(Some(id))
}

/// Stops the recording of `id` without processing it (the note is about to be deleted).
pub async fn abandon(app: &AppHandle, id: &str) {
  let nt = app.state::<Notetaker>();
  let mut guard = nt.active.lock().await;
  if guard.as_ref().is_none_or(|a| a.meeting_id != id) {
    return;
  }
  let Some(active) = guard.take() else { return };
  active.ticker.cancel();
  let take = active.take;
  if let Ok(stopped) = tauri::async_runtime::spawn_blocking(move || take.stop()).await {
    stopped.live.abandon();
  }
  *nt.live.lock().unwrap() = None;
  drop(guard);
  window::sync_pill(app);
}

async fn run_job(app: &AppHandle, id: &str, kind: JobKind, cancel: &CancellationToken) {
  let db = app.state::<Db>();
  match kind {
    JobKind::Finish { live } => finish(app, id, live, cancel).await,
    JobKind::Summary(ep) => {
      stage(app, id, Some("summarizing"), None);
      // A note that never got its title (no chat model was ready when it ended) gets it now.
      match pipeline::make_title(&db, &ep, id, cancel).await {
        Ok(Some(_)) => changed(app, Some(id)),
        Ok(None) | Err(ChatError::Cancelled) => {}
        Err(e) => tracing::warn!(meeting = id, error = %e, "title was not written"),
      }
      if let Err(e) = summarize_now(app, id, &ep, cancel).await {
        if e != ChatError::Cancelled {
          notice(app, id, &format!("The summary could not be written. {}", e.message()));
        }
      }
      let _ = db.meeting_set_stage(id, None, None);
    }
    JobKind::Retranscribe => {
      let failure = clean(app, id, true, cancel).await;
      let _ = db.meeting_set_stage(id, None, None);
      if cancel.is_cancelled() {
        return;
      }
      match failure {
        Some(message) => notice(app, id, &message),
        None => {
          let s = settings::load(app);
          let (provider, model, language) = s.notetaker_stt();
          let _ = db.meeting_set_stt(id, provider, model, language);
          let _ = db.meeting_set_failure(id, None);
        }
      }
    }
  }
}

/// Everything after Stop. Each step looks at what is still left to do, so the job can be
/// cancelled and started again at any point.
async fn finish(app: &AppHandle, id: &str, live: Option<LiveTail>, cancel: &CancellationToken) {
  let db = app.state::<Db>();
  let nt = app.state::<Notetaker>();
  if let Some(tail) = live {
    // Live text still on its way is the fallback if the clean pass fails, so it gets a moment.
    let stop = tail.cancel_token();
    tokio::select! {
      _ = tail.drain() => {}
      _ = tokio::time::sleep(LIVE_DRAIN) => stop.cancel(),
      _ = cancel.cancelled() => stop.cancel(),
    }
  }
  if cancel.is_cancelled() {
    return;
  }
  stage(app, id, Some("saving"), None);
  let mut new_audio = false;
  for take in db.takes(id).unwrap_or_default() {
    if !matches!(take.audio_state.as_str(), audio_state::STAGING | audio_state::FAILED) {
      continue;
    }
    if take.duration_ms <= 0 {
      for channel in [CHANNEL_MIC, CHANNEL_SYSTEM] {
        if let Some(path) = nt.store.staging(id, take.idx, channel) {
          let _ = std::fs::remove_file(path);
        }
      }
      let _ = db.take_discard(id, take.idx);
      continue;
    }
    let (handle, store, meeting, idx) = (app.clone(), nt.store.clone(), id.to_string(), take.idx);
    let encoded =
      tauri::async_runtime::spawn_blocking(move || pipeline::encode_take(&handle.state::<Db>(), &store, &meeting, idx))
        .await;
    match encoded {
      Ok(Ok(bytes)) => {
        new_audio = true;
        tracing::info!(meeting = id, take = take.idx, bytes, "meeting audio encoded");
      }
      Ok(Err(e)) => {
        tracing::error!(meeting = id, take = take.idx, error = %e, "meeting audio was not encoded; raw audio kept")
      }
      Err(_) => tracing::error!(meeting = id, take = take.idx, "meeting audio encoder stopped"),
    }
    if cancel.is_cancelled() {
      return;
    }
  }
  // A note that never recorded anything and holds nothing the user wrote is removed.
  if let Ok(Some(m)) = Material::load(&db, id) {
    let empty = db.takes(id).is_ok_and(|t| t.is_empty())
      && m.paras.is_empty()
      && m.meeting.notes.trim().is_empty()
      && m.meeting.title.trim().is_empty();
    if empty {
      let _ = nt.store.remove(id);
      let _ = db.meeting_delete(id);
      changed(app, None);
      return;
    }
  }
  let s = settings::load(app);
  let failure = if s.notetaker_second_pass {
    clean(app, id, false, cancel).await
  } else {
    None
  };
  if cancel.is_cancelled() {
    return;
  }
  write_up(app, id, &s, new_audio, cancel).await;
  if cancel.is_cancelled() {
    return;
  }
  let _ = db.meeting_set_failure(id, failure.as_deref());
  let _ = db.meeting_set_status(id, status::COMPLETE);
  tracing::info!(meeting = id, "meeting finished");
}

/// The clean pass over every take that needs it. Returns what to tell the user when the
/// transcript was not improved.
async fn clean(app: &AppHandle, id: &str, force: bool, cancel: &CancellationToken) -> Option<String> {
  let db = app.state::<Db>();
  let nt = app.state::<Notetaker>();
  let takes: Vec<TakeRow> = db
    .takes(id)
    .unwrap_or_default()
    .into_iter()
    .filter(|t| t.audio_state == audio_state::ENCODED && (force || !t.refined))
    .collect();
  if takes.is_empty() {
    return force.then(|| "There is no recording to transcribe again.".to_string());
  }
  let s = settings::load(app);
  let stt = match resolve_stt(app, &s, CLEAN_PACE) {
    Ok(stt) => stt,
    Err(message) => return Some(format!("The transcript was not improved. {message}")),
  };
  let total: i64 = takes.iter().map(|t| t.duration_ms).sum::<i64>().max(1);
  let mut done = 0i64;
  let mut failure = None;
  // A whole-file request gives no progress of its own and takes seconds, so no percentage
  // until a take is done.
  let start = (!stt.adapter.transcribes_files()).then_some(0.0);
  stage(app, id, Some("transcribing"), start);
  for take in &takes {
    let (base, share) = (done as f64 / total as f64, take.duration_ms as f64 / total as f64);
    let shown = Mutex::new(Instant::now());
    let progress = |p: f64| {
      let mut shown = shown.lock().unwrap();
      if shown.elapsed() >= Duration::from_millis(700) {
        *shown = Instant::now();
        stage(app, id, Some("transcribing"), Some(base + p * share));
      }
    };
    let pass = CleanPass {
      db: &db,
      store: &nt.store,
      meeting: id,
      take,
      stt: &stt,
      options: PassOptions {
        force,
        concurrency: stt.adapter.parallel_streams(),
        ..Default::default()
      },
    };
    match pass.run(cancel, &progress).await {
      Ok(outcome) => tracing::info!(meeting = id, take = take.idx, ?outcome, "clean pass done"),
      Err(PassError::Cancelled) => return None,
      Err(PassError::Provider(e)) => {
        tracing::warn!(meeting = id, take = take.idx, error = %e, "clean pass failed; live transcript kept");
        failure = Some(format!(
          "The transcript was not improved. {}",
          crate::history::provider_message(&e)
        ));
        if fatal(&e) {
          break;
        }
      }
      Err(e) => {
        tracing::warn!(meeting = id, take = take.idx, error = ?e, "clean pass failed; live transcript kept");
        failure = Some("The transcript was not improved because the recording could not be read.".into());
      }
    }
    done += take.duration_ms;
  }
  failure
}

/// Title and summary after a recording. Without a usable chat model the note simply has none;
/// the user can ask for a summary later and sees the reason then.
async fn write_up(app: &AppHandle, id: &str, s: &Settings, new_audio: bool, cancel: &CancellationToken) {
  let db = app.state::<Db>();
  let Ok(Some(m)) = Material::load(&db, id) else {
    return;
  };
  let chars = m.spoken_chars();
  let wants_title = m.meeting.title_source == "none" && chars > 0;
  let ready = m.meeting.summary_status == summary_status::READY;
  let wants_summary = s.notetaker_auto_summary && chars >= pipeline::SUMMARY_MIN_CHARS && (new_audio || !ready);
  let skip = |db: &Db| {
    if !ready {
      let _ = db.meeting_set_summary(id, None, summary_status::SKIPPED);
    }
  };
  if !wants_title && !wants_summary {
    skip(&db);
    return;
  }
  stage(app, id, Some("summarizing"), None);
  let ep = match llm::endpoint(app).await {
    Ok(ep) => ep,
    Err(e) => {
      tracing::info!(meeting = id, error = %e, "no chat model for the title and summary");
      skip(&db);
      return;
    }
  };
  if wants_title {
    match pipeline::make_title(&db, &ep, id, cancel).await {
      Ok(_) => changed(app, Some(id)),
      Err(ChatError::Cancelled) => return,
      Err(e) => tracing::warn!(meeting = id, error = %e, "title was not written"),
    }
  }
  if !wants_summary {
    skip(&db);
    return;
  }
  let _ = summarize_now(app, id, &ep, cancel).await;
}

async fn summarize_now(app: &AppHandle, id: &str, ep: &Endpoint, cancel: &CancellationToken) -> Result<(), ChatError> {
  let db = app.state::<Db>();
  let before = db.meeting(id).ok().flatten().map(|m| m.summary_status);
  let _ = db.meeting_set_summary(id, None, summary_status::PENDING);
  changed(app, Some(id));
  let progress = |p: f64| stage(app, id, Some("summarizing"), Some(p));
  let result = pipeline::make_summary(&db, ep, id, cancel, &progress).await;
  match &result {
    Ok(()) => tracing::info!(meeting = id, provider = %ep.provider, "summary written"),
    Err(ChatError::Cancelled) => {
      let _ = db.meeting_set_summary(id, None, before.as_deref().unwrap_or(summary_status::NONE));
    }
    Err(e) => {
      tracing::warn!(meeting = id, error = %e, "summary was not written");
      let _ = db.meeting_set_summary(id, None, summary_status::FAILED);
    }
  }
  changed(app, Some(id));
  result
}

/// Writes (or rewrites) the summary of a finished note in the background.
pub async fn summarize(app: &AppHandle, id: &str) -> Result<(), String> {
  let nt = app.state::<Notetaker>();
  let db = app.state::<Db>();
  if nt.recording(id) || nt.busy(id) {
    return Err("This note is still being worked on. Try again in a moment.".into());
  }
  let m = Material::load(&db, id)
    .map_err(db_err)?
    .ok_or("This note no longer exists.")?;
  if m.paras.is_empty() && m.meeting.notes.trim().is_empty() {
    return Err("There is nothing to summarize yet.".into());
  }
  let ep = llm::endpoint(app).await.map_err(|e| e.message())?;
  let _ = db.meeting_set_summary(id, None, summary_status::PENDING);
  nt.spawn_job(app, id, JobKind::Summary(Box::new(ep)));
  changed(app, Some(id));
  Ok(())
}

/// Transcribes the stored audio again with the speech model picked now.
pub async fn retranscribe(app: &AppHandle, id: &str) -> Result<(), String> {
  let nt = app.state::<Notetaker>();
  let db = app.state::<Db>();
  if nt.recording(id) || nt.busy(id) {
    return Err("This note is still being worked on. Try again in a moment.".into());
  }
  let takes = db.takes(id).map_err(db_err)?;
  if !takes.iter().any(|t| t.audio_state == audio_state::ENCODED) {
    return Err("The recording for this note is no longer available.".into());
  }
  // Fail now, with the reason, instead of in the background.
  resolve_stt(app, &settings::load(app), CLEAN_PACE)?;
  nt.spawn_job(app, id, JobKind::Retranscribe);
  changed(app, Some(id));
  Ok(())
}

/// Finishes notes a crash or kill left recording or processing, from what is on disk.
pub fn recover(app: &AppHandle) {
  let db = app.state::<Db>();
  let nt = app.state::<Notetaker>();
  match db.messages_reconcile() {
    Ok(0) | Err(_) => {}
    Ok(n) => tracing::info!(answers = n, "chat answers cut off by a previous run marked stopped"),
  }
  for id in db.meetings_unfinished().unwrap_or_default() {
    for take in db.takes(&id).unwrap_or_default() {
      if take.audio_state == audio_state::STAGING && take.duration_ms == 0 {
        pipeline::level_staging(&nt.store, &id, take.idx);
        let ms = pipeline::staging_ms(&nt.store, &id, take.idx);
        if ms > 0 {
          let _ = db.take_finish(&id, take.idx, ms);
        }
      }
    }
    tracing::warn!(meeting = %id, "finishing a note left unfinished by a previous run");
    let _ = db.meeting_set_status(&id, status::PROCESSING);
    nt.spawn_job(app, &id, JobKind::Finish { live: None });
  }
}

#[derive(Serialize, Clone)]
struct ChatEvent<'a> {
  thread: &'a str,
  id: i64,
  #[serde(skip_serializing_if = "Option::is_none")]
  delta: Option<&'a str>,
  #[serde(skip_serializing_if = "Option::is_none")]
  done: Option<&'a MessageRow>,
}

/// Notes for a question across all meetings: the ones that mention its words first (with the
/// matching transcript parts), then the most recent, until the budget is used.
fn digests(db: &Db, question: &str, budget: usize) -> Vec<NoteDigest> {
  let mut ids: Vec<String> = Vec::new();
  for word in prompts::keywords(question).into_iter().take(6) {
    let query = MeetingQuery {
      search: Some(word),
      limit: Some(4),
      ..Default::default()
    };
    for item in db.meetings(&query).unwrap_or_default() {
      if !ids.contains(&item.id) {
        ids.push(item.id);
      }
    }
  }
  ids.truncate(8);
  let matched = ids.len();
  let recent = MeetingQuery {
    limit: Some(40),
    ..Default::default()
  };
  for item in db.meetings(&recent).unwrap_or_default() {
    if !ids.contains(&item.id) {
      ids.push(item.id);
    }
  }
  let mut out = Vec::new();
  let mut used = 0usize;
  for (i, id) in ids.iter().enumerate() {
    let Ok(Some(m)) = Material::load(db, id) else {
      continue;
    };
    let mut body = String::new();
    let summary = m.meeting.summary.as_deref().map(str::trim).filter(|s| !s.is_empty());
    match summary {
      Some(summary) => body.push_str(prompts::head(summary, 1_500)),
      None => body.push_str(prompts::head(&prompts::script(&m.paras), 800)),
    }
    if i < matched && summary.is_some() {
      let (excerpt, _) = prompts::excerpts(&m.paras, question, 2_500);
      if !excerpt.is_empty() {
        body.push_str("\nFrom the transcript:\n");
        body.push_str(&excerpt);
      }
    }
    if !m.meeting.notes.trim().is_empty() {
      body.push_str("\nThe user's notes: ");
      body.push_str(prompts::head(m.meeting.notes.trim(), 600));
    }
    if body.trim().is_empty() {
      continue;
    }
    if used + body.len() > budget {
      break;
    }
    used += body.len();
    out.push(NoteDigest {
      title: match m.meeting.title.trim() {
        "" => "Untitled note".into(),
        title => title.to_string(),
      },
      date: db.local_time(m.meeting.created_at),
      body,
    });
  }
  out
}

fn ask_prompt(
  app: &AppHandle,
  meeting: Option<&str>,
  earlier: &[MessageRow],
  question: &str,
  budget: usize,
) -> Result<Vec<Value>, ChatError> {
  let db = app.state::<Db>();
  let Some(id) = meeting else {
    return Ok(prompts::ask_all_messages(
      &digests(&db, question, budget),
      earlier,
      question,
    ));
  };
  let m = Material::load(&db, id).ok().flatten().ok_or(ChatError::Empty)?;
  let summary = m.meeting.summary.as_deref();
  // Notes and the summary go in whole (up to a cap); the transcript gets the rest.
  let fixed = m.meeting.notes.len().min(6_000) + summary.map_or(0, |s| s.len().min(6_000));
  let room = budget.saturating_sub(fixed).max(budget / 2);
  let (transcript, partial) = prompts::excerpts(&m.paras, question, room);
  let ctx = AskContext {
    title: &m.meeting.title,
    date: &db.local_time(m.meeting.created_at),
    notes: &m.meeting.notes,
    summary,
    transcript: &transcript,
    partial,
    live: app.state::<Notetaker>().recording(id),
  };
  Ok(prompts::ask_messages(&ctx, earlier, question))
}

async fn answer(
  app: &AppHandle,
  thread: &str,
  meeting: Option<&str>,
  earlier: &[MessageRow],
  question: &str,
  row: &MessageRow,
  cancel: &CancellationToken,
) {
  let db = app.state::<Db>();
  let mut shown = String::new();
  let result: Result<String, ChatError> = async {
    let ep = tokio::select! {
      _ = cancel.cancelled() => return Err(ChatError::Cancelled),
      ep = llm::endpoint(app) => ep?,
    };
    let messages = ask_prompt(app, meeting, earlier, question, ep.budget)?;
    let mut waiting = String::new();
    let mut sent = Instant::now();
    let limits = Limits::for_endpoint(&ep);
    let result = llm::stream(&ep, &messages, limits, cancel, |piece| {
      shown.push_str(piece);
      waiting.push_str(piece);
      // A few events a second read smoothly and keep the windows from flooding.
      if sent.elapsed() >= Duration::from_millis(40) {
        let _ = app.emit(
          CHAT_EVENT,
          ChatEvent {
            thread,
            id: row.id,
            delta: Some(&waiting),
            done: None,
          },
        );
        waiting.clear();
        sent = Instant::now();
      }
    })
    .await;
    if !waiting.is_empty() {
      let _ = app.emit(
        CHAT_EVENT,
        ChatEvent {
          thread,
          id: row.id,
          delta: Some(&waiting),
          done: None,
        },
      );
    }
    tracing::info!(provider = %ep.provider, ok = result.is_ok(), "meeting question answered");
    result
  }
  .await;
  let partial = shown.trim();
  let (content, state) = match &result {
    Ok(text) => (text.clone(), "ok"),
    // What already arrived is kept; an answer that never started shows the reason instead.
    Err(_) if !partial.is_empty() => (partial.to_string(), "stopped"),
    Err(ChatError::Cancelled) => (String::new(), "stopped"),
    Err(e) => {
      tracing::warn!(error = %e, "meeting question failed");
      (e.message(), "failed")
    }
  };
  let _ = db.message_finish(row.id, &content, state);
  let done = MessageRow {
    content,
    status: state.to_string(),
    ..row.clone()
  };
  let _ = app.emit(
    CHAT_EVENT,
    ChatEvent {
      thread,
      id: row.id,
      delta: None,
      done: Some(&done),
    },
  );
}

/// Asks the chat model about one note, or about all notes when `meeting` is `None`. Returns the
/// stored question and the (still empty) answer row; the answer arrives through chat events.
pub async fn ask(app: &AppHandle, meeting: Option<String>, question: String) -> Result<Vec<MessageRow>, String> {
  let question = question.trim().to_string();
  if question.is_empty() {
    return Err("Type a question first.".into());
  }
  if question.chars().count() > 4_000 {
    return Err("That question is too long.".into());
  }
  let nt = app.state::<Notetaker>();
  let db = app.state::<Db>();
  if let Some(id) = &meeting {
    db.meeting(id).map_err(db_err)?.ok_or("This note no longer exists.")?;
  }
  let thread = meeting.clone().unwrap_or_else(|| ALL_NOTES.to_string());
  let cancel = CancellationToken::new();
  {
    let mut chats = nt.chats.lock().unwrap();
    if chats.contains_key(&thread) {
      return Err("Wait for the current answer, or stop it first.".into());
    }
    chats.insert(thread.clone(), cancel.clone());
  }
  let stored = (|| {
    let earlier = db.messages(meeting.as_deref())?;
    let user = db.message_add(meeting.as_deref(), "user", &question, "ok", None)?;
    let model = settings::load(app).notetaker_chat().1.to_string();
    let reply = db.message_add(meeting.as_deref(), "assistant", "", "streaming", Some(&model))?;
    Ok((earlier, user, reply))
  })();
  let (earlier, user, reply) = match stored {
    Ok(rows) => rows,
    Err(e) => {
      nt.chats.lock().unwrap().remove(&thread);
      return Err(db_err(e));
    }
  };
  let rows = vec![user, reply.clone()];
  let app = app.clone();
  tauri::async_runtime::spawn(async move {
    answer(&app, &thread, meeting.as_deref(), &earlier, &question, &reply, &cancel).await;
    app.state::<Notetaker>().chats.lock().unwrap().remove(&thread);
  });
  Ok(rows)
}
