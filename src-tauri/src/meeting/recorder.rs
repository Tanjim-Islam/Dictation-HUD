//! One take of a meeting: the microphone ("You") and the system audio ("Them") as two channels.
//!
//! Disk comes first. Every frame of both channels goes to a raw staging file from the moment
//! capture starts, so the audio survives anything that happens later. Live text is second: each
//! channel is cut into utterances and each utterance is sent through the normal speech adapter
//! while it is still being spoken, so text shows up during a long sentence and not after it.
//! A provider that ends sentences on its own gets one stream per channel for the whole take;
//! any other gets a stream per utterance. A slow or failing provider can only delay or lose
//! live text, never audio.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::{mpsc, Semaphore};
use tokio::task::JoinSet;
use tokio_util::sync::{CancellationToken, DropGuard};

use super::system::{SystemCapture, SystemOutputs};
use super::vad::{Segmenter, SegmenterConfig, Utterance};
use crate::audio::capture::{Capture, CaptureConfig, CaptureOutputs, FrameSink};
use crate::audio::levels::LevelMeter;
use crate::audio::recording::{RecordingWriter, SAMPLE_RATE};
use crate::db::meetings::{CHANNEL_MIC, CHANNEL_SYSTEM};
use crate::providers::replay::{self, Pace};
use crate::providers::{AudioMsg, ProviderError, StreamCtx, SttAdapter, SttEvent, SttOptions, RECOVERY_BUDGET_MS};
use crate::session::machine::SessionId;

/// Live text gives up after this many failed utterances in a row on one channel.
const MAX_LIVE_FAILURES: usize = 4;
/// Audio reaches the provider in 100 ms messages, like dictation capture.
const LIVE_CHUNK: usize = SAMPLE_RATE as usize / 10;
/// Silence added after an utterance on a stream that stays open, so the provider hears the
/// pause and ends the sentence.
const PAUSE_PAD: usize = LIVE_CHUNK * 4;

/// The speech model used for a meeting.
#[derive(Clone)]
pub struct Stt {
  pub adapter: Arc<dyn SttAdapter>,
  pub options: SttOptions,
  pub pace: Pace,
}

impl Stt {
  /// Transcribes stored audio through the provider's normal streaming path.
  pub async fn transcribe(&self, pcm: &[i16], cancel: &CancellationToken) -> Result<String, ProviderError> {
    replay::transcribe(
      self.adapter.clone(),
      self.options.clone(),
      pcm,
      self.pace,
      cancel.child_token(),
    )
    .await
  }
}

/// Errors that will not go away by trying the next utterance.
pub fn fatal(e: &ProviderError) -> bool {
  matches!(
    e,
    ProviderError::MissingKey | ProviderError::Auth | ProviderError::QuotaExceeded | ProviderError::Unsupported(_)
  )
}

pub trait TakeEvents: Send + Sync + 'static {
  /// Finished text for part of an utterance. Times are on this take's own timeline.
  fn segment(&self, channel: &'static str, start_ms: i64, end_ms: i64, text: &str);
  /// Words still being worked out for the utterance that began at `utterance_ms`. They replace
  /// the ones before and are never stored; empty text takes them away.
  fn interim(&self, channel: &'static str, utterance_ms: i64, text: &str);
  /// Live text stopped for this take. Recording continues; the clean pass covers the audio.
  fn live_stopped(&self, error: &ProviderError);
}

pub struct TakeConfig {
  pub mic: CaptureConfig,
  /// Test and diagnostic source for the system channel.
  pub system_synthetic: Option<Arc<Vec<i16>>>,
  pub mic_staging: PathBuf,
  pub system_staging: PathBuf,
  /// `None` records without live text.
  pub live: Option<Stt>,
}

/// State the UI reads while a take is running.
#[derive(Default)]
pub struct TakeShared {
  pub mic_levels: Arc<LevelMeter>,
  pub system_levels: Arc<LevelMeter>,
  pub mic_speaking: Arc<AtomicBool>,
  pub system_speaking: Arc<AtomicBool>,
  pub mic_lost: Arc<AtomicBool>,
  /// The system channel has carried sound at least once this take.
  pub system_heard: Arc<AtomicBool>,
  /// Utterances waiting for live text.
  pub pending: Arc<AtomicUsize>,
}

/// What a capture thread tells its channel's live worker.
enum LiveMsg {
  /// Someone started talking at this position in the channel.
  Start(i64),
  /// More of what they are saying, and where the last loud audio in it ended.
  Pcm(Vec<i16>, i64),
  /// They stopped at this position, or (`true`) were cut at the length limit while still talking.
  End(i64, bool),
}

/// Hands an utterance to the live worker while it is still being spoken.
struct LiveFeed {
  tx: mpsc::UnboundedSender<LiveMsg>,
  pending: Arc<AtomicUsize>,
  /// Samples of the utterance in progress already handed over. `None` between utterances.
  sent: Option<usize>,
  /// Where the last loud audio handed over ended.
  voiced_ms: i64,
}

impl LiveFeed {
  /// Hands over what the worker has not seen yet, in pieces of at least 100 ms.
  fn audio(&mut self, start_ms: i64, voiced_ms: i64, pcm: &[i16], rest: bool) {
    let sent = match self.sent {
      Some(sent) => sent.min(pcm.len()),
      None => {
        self.pending.fetch_add(1, Ordering::SeqCst);
        if self.tx.send(LiveMsg::Start(start_ms)).is_err() {
          self.pending.fetch_sub(1, Ordering::SeqCst);
        }
        0
      }
    };
    let fresh = pcm.len() - sent;
    if fresh >= LIVE_CHUNK || (rest && fresh > 0) {
      let _ = self.tx.send(LiveMsg::Pcm(pcm[sent..].to_vec(), voiced_ms));
      self.sent = Some(pcm.len());
      self.voiced_ms = voiced_ms;
    } else {
      self.sent = Some(sent);
    }
  }

  fn end(&mut self, utterance: &Utterance) {
    // The pause that ended it was already handed over, so there is rarely anything left.
    self.audio(utterance.start_ms, self.voiced_ms, &utterance.pcm, true);
    self.sent = None;
    let _ = self.tx.send(LiveMsg::End(utterance.end_ms, utterance.cut));
  }
}

/// Runs on a capture thread: feeds the segmenter and passes speech on to the live worker.
struct SegmentSink {
  segmenter: Segmenter,
  speaking: Arc<AtomicBool>,
  live: Option<LiveFeed>,
}

impl SegmentSink {
  fn push(&mut self, frame: &[i16]) {
    let ended = self.segmenter.push(frame);
    if let Some(live) = self.live.as_mut() {
      if let Some(utterance) = &ended {
        live.end(utterance);
      } else if let Some(speech) = self.segmenter.progress().filter(|p| p.confirmed) {
        // Clicks and key presses never get this far, so no stream is opened for them.
        live.audio(speech.start_ms, speech.voiced_ms, speech.pcm, false);
      }
    }
    self.speaking.store(self.segmenter.speaking(), Ordering::Relaxed);
  }
}

impl Drop for SegmentSink {
  fn drop(&mut self) {
    // Capture stopped mid-sentence: the last words still count.
    if let (Some(utterance), Some(live)) = (self.segmenter.flush(), self.live.as_mut()) {
      live.end(&utterance);
    }
    self.speaking.store(false, Ordering::Relaxed);
  }
}

/// What an utterance's own task hears from its channel's worker.
enum Feed {
  Pcm(Vec<i16>, i64),
  End(i64),
}

struct Worker {
  channel: &'static str,
  stt: Stt,
  events: Arc<dyn TakeEvents>,
  cancel: CancellationToken,
  pending: Arc<AtomicUsize>,
  /// Shared by both channels: one bad key stops live text everywhere, reported once.
  dead: Arc<AtomicBool>,
  /// Failed utterances in a row on this channel.
  failures: AtomicUsize,
  /// Provider streams open at once, across both channels.
  slots: Arc<Semaphore>,
}

/// A provider stream and what comes back from it. Dropping it stops the stream.
struct Open {
  audio: mpsc::Sender<AudioMsg>,
  events: mpsc::Receiver<(SessionId, SttEvent)>,
  _stop: DropGuard,
}

impl Open {
  /// Hands audio to the provider. A stream that is gone says why in its last event.
  async fn feed(&self, pcm: &[i16]) -> bool {
    for chunk in pcm.chunks(LIVE_CHUNK) {
      if self.audio.send(AudioMsg::Pcm(chunk.to_vec())).await.is_err() {
        return false;
      }
    }
    true
  }
}

/// The next event of a stream that may not be open; waits forever when there is none.
async fn next_event(stream: &mut Option<Open>) -> Option<SttEvent> {
  match stream {
    Some(open) => open.events.recv().await.map(|(_, event)| event),
    None => std::future::pending().await,
  }
}

impl Worker {
  async fn run(self, rx: mpsc::UnboundedReceiver<LiveMsg>) {
    if self.stt.adapter.finals_at_pauses() {
      self.continuous(rx).await
    } else {
      Arc::new(self).utterances(rx).await
    }
  }

  fn open(&self) -> Open {
    let (audio, audio_rx) = mpsc::channel(64);
    let (events_tx, events) = mpsc::channel(256);
    let stop = self.cancel.child_token();
    self.stt.adapter.spawn(StreamCtx {
      session_id: SessionId::new_v4(),
      options: self.stt.options.clone(),
      audio: audio_rx,
      events: events_tx,
      cancel: stop.clone(),
    });
    Open {
      audio,
      events,
      _stop: stop.drop_guard(),
    }
  }

  /// A failed stream counts against live text; enough of them, or one that cannot get better,
  /// ends it for the take.
  fn failed(&self, error: &ProviderError, failures: usize) {
    tracing::warn!(channel = self.channel, error = %error, failures, "live text failed");
    if (fatal(error) || failures >= MAX_LIVE_FAILURES) && !self.dead.swap(true, Ordering::SeqCst) {
      self.events.live_stopped(error);
    }
  }

  /// One stream for the whole take. The provider ends each sentence at the pause, so text never
  /// waits for a connection and long speech is never cut into pieces for it.
  async fn continuous(self, mut rx: mpsc::UnboundedReceiver<LiveMsg>) {
    // Opened before anyone speaks: the first words are as quick as the rest.
    let mut stream = Some(self.open());
    let mut failures = 0;
    // Positions in the channel: where the utterance being spoken began, its last loud audio, and
    // the end of the text passed on. Text is timed by when it arrives, which is close enough
    // until the clean pass.
    let (mut began_ms, mut voiced_ms, mut text_ms) = (0, 0, 0);
    let mut shown = false;
    // The utterance before this one was cut at the length limit: the sentence simply goes on.
    let mut cut = false;
    let text = |final_text: &str, voiced_ms: i64, text_ms: &mut i64| {
      let end_ms = voiced_ms.max(*text_ms + 1);
      self.events.segment(self.channel, *text_ms, end_ms, final_text);
      *text_ms = end_ms;
    };
    loop {
      tokio::select! {
        _ = self.cancel.cancelled() => return,
        msg = rx.recv() => match msg {
          Some(LiveMsg::Start(start_ms)) => {
            began_ms = start_ms;
            // After a pause the earlier words are done, so new text starts here.
            if !std::mem::take(&mut cut) {
              text_ms = text_ms.max(start_ms);
            }
            voiced_ms = voiced_ms.max(start_ms);
            if stream.is_none() && !self.dead.load(Ordering::SeqCst) {
              stream = Some(self.open());
            }
          }
          Some(LiveMsg::Pcm(pcm, voiced)) => {
            voiced_ms = voiced;
            if let Some(open) = &stream {
              open.feed(&pcm).await;
            }
          }
          Some(LiveMsg::End(_, mid_speech)) => {
            cut = mid_speech;
            // Never after a cut: silence in the middle of a word would break it.
            if let Some(open) = stream.as_ref().filter(|_| !cut) {
              open.feed(&[0; PAUSE_PAD]).await;
            }
            self.pending.fetch_sub(1, Ordering::SeqCst);
          }
          None => break,
        },
        event = next_event(&mut stream) => match event {
          Some(SttEvent::Final(final_text)) => match final_text.trim() {
            "" => {
              if std::mem::take(&mut shown) {
                self.events.interim(self.channel, began_ms, "");
              }
            }
            final_text => {
              failures = 0;
              text(final_text, voiced_ms, &mut text_ms);
            }
          },
          Some(SttEvent::Interim(words)) => {
            let words = words.trim();
            if !words.is_empty() {
              shown = true;
              self.events.interim(self.channel, began_ms, words);
            }
          }
          Some(SttEvent::Failed(e)) => {
            stream = None;
            failures += 1;
            self.failed(&e, failures);
            if std::mem::take(&mut shown) {
              self.events.interim(self.channel, began_ms, "");
            }
          }
          // Ended without being asked to: the next utterance opens a new one.
          Some(SttEvent::Finalized) | None => stream = None,
          Some(_) => {}
        },
      }
    }
    // Capture stopped: the last words get a moment to arrive.
    if let Some(open) = stream.as_mut() {
      let _ = open.audio.send(AudioMsg::Finish).await;
      let deadline = tokio::time::Instant::now() + self.stt.pace.finalize_timeout;
      loop {
        tokio::select! {
          _ = self.cancel.cancelled() => return,
          _ = tokio::time::sleep_until(deadline) => break,
          event = open.events.recv() => match event {
            Some((_, SttEvent::Final(final_text))) => {
              if !final_text.trim().is_empty() {
                text(final_text.trim(), voiced_ms, &mut text_ms);
              }
            }
            Some((_, SttEvent::Finalized | SttEvent::Failed(_))) | None => break,
            Some(_) => {}
          },
        }
      }
    }
    if shown {
      self.events.interim(self.channel, began_ms, "");
    }
  }

  /// A stream per utterance, for providers that only answer once an utterance is complete.
  async fn utterances(self: Arc<Self>, mut rx: mpsc::UnboundedReceiver<LiveMsg>) {
    let this = self;
    // The end of one utterance and the start of the next overlap, so each has its own task.
    let mut tasks = JoinSet::new();
    let mut current: Option<mpsc::UnboundedSender<Feed>> = None;
    loop {
      let msg = tokio::select! {
        _ = this.cancel.cancelled() => break,
        msg = rx.recv() => match msg {
          Some(msg) => msg,
          None => break,
        },
      };
      match msg {
        LiveMsg::Start(_) if this.dead.load(Ordering::SeqCst) => {
          current = None;
          this.pending.fetch_sub(1, Ordering::SeqCst);
        }
        LiveMsg::Start(start_ms) => {
          let (tx, feed) = mpsc::unbounded_channel();
          current = Some(tx);
          let worker = this.clone();
          tasks.spawn(async move { worker.utterance(start_ms, feed).await });
        }
        LiveMsg::Pcm(pcm, voiced_ms) => {
          if let Some(tx) = &current {
            let _ = tx.send(Feed::Pcm(pcm, voiced_ms));
          }
        }
        LiveMsg::End(end_ms, _) => {
          if let Some(tx) = current.take() {
            let _ = tx.send(Feed::End(end_ms));
          }
        }
      }
      while tasks.try_join_next().is_some() {}
    }
    drop(current);
    // Capture stopped: text still on its way gets to arrive, unless live text is abandoned.
    loop {
      tokio::select! {
        _ = this.cancel.cancelled() => return tasks.shutdown().await,
        done = tasks.join_next() => if done.is_none() {
          return;
        },
      }
    }
  }

  async fn utterance(&self, start_ms: i64, feed: mpsc::UnboundedReceiver<Feed>) {
    let mut shown = false;
    match self.stream(start_ms, feed, &mut shown).await {
      Ok(()) => self.failures.store(0, Ordering::SeqCst),
      Err(_) if self.cancel.is_cancelled() => {}
      Err(e) => self.failed(&e, self.failures.fetch_add(1, Ordering::SeqCst) + 1),
    }
    if shown {
      self.events.interim(self.channel, start_ms, "");
    }
    self.pending.fetch_sub(1, Ordering::SeqCst);
  }

  /// Sends one utterance to the provider as it is spoken and passes text on as it arrives.
  async fn stream(
    &self,
    start_ms: i64,
    mut feed: mpsc::UnboundedReceiver<Feed>,
    shown: &mut bool,
  ) -> Result<(), ProviderError> {
    let cancelled = || ProviderError::Protocol("cancelled".into());
    // With every stream taken, this utterance waits its turn; its audio is kept meanwhile.
    let _slot = tokio::select! {
      _ = self.cancel.cancelled() => return Err(cancelled()),
      slot = self.slots.acquire() => slot.map_err(|_| cancelled())?,
    };
    // Dropped, and the provider stream with it, however this function returns.
    let mut open = self.open();
    let mut sending = true;
    // Positions in the channel: the last loud audio handed to the provider, and the end of the
    // text passed on. Text is timed by when it arrives, which is close enough until the clean pass.
    let mut voiced_ms = start_ms;
    let mut text_ms = start_ms;
    // Once the utterance is over: where it ended and how long the last words may take.
    let mut ended: Option<(i64, tokio::time::Instant)> = None;
    let mut patience = self.stt.pace.finalize_timeout;
    // Text that arrives after the end is passed on as one piece.
    let mut tail: Vec<String> = Vec::new();
    let result = loop {
      let deadline = ended.map(|(_, at)| at + patience);
      tokio::select! {
        _ = self.cancel.cancelled() => break Err(cancelled()),
        _ = tokio::time::sleep_until(deadline.unwrap_or_else(tokio::time::Instant::now)), if deadline.is_some() => {
          break Err(ProviderError::Timeout);
        }
        msg = feed.recv(), if sending => match msg {
          Some(Feed::Pcm(pcm, voiced)) => {
            voiced_ms = voiced;
            sending = open.feed(&pcm).await;
          }
          end => {
            // A worker that went away without a word means the audio is over too.
            let end_ms = match end {
              Some(Feed::End(end_ms)) => end_ms,
              _ => voiced_ms,
            };
            let _ = open.audio.send(AudioMsg::Finish).await;
            sending = false;
            ended = Some((end_ms, tokio::time::Instant::now()));
          }
        },
        ev = open.events.recv() => match ev {
          Some((_, SttEvent::Final(text))) => match (text.trim(), ended.is_some()) {
            ("", _) => {
              if std::mem::take(shown) {
                self.events.interim(self.channel, start_ms, "");
              }
            }
            (text, true) => tail.push(text.to_string()),
            (text, false) => {
              let end_ms = voiced_ms.max(text_ms + 1);
              self.events.segment(self.channel, text_ms, end_ms, text);
              text_ms = end_ms;
            }
          },
          Some((_, SttEvent::Interim(text))) => {
            let text = text.trim();
            if !text.is_empty() {
              *shown = true;
              self.events.interim(self.channel, start_ms, text);
            }
          }
          Some((_, SttEvent::Finalized)) => break Ok(()),
          // Batch transcription and failover both need time to work through the whole audio.
          Some((_, SttEvent::Reconnecting | SttEvent::BatchProcessing)) => {
            patience = self.stt.pace.finalize_timeout + Duration::from_millis(RECOVERY_BUDGET_MS);
          }
          Some((_, SttEvent::Failed(e))) => break Err(e),
          Some(_) => {}
          None => break Err(ProviderError::Protocol("stream ended".into())),
        }
      }
    };
    if let Some((end_ms, _)) = ended.filter(|_| !tail.is_empty() && !self.cancel.is_cancelled()) {
      self
        .events
        .segment(self.channel, text_ms, end_ms.max(text_ms + 1), &tail.join(" "));
    }
    result
  }
}

/// Live text still being produced after capture stopped.
pub struct LiveTail {
  workers: Vec<tauri::async_runtime::JoinHandle<()>>,
  cancel: CancellationToken,
}

impl LiveTail {
  /// Waits for every queued utterance.
  pub async fn drain(self) {
    for w in self.workers {
      let _ = w.await;
    }
  }

  /// Drops queued utterances (the clean pass will transcribe the stored audio instead).
  pub fn abandon(self) {
    self.cancel.cancel();
  }

  pub fn cancel_token(&self) -> CancellationToken {
    self.cancel.clone()
  }
}

pub struct Stopped {
  /// Length of the take: the longer of the two channels, which are padded to match.
  pub duration_ms: i64,
  pub live: LiveTail,
}

pub struct Take {
  mic: Capture,
  system: SystemCapture,
  mic_writer: RecordingWriter,
  system_writer: RecordingWriter,
  shared: Arc<TakeShared>,
  workers: Vec<tauri::async_runtime::JoinHandle<()>>,
  cancel: CancellationToken,
  started: Instant,
}

/// Appends silence so a staging file holds `want` samples.
pub(super) fn pad_staging(path: &Path, have: u64, want: u64) {
  if want <= have {
    return;
  }
  let zeros = vec![0u8; ((want - have) * 2) as usize];
  let result = std::fs::OpenOptions::new()
    .append(true)
    .open(path)
    .and_then(|mut f| f.write_all(&zeros));
  if let Err(e) = result {
    tracing::warn!(error = %e.kind(), "could not pad a meeting channel");
  }
}

impl Take {
  /// Opens both channels and starts writing them to disk. Blocks while the microphone opens.
  pub fn start(cfg: TakeConfig, events: Arc<dyn TakeEvents>) -> Result<Take, String> {
    let file_error = |e| format!("Could not create the recording file ({e}).");
    let mic_writer = RecordingWriter::create(&cfg.mic_staging).map_err(file_error)?;
    let system_writer = RecordingWriter::create(&cfg.system_staging).map_err(file_error)?;
    let shared = Arc::new(TakeShared::default());
    let cancel = CancellationToken::new();
    let dead = Arc::new(AtomicBool::new(false));
    // Both channels talking at once need a stream each, whatever the provider's own count is.
    let slots = Arc::new(Semaphore::new(
      cfg.live.as_ref().map_or(2, |stt| stt.adapter.parallel_streams().max(2)),
    ));
    let mut workers = Vec::new();

    let mut sinks = |channel: &'static str, writer: &RecordingWriter, speaking: &Arc<AtomicBool>| -> Vec<FrameSink> {
      let live = cfg.live.as_ref().map(|stt| {
        let (tx, rx) = mpsc::unbounded_channel();
        let worker = Worker {
          channel,
          stt: stt.clone(),
          events: events.clone(),
          cancel: cancel.clone(),
          pending: shared.pending.clone(),
          dead: dead.clone(),
          failures: AtomicUsize::new(0),
          slots: slots.clone(),
        };
        workers.push(tauri::async_runtime::spawn(worker.run(rx)));
        LiveFeed {
          tx,
          pending: shared.pending.clone(),
          sent: None,
          voiced_ms: 0,
        }
      });
      // Without live text the segmenter still runs: it drives the "speaking" indicators.
      let mut segments = SegmentSink {
        segmenter: Segmenter::new(SegmenterConfig::LIVE),
        speaking: speaking.clone(),
        live,
      };
      vec![writer.sink(), Box::new(move |frame: &[i16]| segments.push(frame))]
    };
    let mic_sinks = sinks(CHANNEL_MIC, &mic_writer, &shared.mic_speaking);
    let system_sinks = sinks(CHANNEL_SYSTEM, &system_writer, &shared.system_speaking);

    let lost = shared.mic_lost.clone();
    let mic = Capture::start(
      cfg.mic,
      CaptureOutputs {
        provider: None,
        levels: shared.mic_levels.clone(),
        frame_sinks: mic_sinks,
        on_device_lost: Box::new(move || lost.store(true, Ordering::SeqCst)),
      },
    )
    .map_err(|e| {
      cancel.cancel();
      let mut text = e.to_string();
      if let Some(first) = text.get_mut(..1) {
        first.make_ascii_uppercase();
      }
      format!("{text}.")
    })?;
    // The system channel's clock starts here, right as the microphone begins delivering audio.
    let system = SystemCapture::start(
      cfg.system_synthetic,
      SystemOutputs {
        levels: shared.system_levels.clone(),
        frame_sinks: system_sinks,
        heard: shared.system_heard.clone(),
      },
    )
    .map_err(|e| {
      cancel.cancel();
      format!("Could not start recording system audio ({e}).")
    })?;
    Ok(Take {
      mic,
      system,
      mic_writer,
      system_writer,
      shared,
      workers,
      cancel,
      started: Instant::now(),
    })
  }

  pub fn shared(&self) -> Arc<TakeShared> {
    self.shared.clone()
  }

  pub fn started(&self) -> Instant {
    self.started
  }

  /// Stops both channels, flushes them to disk, and makes the two files the same length.
  /// Blocks briefly; call from a blocking-capable context.
  pub fn stop(self) -> Stopped {
    let Take {
      mic,
      system,
      mic_writer,
      system_writer,
      workers,
      cancel,
      ..
    } = self;
    let mic_stats = mic.stop();
    let system_frames = system.stop();
    let (mic_path, system_path) = (mic_writer.path().to_path_buf(), system_writer.path().to_path_buf());
    // Both captures are stopped, so every sink has been dropped and flushed.
    let mic_info = mic_writer.close();
    let system_info = system_writer.close();
    let dropped = mic_info.dropped_chunks + system_info.dropped_chunks;
    let errors = mic_info.write_errors + system_info.write_errors;
    if dropped + errors > 0 {
      tracing::error!(dropped, errors, "meeting audio was lost while writing to disk");
    }
    let samples = mic_info.samples.max(system_info.samples);
    pad_staging(&mic_path, mic_info.samples, samples);
    pad_staging(&system_path, system_info.samples, samples);
    tracing::info!(
      mic_frames = mic_stats.frames,
      system_frames,
      overruns = mic_stats.ring_overruns,
      ms = samples * 1000 / SAMPLE_RATE as u64,
      "meeting take stopped"
    );
    Stopped {
      duration_ms: (samples * 1000 / SAMPLE_RATE as u64) as i64,
      live: LiveTail { workers, cancel },
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::providers::mock::{MockAdapter, MockBehavior};
  use std::sync::Mutex;

  #[derive(Default)]
  struct Seen {
    segments: Mutex<Vec<(&'static str, i64, i64, String)>>,
    interims: Mutex<Vec<(&'static str, i64, String)>>,
    stopped: Mutex<Vec<ProviderError>>,
  }

  impl TakeEvents for Seen {
    fn segment(&self, channel: &'static str, start_ms: i64, end_ms: i64, text: &str) {
      self
        .segments
        .lock()
        .unwrap()
        .push((channel, start_ms, end_ms, text.to_string()));
    }
    fn interim(&self, channel: &'static str, utterance_ms: i64, text: &str) {
      self
        .interims
        .lock()
        .unwrap()
        .push((channel, utterance_ms, text.to_string()));
    }
    fn live_stopped(&self, error: &ProviderError) {
      self.stopped.lock().unwrap().push(error.clone());
    }
  }

  fn tone(ms: usize) -> Vec<i16> {
    (0..ms * 16)
      .map(|i| ((i as f32 / 16_000.0 * 200.0 * std::f32::consts::TAU).sin() * 9_000.0) as i16)
      .collect()
  }

  fn speech(lead_ms: usize, speech_ms: usize) -> Arc<Vec<i16>> {
    let mut v = vec![0i16; lead_ms * 16];
    v.extend(tone(speech_ms));
    Arc::new(v)
  }

  fn stt(behavior: MockBehavior) -> Stt {
    Stt {
      adapter: Arc::new(MockAdapter::new("mock", behavior)),
      options: SttOptions {
        model: "mock-1".into(),
        language: "en".into(),
        keyterms: vec![],
      },
      pace: Pace {
        speed: 0,
        finalize_timeout: Duration::from_secs(2),
      },
    }
  }

  fn config(dir: &Path, mic: Arc<Vec<i16>>, system: Arc<Vec<i16>>, live: Option<Stt>) -> TakeConfig {
    TakeConfig {
      mic: CaptureConfig {
        device_id: None,
        echo_cancellation: false,
        noise_suppression: false,
        synthetic: Some(mic),
      },
      system_synthetic: Some(system),
      mic_staging: dir.join("take-0.mic.pcm"),
      system_staging: dir.join("take-0.system.pcm"),
      live,
    }
  }

  fn dir() -> PathBuf {
    let d = std::env::temp_dir().join(format!("dh-take-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&d).unwrap();
    d
  }

  fn samples(path: &Path) -> Vec<i16> {
    crate::audio::recording::read_staging(path).unwrap()
  }

  #[tokio::test(flavor = "multi_thread")]
  async fn both_channels_reach_disk_with_equal_length_and_live_text_per_channel() {
    let d = dir();
    let seen = Arc::new(Seen::default());
    // You speak first, they answer a little later.
    let cfg = config(
      &d,
      speech(100, 600),
      speech(1_000, 500),
      Some(stt(MockBehavior::Transcribe(vec!["hello there".into()]))),
    );
    let (mic_path, system_path) = (cfg.mic_staging.clone(), cfg.system_staging.clone());
    let events: Arc<dyn TakeEvents> = seen.clone();
    let take = tokio::task::spawn_blocking(move || Take::start(cfg, events))
      .await
      .unwrap()
      .unwrap();
    let shared = take.shared();
    tokio::time::sleep(Duration::from_millis(2_600)).await;
    let stopped = tokio::task::spawn_blocking(move || take.stop()).await.unwrap();
    stopped.live.drain().await;

    let (mic, system) = (samples(&mic_path), samples(&system_path));
    assert_eq!(mic.len(), system.len(), "channels are padded to the same length");
    assert_eq!(stopped.duration_ms, mic.len() as i64 / 16);
    assert!(
      (2_400..=3_400).contains(&stopped.duration_ms),
      "{}",
      stopped.duration_ms
    );
    // Each channel holds its own audio: loud where its source spoke, silent elsewhere.
    let loud = |v: &[i16]| v.iter().filter(|s| s.abs() > 4_000).count() as i64 / 16;
    assert!(
      (300..=620).contains(&loud(&mic[..16 * 800])),
      "mic speech near the start"
    );
    assert_eq!(loud(&mic[16 * 900..]), 0);
    assert_eq!(loud(&system[..16 * 900]), 0, "their audio is not in the first second");
    assert!(loud(&system[16 * 900..]) >= 250);

    let segments = seen.segments.lock().unwrap().clone();
    assert_eq!(segments.len(), 2, "{segments:?}");
    let you = segments.iter().find(|s| s.0 == CHANNEL_MIC).unwrap();
    let them = segments.iter().find(|s| s.0 == CHANNEL_SYSTEM).unwrap();
    assert!(
      you.1 < 300 && you.2 > you.1 && you.2 <= 1_000,
      "your text sits inside your speech: {you:?}"
    );
    assert!(
      them.1 >= 600 && them.1 < 1_100,
      "theirs starts about a second in: {them:?}"
    );
    assert_eq!(you.3, "hello there");
    // Words in progress are shown, then taken away when the utterance is done.
    let interims = seen.interims.lock().unwrap().clone();
    for channel in [CHANNEL_MIC, CHANNEL_SYSTEM] {
      let mine: Vec<_> = interims.iter().filter(|i| i.0 == channel).collect();
      assert_eq!(mine.first().map(|i| i.2.as_str()), Some("hello there"), "{interims:?}");
      assert_eq!(mine.last().map(|i| i.2.as_str()), Some(""), "{interims:?}");
    }
    assert_eq!(shared.pending.load(Ordering::SeqCst), 0);
    assert!(seen.stopped.lock().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(d);
  }

  #[tokio::test(flavor = "multi_thread")]
  async fn text_arrives_while_someone_is_still_talking_and_the_rest_at_the_end() {
    let d = dir();
    let seen = Arc::new(Seen::default());
    // The provider has a phrase ready for every 100 ms it hears, and more once the audio ends.
    let phrases: Vec<String> = (0..60).map(|i| format!("w{i}")).collect();
    let cfg = config(
      &d,
      speech(100, 2_500),
      Arc::new(Vec::new()),
      Some(stt(MockBehavior::Transcribe(phrases.clone()))),
    );
    let events: Arc<dyn TakeEvents> = seen.clone();
    let take = tokio::task::spawn_blocking(move || Take::start(cfg, events))
      .await
      .unwrap()
      .unwrap();
    let shared = take.shared();
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    let early = seen.segments.lock().unwrap().len();
    assert!(early >= 3, "text is there mid-sentence: {early}");
    assert!(
      shared.mic_speaking.load(Ordering::Relaxed),
      "and they are still talking"
    );
    assert_eq!(shared.pending.load(Ordering::SeqCst), 1);
    tokio::time::sleep(Duration::from_millis(2_300)).await;
    let stopped = tokio::task::spawn_blocking(move || take.stop()).await.unwrap();
    stopped.live.drain().await;

    let segments = seen.segments.lock().unwrap().clone();
    let said: Vec<&str> = segments.iter().flat_map(|s| s.3.split(' ')).collect();
    assert_eq!(said, phrases, "every word once, in order");
    assert!(segments[0].1 < 300, "{:?}", segments[0]);
    for pair in segments.windows(2) {
      assert_eq!(pair[1].1, pair[0].2, "pieces follow each other without gaps: {pair:?}");
    }
    let last = segments.last().unwrap();
    assert!(last.3.contains(' '), "what came after the end is one piece: {last:?}");
    assert!(
      (2_600..=3_000).contains(&last.2),
      "and ends where the speech did: {last:?}"
    );
    assert_eq!(shared.pending.load(Ordering::SeqCst), 0);
    assert!(seen.stopped.lock().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(d);
  }

  #[tokio::test(flavor = "multi_thread")]
  async fn a_provider_that_ends_sentences_itself_gets_one_stream_per_channel() {
    let d = dir();
    let seen = Arc::new(Seen::default());
    let phrases: Vec<String> = (0..200).map(|i| format!("w{i}")).collect();
    let adapter = MockAdapter::new("mock", MockBehavior::Transcribe(phrases)).finals_at_pauses();
    let streams = adapter.streams.clone();
    let live = Stt {
      adapter: Arc::new(adapter),
      ..stt(MockBehavior::HangOnFinish)
    };
    // You say two things with a long pause between them; they say one.
    let mut mic = tone(600);
    mic.extend(vec![0i16; 16 * 1_500]);
    mic.extend(tone(600));
    let cfg = config(&d, Arc::new(mic), speech(1_000, 500), Some(live));
    let events: Arc<dyn TakeEvents> = seen.clone();
    let take = tokio::task::spawn_blocking(move || Take::start(cfg, events))
      .await
      .unwrap()
      .unwrap();
    let shared = take.shared();
    tokio::time::sleep(Duration::from_millis(1_300)).await;
    let early = seen
      .segments
      .lock()
      .unwrap()
      .iter()
      .filter(|s| s.0 == CHANNEL_MIC)
      .count();
    assert!(early >= 3, "text is there before the pause is over: {early}");
    tokio::time::sleep(Duration::from_millis(2_600)).await;
    let stopped = tokio::task::spawn_blocking(move || take.stop()).await.unwrap();
    stopped.live.drain().await;

    assert_eq!(
      streams.load(Ordering::SeqCst),
      2,
      "one stream per channel, however often someone speaks"
    );
    let segments = seen.segments.lock().unwrap().clone();
    let mine: Vec<_> = segments.iter().filter(|s| s.0 == CHANNEL_MIC).collect();
    assert!(mine[0].1 < 100, "{:?}", mine[0]);
    for pair in mine.windows(2) {
      assert!(pair[1].1 >= pair[0].2, "text never runs backwards: {pair:?}");
    }
    assert!(
      mine.iter().any(|s| s.2 <= 800) && mine.iter().any(|s| s.1 >= 1_800),
      "both things you said have text of their own: {mine:?}"
    );
    assert!(
      mine.iter().all(|s| s.2 <= 2_900),
      "nothing is timed after your last word: {mine:?}"
    );
    let theirs = segments.iter().find(|s| s.0 == CHANNEL_SYSTEM).unwrap();
    assert!(theirs.1 >= 600, "{theirs:?}");
    assert_eq!(shared.pending.load(Ordering::SeqCst), 0);
    assert!(seen.stopped.lock().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(d);
  }

  #[tokio::test(flavor = "multi_thread")]
  async fn one_open_stream_that_fails_is_replaced_and_a_rejected_key_ends_live_text() {
    for (error, live_ends) in [(ProviderError::Network, false), (ProviderError::Auth, true)] {
      let d = dir();
      let seen = Arc::new(Seen::default());
      let adapter = MockAdapter::new("mock", MockBehavior::FailMidStream(error.clone())).finals_at_pauses();
      let streams = adapter.streams.clone();
      let live = Stt {
        adapter: Arc::new(adapter),
        ..stt(MockBehavior::HangOnFinish)
      };
      let mut mic = tone(400);
      mic.extend(vec![0i16; 16 * 1_200]);
      mic.extend(tone(400));
      let cfg = config(&d, Arc::new(mic), Arc::new(Vec::new()), Some(live));
      let mic_path = cfg.mic_staging.clone();
      let events: Arc<dyn TakeEvents> = seen.clone();
      let take = tokio::task::spawn_blocking(move || Take::start(cfg, events))
        .await
        .unwrap()
        .unwrap();
      tokio::time::sleep(Duration::from_millis(2_800)).await;
      let stopped = tokio::task::spawn_blocking(move || take.stop()).await.unwrap();
      stopped.live.drain().await;
      let opened = streams.load(Ordering::SeqCst);
      if live_ends {
        // Your stream fails at your first words; theirs never hears anything and stays open.
        assert_eq!(opened, 2, "no new stream after a rejected key");
        assert_eq!(*seen.stopped.lock().unwrap(), vec![ProviderError::Auth]);
      } else {
        assert_eq!(opened, 3, "the second thing you say opens a new stream");
        assert!(seen.stopped.lock().unwrap().is_empty(), "two failures are not the end");
      }
      assert!(seen.segments.lock().unwrap().is_empty());
      assert!(samples(&mic_path).len() >= 16 * 2_400, "the audio is still on disk");
      let _ = std::fs::remove_dir_all(d);
    }
  }

  #[tokio::test(flavor = "multi_thread")]
  async fn a_rejected_key_stops_live_text_once_and_recording_continues() {
    let d = dir();
    let seen = Arc::new(Seen::default());
    let cfg = config(
      &d,
      speech(50, 400),
      speech(50, 400),
      Some(stt(MockBehavior::FailOnConnect(ProviderError::Auth))),
    );
    let mic_path = cfg.mic_staging.clone();
    let events: Arc<dyn TakeEvents> = seen.clone();
    let take = tokio::task::spawn_blocking(move || Take::start(cfg, events))
      .await
      .unwrap()
      .unwrap();
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    let stopped = tokio::task::spawn_blocking(move || take.stop()).await.unwrap();
    stopped.live.drain().await;
    assert!(seen.segments.lock().unwrap().is_empty());
    assert_eq!(
      *seen.stopped.lock().unwrap(),
      vec![ProviderError::Auth],
      "reported once for both channels"
    );
    assert!(samples(&mic_path).len() >= 16 * 1_200, "the audio is still on disk");
    let _ = std::fs::remove_dir_all(d);
  }

  #[tokio::test(flavor = "multi_thread")]
  async fn without_live_text_audio_and_speaking_state_still_work() {
    let d = dir();
    let seen = Arc::new(Seen::default());
    let cfg = config(&d, speech(0, 2_000), Arc::new(Vec::new()), None);
    let system_path = cfg.system_staging.clone();
    let events: Arc<dyn TakeEvents> = seen.clone();
    let take = tokio::task::spawn_blocking(move || Take::start(cfg, events))
      .await
      .unwrap()
      .unwrap();
    let shared = take.shared();
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert!(shared.mic_speaking.load(Ordering::Relaxed));
    assert!(!shared.system_speaking.load(Ordering::Relaxed));
    assert!(shared.mic_levels.take().is_some_and(|l| l.rms_db > -30.0));
    let stopped = tokio::task::spawn_blocking(move || take.stop()).await.unwrap();
    assert!(
      !shared.mic_speaking.load(Ordering::Relaxed),
      "cleared when capture ends"
    );
    stopped.live.drain().await;
    assert!(seen.segments.lock().unwrap().is_empty());
    assert!(samples(&system_path).iter().all(|s| *s == 0));
    let _ = std::fs::remove_dir_all(d);
  }

  #[tokio::test(flavor = "multi_thread")]
  async fn abandoning_live_text_stops_a_stuck_provider() {
    let d = dir();
    let seen = Arc::new(Seen::default());
    let cfg = config(
      &d,
      speech(0, 500),
      Arc::new(Vec::new()),
      Some(stt(MockBehavior::HangOnFinish)),
    );
    let events: Arc<dyn TakeEvents> = seen.clone();
    let take = tokio::task::spawn_blocking(move || Take::start(cfg, events))
      .await
      .unwrap()
      .unwrap();
    tokio::time::sleep(Duration::from_millis(1_400)).await;
    let stopped = tokio::task::spawn_blocking(move || take.stop()).await.unwrap();
    let cancel = stopped.live.cancel_token();
    stopped.live.abandon();
    assert!(cancel.is_cancelled());
    assert!(seen.segments.lock().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(d);
  }

  #[test]
  fn padding_extends_the_shorter_channel_with_silence() {
    let d = dir();
    let p = d.join("x.pcm");
    std::fs::write(&p, [1u8, 0, 2, 0]).unwrap();
    pad_staging(&p, 2, 5);
    assert_eq!(samples(&p), [1, 2, 0, 0, 0]);
    pad_staging(&p, 5, 3);
    assert_eq!(samples(&p).len(), 5, "never truncates");
    let _ = std::fs::remove_dir_all(d);
  }

  #[test]
  fn only_configuration_errors_are_fatal() {
    assert!(fatal(&ProviderError::MissingKey));
    assert!(fatal(&ProviderError::Auth));
    assert!(fatal(&ProviderError::QuotaExceeded));
    assert!(!fatal(&ProviderError::Network));
    assert!(!fatal(&ProviderError::Timeout));
    assert!(!fatal(&ProviderError::RateLimited));
  }
}
