//! What happens to a meeting after Stop: the raw audio becomes Ogg Opus, the stored audio is
//! transcribed again for a cleaner transcript, and the chat model writes a title and a summary.
//!
//! Every step is safe to repeat and safe to interrupt. Raw audio is deleted only after its
//! encoded copy was verified, and the live transcript stays visible until a clean pass has
//! fully replaced it.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use super::llm::{self, ChatError, Endpoint};
use super::prompts::{self, Para};
use super::recorder::{fatal, Stt};
use super::store::{MeetingStore, CHANNELS};
use super::vad::{Segmenter, SegmenterConfig, Utterance};
use crate::audio::dsp::FRAME;
use crate::audio::recording::{
  decode_ogg_opus_range, encode_staging_stream, OpusPcmReader, RecordingError, SAMPLE_RATE,
};
use crate::db::meetings::{audio_state, summary_status, MeetingRow, NewSegment, TakeRow};
use crate::db::Db;
use crate::providers::replay::Pace;
use crate::providers::{ProviderError, TimedWord};

/// Live utterances are sent as they are spoken, so only the wait for the last words applies.
pub const LIVE_PACE: Pace = Pace {
  speed: 8,
  finalize_timeout: Duration::from_secs(30),
};
/// Clean-pass chunks are up to 30 s and may queue behind each other on a local model.
pub const CLEAN_PACE: Pace = Pace {
  speed: 6,
  finalize_timeout: Duration::from_secs(120),
};

const SAMPLES_PER_MS: i64 = SAMPLE_RATE as i64 / 1000;

/// Length of a take's raw audio on disk (the longer channel). Used after a crash, when the
/// length was never written down.
pub fn staging_ms(store: &MeetingStore, meeting: &str, take: i64) -> i64 {
  CHANNELS
    .iter()
    .filter_map(|c| store.staging(meeting, take, c))
    .filter_map(|p| std::fs::metadata(p).ok())
    .map(|m| (m.len() / 2) as i64 / SAMPLES_PER_MS)
    .max()
    .unwrap_or(0)
}

/// Pads the shorter raw channel with silence so both cover the same time.
pub fn level_staging(store: &MeetingStore, meeting: &str, take: i64) {
  let sizes: Vec<(PathBuf, u64)> = CHANNELS
    .iter()
    .filter_map(|c| store.staging(meeting, take, c))
    .filter_map(|p| std::fs::metadata(&p).ok().map(|m| (p, m.len() / 2)))
    .collect();
  let longest = sizes.iter().map(|(_, n)| *n).max().unwrap_or(0);
  for (path, samples) in sizes {
    super::recorder::pad_staging(&path, samples, longest);
  }
}

/// Encodes a take's raw channels to Ogg Opus. Each raw file is deleted only after its encoded
/// copy was decoded back and checked. Returns the encoded size in bytes.
pub fn encode_take(db: &Db, store: &MeetingStore, meeting: &str, take: i64) -> Result<i64, String> {
  let mut files = Vec::with_capacity(CHANNELS.len());
  for channel in CHANNELS {
    let (Some(staging), Some(archive)) = (
      store.staging(meeting, take, channel),
      store.archive(meeting, take, channel),
    ) else {
      return Err("invalid meeting id".into());
    };
    files.push((channel, staging, archive));
  }
  // Each channel is its own file, so both are encoded (and checked) at the same time.
  let encoded: Vec<Result<i64, String>> = std::thread::scope(|scope| {
    let jobs: Vec<_> = files
      .iter()
      .map(|(channel, staging, archive)| scope.spawn(move || encode_channel(channel, staging, archive)))
      .collect();
    jobs
      .into_iter()
      .map(|job| job.join().unwrap_or_else(|_| Err("the audio encoder stopped".into())))
      .collect()
  });
  let mut bytes = 0i64;
  let mut failure = None;
  for result in encoded {
    match result {
      Ok(b) => bytes += b,
      Err(e) => failure = Some(e),
    }
  }
  let (state, result) = match failure {
    None => (audio_state::ENCODED, Ok(bytes)),
    Some(e) => (audio_state::FAILED, Err(e)),
  };
  db.take_set_audio(meeting, take, state, result.as_ref().copied().unwrap_or(0))
    .map_err(|e| e.to_string())?;
  result
}

/// One channel's raw audio to Ogg Opus. The raw file goes only once its encoded copy was checked;
/// a channel encoded earlier is counted as it is.
fn encode_channel(channel: &str, staging: &Path, archive: &Path) -> Result<i64, String> {
  if staging.exists() {
    let info = encode_staging_stream(staging, archive).map_err(|e| e.to_string())?;
    if let Err(e) = std::fs::remove_file(staging) {
      tracing::warn!(error = %e.kind(), "could not remove raw meeting audio after encoding");
    }
    Ok(info.bytes as i64)
  } else if let Ok(meta) = std::fs::metadata(archive) {
    Ok(meta.len() as i64)
  } else {
    Err(format!("no {channel} audio on disk"))
  }
}

#[derive(Debug, Clone, Copy)]
pub struct PassOptions {
  /// Utterances transcribed at the same time.
  pub concurrency: usize,
  /// Tries per utterance for errors that may pass (network, timeouts, rate limits).
  pub attempts: u32,
  /// Replace the transcript even when the user edited it or the result is much shorter.
  pub force: bool,
}

impl Default for PassOptions {
  fn default() -> Self {
    Self {
      concurrency: 2,
      attempts: 3,
      force: false,
    }
  }
}

#[derive(Debug, PartialEq)]
pub enum PassOutcome {
  /// The clean transcript is now the visible one. `skipped` utterances could not be transcribed.
  Replaced { segments: usize, skipped: usize },
  /// The live transcript stays. The reason is for logs.
  KeptLive(&'static str),
}

#[derive(Debug, PartialEq)]
pub enum PassError {
  Cancelled,
  Audio(String),
  Provider(ProviderError),
  Storage,
}

impl From<rusqlite::Error> for PassError {
  fn from(e: rusqlite::Error) -> Self {
    tracing::warn!(error = %e, "meeting storage failed during the clean pass");
    PassError::Storage
  }
}

/// Decodes one stored channel and cuts it into utterances, on the calling (blocking) thread.
/// `each` returns false to stop early; `moved` gets the position reached in the channel.
fn cut_channel(
  path: &Path,
  cancel: &CancellationToken,
  mut each: impl FnMut(Utterance) -> bool,
  mut moved: impl FnMut(i64),
) -> Result<(), RecordingError> {
  let mut reader = OpusPcmReader::open(path)?;
  let mut segmenter = Segmenter::new(SegmenterConfig::CLEAN);
  let mut pcm: Vec<i16> = Vec::with_capacity(4_096);
  loop {
    if cancel.is_cancelled() {
      return Ok(());
    }
    let more = reader.next_packet(&mut pcm)?;
    let whole = pcm.len() / FRAME * FRAME;
    for frame in pcm[..whole].chunks(FRAME) {
      if let Some(u) = segmenter.push(frame) {
        if !each(u) {
          return Ok(());
        }
      }
    }
    pcm.drain(..whole);
    moved(segmenter.position_ms());
    if !more {
      break;
    }
  }
  if let Some(u) = segmenter.flush() {
    each(u);
  }
  Ok(())
}

/// Cuts each channel of a take into utterances, on a blocking thread. Stops quietly when the
/// receiver is gone or `cancel` fires.
fn utterances(
  channels: Vec<(&'static str, PathBuf)>,
  duration_ms: i64,
  tx: mpsc::Sender<(&'static str, Utterance)>,
  position: Arc<AtomicI64>,
  cancel: CancellationToken,
) -> Result<(), RecordingError> {
  for (i, (channel, path)) in channels.into_iter().enumerate() {
    let mut open = true;
    cut_channel(
      &path,
      &cancel,
      |u| {
        open = tx.blocking_send((channel, u)).is_ok();
        open
      },
      |ms| position.store(i as i64 * duration_ms + ms, Ordering::Relaxed),
    )?;
    if !open || cancel.is_cancelled() {
      return Ok(());
    }
  }
  Ok(())
}

/// Where the voice detector hears speech in a stored channel: the parts a replay would send.
/// `heard` fires at the first speech.
fn speech_regions(
  path: &Path,
  cancel: &CancellationToken,
  heard: oneshot::Sender<()>,
) -> Result<Vec<(i64, i64)>, RecordingError> {
  let mut heard = Some(heard);
  let mut regions = Vec::new();
  cut_channel(
    path,
    cancel,
    |u| {
      regions.push((u.start_ms, u.end_ms));
      if let Some(heard) = heard.take() {
        let _ = heard.send(());
      }
      true
    },
    |_| {},
  )?;
  Ok(regions)
}

/// Lines for the transcript from a provider's words (in order). Only words inside `speech` are
/// kept, as if the quiet parts had never been sent: faint echo of the other side and distant
/// voices stay out, like in the live text. Lines break where the speaker pauses and at the same
/// lengths the replay cuts at, so each stays easy to find a place by.
pub fn lines_from_words(words: &[TimedWord], speech: &[(i64, i64)]) -> Vec<(i64, i64, String)> {
  let cfg = SegmenterConfig::CLEAN;
  let mut out = Vec::new();
  let mut line: Option<(i64, i64, String)> = None;
  for w in words {
    let middle = (w.start_ms + w.end_ms) / 2;
    let region = speech.partition_point(|r| r.1 < middle);
    let text = w.text.trim();
    if text.is_empty() || speech.get(region).is_none_or(|r| r.0 > middle) {
      continue;
    }
    if let Some((start, end, said)) = &line {
      let gap = w.start_ms - end;
      let long = end - start >= cfg.soft_max_ms;
      let sentence_done = said.ends_with(['.', '?', '!']);
      if gap >= cfg.silence_ms
        || (long && (gap >= cfg.soft_silence_ms || sentence_done))
        || w.end_ms - start > cfg.max_ms
      {
        out.extend(line.take());
      }
    }
    match &mut line {
      Some((_, end, said)) => {
        *end = (*end).max(w.end_ms);
        said.push(' ');
        said.push_str(text);
      }
      None => line = Some((w.start_ms, w.end_ms, text.to_string())),
    }
  }
  out.extend(line);
  out
}

/// Runs `call` up to `attempts` times, waiting 1 s and then 3 s between tries, until it works,
/// `give_up` says another try cannot help, or Stop.
async fn with_retry<T, F, Fut>(
  attempts: u32,
  cancel: &CancellationToken,
  what: &'static str,
  give_up: fn(&ProviderError) -> bool,
  mut call: F,
) -> Result<T, ProviderError>
where
  F: FnMut() -> Fut,
  Fut: Future<Output = Result<T, ProviderError>>,
{
  let mut wait = Duration::from_secs(1);
  let mut attempt = 1;
  loop {
    let result = tokio::select! {
      _ = cancel.cancelled() => Err(ProviderError::Protocol("cancelled".into())),
      r = call() => r,
    };
    match result {
      Ok(value) => return Ok(value),
      Err(e) if cancel.is_cancelled() || give_up(&e) || attempt >= attempts => return Err(e),
      Err(e) => {
        tracing::warn!(error = %e, attempt, what, "clean pass request failed; retrying");
        tokio::select! {
          _ = cancel.cancelled() => return Err(e),
          _ = tokio::time::sleep(wait) => {}
        }
        wait *= 3;
        attempt += 1;
      }
    }
  }
}

/// Transcript text found in a take: channel, start and end on the take's timeline, text.
type Found = (&'static str, i64, i64, String);

/// The second pass over one take's stored audio.
pub struct CleanPass<'a> {
  pub db: &'a Db,
  pub store: &'a MeetingStore,
  pub meeting: &'a str,
  pub take: &'a TakeRow,
  pub stt: &'a Stt,
  pub options: PassOptions,
}

impl CleanPass<'_> {
  /// Transcribes the take again and, when the result is sound, makes it the visible transcript
  /// in one transaction. `progress` gets a value from 0 to 1 as the audio is worked through.
  pub async fn run(
    &self,
    cancel: &CancellationToken,
    progress: &(dyn Fn(f64) + Send + Sync),
  ) -> Result<PassOutcome, PassError> {
    let (db, meeting, take) = (self.db, self.meeting, self.take);
    if !self.options.force && db.take_touched(meeting, take.idx)? {
      return Ok(PassOutcome::KeptLive("edited by the user"));
    }
    let channels: Vec<(&'static str, PathBuf)> = CHANNELS
      .iter()
      .filter_map(|c| self.store.archive(meeting, take.idx, c).map(|p| (*c, p)))
      .collect();
    if channels.len() != CHANNELS.len() {
      return Err(PassError::Audio("invalid meeting id".into()));
    }
    if self.stt.adapter.transcribes_files() {
      match self.whole_recordings(&channels, cancel).await {
        Ok(found) => return self.replace(found, 0, progress),
        // The replay below gets its own tries and keeps what it can.
        Err(PassError::Provider(e)) if !fatal(&e) => {
          tracing::warn!(error = %e, "whole-file transcription failed; replaying the audio instead");
        }
        Err(e) => return Err(e),
      }
    }
    let concurrency = self.options.concurrency.max(1);
    let (tx, mut rx) = mpsc::channel::<(&'static str, Utterance)>(concurrency * 2);
    let position = Arc::new(AtomicI64::new(0));
    let total_ms = (take.duration_ms.max(1) * CHANNELS.len() as i64) as f64;
    let producer = {
      let (position, cancel, duration_ms) = (position.clone(), cancel.clone(), take.duration_ms);
      tokio::task::spawn_blocking(move || utterances(channels, duration_ms, tx, position, cancel))
    };

    type Done = (&'static str, i64, i64, Result<String, ProviderError>);
    let mut running: tokio::task::JoinSet<Done> = tokio::task::JoinSet::new();
    let mut open = true;
    let mut found: Vec<Found> = Vec::new();
    let (mut total, mut skipped) = (0usize, 0usize);
    let mut stopped: Option<PassError> = None;
    let mut last_error = None;
    // The cancel branch is always armed, so the end is checked here, not in an `else` branch.
    while open || !running.is_empty() {
      tokio::select! {
        _ = cancel.cancelled() => {
          stopped = Some(PassError::Cancelled);
          break;
        }
        Some(joined) = running.join_next(), if !running.is_empty() => {
          match joined {
            Ok((channel, start, end, Ok(text))) => {
              let text = text.trim();
              if !text.is_empty() {
                found.push((channel, start, end, text.to_string()));
              }
            }
            Ok((_, _, _, Err(e))) if fatal(&e) => {
              stopped = Some(PassError::Provider(e));
              break;
            }
            Ok((_, _, _, Err(e))) => {
              skipped += 1;
              last_error = Some(e);
            }
            Err(_) => skipped += 1,
          }
          progress((position.load(Ordering::Relaxed) as f64 / total_ms).clamp(0.0, 1.0));
        }
        next = rx.recv(), if open && running.len() < concurrency => match next {
          Some((channel, utterance)) => {
            total += 1;
            let (stt, cancel, attempts) = (self.stt.clone(), cancel.clone(), self.options.attempts);
            running.spawn(async move {
              let result = with_retry(attempts, &cancel, "utterance", fatal, || stt.transcribe(&utterance.pcm, &cancel)).await;
              (channel, utterance.start_ms, utterance.end_ms, result)
            });
          }
          None => open = false,
        },
      }
    }
    // Stop the decoder thread before looking at its result.
    drop(rx);
    running.abort_all();
    let produced = producer.await;
    if let Some(error) = stopped {
      return Err(error);
    }
    match produced {
      Ok(Ok(())) => {}
      Ok(Err(e)) => return Err(PassError::Audio(e.to_string())),
      Err(_) => return Err(PassError::Audio("the audio reader stopped".into())),
    }
    if cancel.is_cancelled() {
      return Err(PassError::Cancelled);
    }
    // A few lost utterances in a long meeting are better than no clean transcript; more than
    // that means the provider is not working and the live text is the safer one.
    if skipped > 0 && (total < 10 || skipped * 20 > total) {
      return Err(PassError::Provider(
        last_error.unwrap_or(ProviderError::Protocol("utterance failed".into())),
      ));
    }
    self.replace(found, skipped, progress)
  }

  /// Each channel with speech uploaded once. The voice detector reads the stored audio and marks
  /// which words to keep; the upload starts as soon as it hears the first speech, while it reads
  /// on. A channel without any speech is never sent, so silence is not billed.
  async fn whole_recordings(
    &self,
    channels: &[(&'static str, PathBuf)],
    cancel: &CancellationToken,
  ) -> Result<Vec<Found>, PassError> {
    let started = std::time::Instant::now();
    let (stt, attempts) = (self.stt, self.options.attempts);
    let per_channel = channels.iter().map(|(_, path)| async move {
      let (heard, speech) = oneshot::channel();
      let regions = {
        let (path, cancel) = (path.clone(), cancel.clone());
        tokio::task::spawn_blocking(move || speech_regions(&path, &cancel, heard))
      };
      // Without a sign of speech the detector ended (silence, unreadable audio or Stop) and the
      // words would not be used. An upload that ran out of time is not sent again: the replay
      // gets there sooner than another long wait.
      let give_up = |e: &ProviderError| fatal(e) || *e == ProviderError::Timeout;
      let words = match speech.await {
        Ok(()) => {
          with_retry(attempts, cancel, "recording", give_up, || {
            stt.adapter.transcribe_file(path, &stt.options)
          })
          .await
        }
        Err(_) => Ok(Vec::new()),
      };
      (words, regions.await)
    });
    let results = futures_util::future::join_all(per_channel).await;
    if cancel.is_cancelled() {
      return Err(PassError::Cancelled);
    }
    let mut heard = Vec::with_capacity(results.len());
    for (words, regions) in results {
      match regions {
        Ok(Ok(regions)) => heard.push((words, regions)),
        Ok(Err(e)) => return Err(PassError::Audio(e.to_string())),
        Err(_) => return Err(PassError::Audio("the audio reader stopped".into())),
      }
    }
    // A key or quota problem is the one to report: nothing else will work either.
    if let Some(e) = heard.iter().filter_map(|(w, _)| w.as_ref().err()).find(|e| fatal(e)) {
      return Err(PassError::Provider(e.clone()));
    }
    let mut found = Vec::new();
    let (mut total, mut kept, mut silent) = (0usize, 0usize, 0usize);
    for ((channel, _), (words, regions)) in channels.iter().zip(heard) {
      let mut words = words.map_err(PassError::Provider)?;
      silent += usize::from(regions.is_empty());
      words.sort_by_key(|w| w.start_ms);
      total += words.len();
      for (start, end, text) in lines_from_words(&words, &regions) {
        kept += text.split_whitespace().count();
        found.push((*channel, start, end, text));
      }
    }
    tracing::info!(
      ms = started.elapsed().as_millis() as u64,
      words = total,
      left_out = total.saturating_sub(kept),
      lines = found.len(),
      silent,
      "clean pass from whole recordings"
    );
    Ok(found)
  }

  /// Makes `found` the visible transcript of the take, unless the live text is the safer one.
  fn replace(
    &self,
    mut found: Vec<Found>,
    skipped: usize,
    progress: &(dyn Fn(f64) + Send + Sync),
  ) -> Result<PassOutcome, PassError> {
    let (db, meeting, take) = (self.db, self.meeting, self.take);
    if !self.options.force {
      let live = db.segment_chars(meeting, take.idx, 1)?;
      let clean: i64 = found.iter().map(|f| f.3.chars().count() as i64).sum();
      if live >= 200 && clean * 2 < live {
        return Ok(PassOutcome::KeptLive("much shorter than the live text"));
      }
    }
    found.sort_by(|a, b| a.1.cmp(&b.1).then(a.0.cmp(b.0)));
    let rows: Vec<NewSegment<'_>> = found
      .iter()
      .map(|(channel, start, end, text)| NewSegment {
        take: take.idx,
        channel,
        start_ms: take.offset_ms + start,
        end_ms: take.offset_ms + end,
        text,
      })
      .collect();
    db.segments_replace_refined(meeting, take.idx, &rows)?;
    progress(1.0);
    Ok(PassOutcome::Replaced {
      segments: rows.len(),
      skipped,
    })
  }
}

/// A meeting and its transcript as paragraphs with speaker names.
pub struct Material {
  pub meeting: MeetingRow,
  pub paras: Vec<Para>,
}

impl Material {
  pub fn load(db: &Db, id: &str) -> rusqlite::Result<Option<Material>> {
    let Some(meeting) = db.meeting(id)? else {
      return Ok(None);
    };
    let paras = prompts::paragraphs(&db.meeting_segments(id)?, &meeting.speakers);
    Ok(Some(Material { meeting, paras }))
  }

  /// Characters of transcript text.
  pub fn spoken_chars(&self) -> usize {
    self.paras.iter().map(|p| p.text.chars().count()).sum()
  }
}

/// A transcript shorter than this gets no automatic summary.
pub const SUMMARY_MIN_CHARS: usize = 300;

fn storage(e: rusqlite::Error) -> ChatError {
  tracing::warn!(error = %e, "meeting storage failed");
  ChatError::Malformed
}

/// Names the meeting when it has no title yet. A title the user typed is never replaced.
pub async fn make_title(
  db: &Db,
  ep: &Endpoint,
  id: &str,
  cancel: &CancellationToken,
) -> Result<Option<String>, ChatError> {
  let Some(m) = Material::load(db, id).map_err(storage)? else {
    return Ok(None);
  };
  if m.meeting.title_source != "none" || (m.paras.is_empty() && m.meeting.notes.trim().is_empty()) {
    return Ok(None);
  }
  // Names only: timestamps add nothing to a title.
  let script: String = m.paras.iter().map(|p| format!("{}: {}\n", p.speaker, p.text)).collect();
  let reply = llm::complete(ep, &prompts::title_messages(&script, &m.meeting.notes), cancel).await?;
  let Some(title) = prompts::clean_title(&reply) else {
    return Ok(None);
  };
  let set = db.meeting_set_title(id, &title, false).map_err(storage)?;
  Ok(set.then_some(title))
}

async fn summary_text(
  ep: &Endpoint,
  m: &Material,
  budget: usize,
  cancel: &CancellationToken,
  progress: &(dyn Fn(f64) + Send + Sync),
) -> Result<String, ChatError> {
  let (notes, title) = (m.meeting.notes.as_str(), m.meeting.title.as_str());
  let script = prompts::script(&m.paras);
  if script.len() <= budget {
    return llm::complete(ep, &prompts::summary_messages(&script, notes, title), cancel).await;
  }
  // Too long for one request: notes on each part, then one summary from those notes.
  let parts = prompts::chunks(&m.paras, budget);
  let mut part_notes = Vec::with_capacity(parts.len());
  for (i, part) in parts.iter().enumerate() {
    let reply = llm::complete(ep, &prompts::part_messages(part, i + 1, parts.len()), cancel).await?;
    part_notes.push(reply);
    progress((i + 1) as f64 / (parts.len() + 1) as f64);
  }
  let each = (budget / part_notes.len().max(1)).max(400);
  let trimmed: Vec<String> = part_notes.iter().map(|p| prompts::head(p, each).to_string()).collect();
  llm::complete(ep, &prompts::merge_messages(&trimmed, notes, title), cancel).await
}

/// Writes the summary and stores it. The caller marks it pending before and failed after an
/// error. A model with a smaller context than expected gets smaller requests.
pub async fn make_summary(
  db: &Db,
  ep: &Endpoint,
  id: &str,
  cancel: &CancellationToken,
  progress: &(dyn Fn(f64) + Send + Sync),
) -> Result<(), ChatError> {
  let Some(m) = Material::load(db, id).map_err(storage)? else {
    return Err(ChatError::Empty);
  };
  if m.paras.is_empty() && m.meeting.notes.trim().is_empty() {
    return Err(ChatError::Empty);
  }
  let mut budget = ep.budget.max(1_000);
  let mut tries = 0;
  let reply = loop {
    match summary_text(ep, &m, budget, cancel, progress).await {
      Err(ChatError::ContextLimit) if tries < 2 && budget > 2_000 => {
        tries += 1;
        budget /= 2;
        tracing::info!(budget, "summary did not fit the model; retrying with smaller requests");
      }
      other => break other?,
    }
  };
  let summary = prompts::clean_summary(&reply);
  if summary.is_empty() {
    return Err(ChatError::Empty);
  }
  db.meeting_set_summary(id, Some(&summary), summary_status::READY)
    .map_err(storage)
}

fn clock(ms: i64) -> String {
  let minutes = (ms.max(0) + 30_000) / 60_000;
  match (minutes / 60, minutes % 60) {
    (0, 0) => "under a minute".into(),
    (0, m) => format!("{m} min"),
    (h, 0) => format!("{h} h"),
    (h, m) => format!("{h} h {m} min"),
  }
}

/// The transcript as plain text: a speaker line with the time, then the paragraph.
pub fn transcript_text(paras: &[Para]) -> String {
  paras
    .iter()
    .map(|p| format!("{} [{}]\n{}\n", p.speaker, prompts::stamp(p.at_ms), p.text))
    .collect::<Vec<_>>()
    .join("\n")
}

/// The whole note as Markdown: title, date, summary, the user's notes and the transcript.
pub fn markdown(db: &Db, m: &Material) -> String {
  let meeting = &m.meeting;
  let title = match meeting.title.trim() {
    "" => "Untitled note",
    t => t,
  };
  let mut out = format!(
    "# {title}\n\n{} · {}\n",
    db.local_time(meeting.created_at),
    clock(meeting.recorded_ms)
  );
  if let Some(summary) = meeting.summary.as_deref().filter(|s| !s.trim().is_empty()) {
    out.push_str(&format!("\n## Summary\n\n{}\n", summary.trim()));
  }
  if !meeting.notes.trim().is_empty() {
    out.push_str(&format!("\n## My notes\n\n{}\n", meeting.notes.trim()));
  }
  if !m.paras.is_empty() {
    out.push_str("\n## Transcript\n");
    for p in &m.paras {
      out.push_str(&format!(
        "\n**{}** [{}]\n{}\n",
        p.speaker,
        prompts::stamp(p.at_ms),
        p.text
      ));
    }
  }
  out
}

/// Longest stretch of audio one playback request may ask for.
pub const MAX_WINDOW_MS: i64 = 60_000;

/// Both channels mixed to one, for a window of the meeting timeline. Takes whose audio is gone
/// play as silence. The result is shorter than asked when the window runs past the end.
pub fn mixed_audio(
  db: &Db,
  store: &MeetingStore,
  meeting: &str,
  start_ms: i64,
  len_ms: i64,
) -> Result<Vec<i16>, String> {
  let takes = db.takes(meeting).map_err(|e| e.to_string())?;
  let recorded: i64 = takes.iter().map(|t| t.offset_ms + t.duration_ms).max().unwrap_or(0);
  let start = start_ms.clamp(0, recorded);
  let end = (start + len_ms.clamp(0, MAX_WINDOW_MS)).min(recorded);
  let mut out = vec![0i16; ((end - start) * SAMPLES_PER_MS) as usize];
  for take in takes.iter().filter(|t| t.audio_state == audio_state::ENCODED) {
    let from = start.max(take.offset_ms);
    let to = end.min(take.offset_ms + take.duration_ms);
    if to <= from {
      continue;
    }
    let at = ((from - start) * SAMPLES_PER_MS) as usize;
    for channel in CHANNELS {
      let Some(path) = store.archive(meeting, take.idx, channel) else {
        continue;
      };
      let pcm = decode_ogg_opus_range(
        &path,
        ((from - take.offset_ms) * SAMPLES_PER_MS) as u64,
        ((to - from) * SAMPLES_PER_MS) as usize,
      )
      .map_err(|e| e.to_string())?;
      for (slot, sample) in out[at..].iter_mut().zip(pcm) {
        *slot = slot.saturating_add(sample);
      }
    }
  }
  Ok(out)
}

#[cfg(test)]
mod tests {
  use super::super::llm::testing::{serve, sse, test_endpoint};
  use super::*;
  use crate::db::meetings::{NewMeeting, CHANNEL_MIC, CHANNEL_SYSTEM};
  use crate::providers::mock::{MockAdapter, MockBehavior};
  use crate::providers::SttOptions;

  const ID: &str = "7b1f6e0a-58a3-4a3e-9d0c-3f1b2c4d5e6f";

  struct Fixture {
    db: Db,
    store: MeetingStore,
    root: PathBuf,
  }

  impl Drop for Fixture {
    fn drop(&mut self) {
      let _ = std::fs::remove_dir_all(&self.root);
    }
  }

  fn fixture() -> Fixture {
    let root = std::env::temp_dir().join(format!("dh-pipeline-{}", uuid::Uuid::new_v4()));
    let db = Db::open_in_memory().unwrap();
    db.meeting_create(&NewMeeting {
      id: ID,
      stt_provider: "mock",
      stt_model: "mock-1",
      language: "en",
    })
    .unwrap();
    Fixture {
      db,
      store: MeetingStore::new(&root),
      root,
    }
  }

  fn tone(ms: usize, hz: f32) -> Vec<i16> {
    (0..ms * 16)
      .map(|i| ((i as f32 / 16_000.0 * hz * std::f32::consts::TAU).sin() * 9_000.0) as i16)
      .collect()
  }

  fn silence(ms: usize) -> Vec<i16> {
    vec![0; ms * 16]
  }

  fn write_pcm(path: &std::path::Path, pcm: &[i16]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, pcm.iter().flat_map(|s| s.to_le_bytes()).collect::<Vec<u8>>()).unwrap();
  }

  /// Records a finished take from raw audio and returns its row.
  fn take(f: &Fixture, mic: &[i16], system: &[i16]) -> TakeRow {
    let (idx, _) = f.db.take_start(ID).unwrap();
    write_pcm(&f.store.staging(ID, idx, CHANNEL_MIC).unwrap(), mic);
    write_pcm(&f.store.staging(ID, idx, CHANNEL_SYSTEM).unwrap(), system);
    level_staging(&f.store, ID, idx);
    f.db.take_finish(ID, idx, staging_ms(&f.store, ID, idx)).unwrap();
    f.db.takes(ID).unwrap().into_iter().find(|t| t.idx == idx).unwrap()
  }

  fn encoded(f: &Fixture, mic: &[i16], system: &[i16]) -> TakeRow {
    let t = take(f, mic, system);
    encode_take(&f.db, &f.store, ID, t.idx).unwrap();
    f.db.takes(ID).unwrap().into_iter().find(|x| x.idx == t.idx).unwrap()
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

  fn live(f: &Fixture, take: i64, channel: &'static str, start: i64, text: &str) -> i64 {
    f.db
      .segment_add_live(
        ID,
        &NewSegment {
          take,
          channel,
          start_ms: start,
          end_ms: start + 500,
          text,
        },
      )
      .unwrap()
      .id
  }

  async fn pass(f: &Fixture, take: &TakeRow, stt: &Stt, options: PassOptions) -> Result<PassOutcome, PassError> {
    CleanPass {
      db: &f.db,
      store: &f.store,
      meeting: ID,
      take,
      stt,
      options,
    }
    .run(&CancellationToken::new(), &|_| {})
    .await
  }

  #[test]
  fn encoding_replaces_raw_audio_and_reports_what_is_missing() {
    let f = fixture();
    let t = take(&f, &tone(1_200, 300.0), &silence(700));
    assert_eq!(t.duration_ms, 1_200, "the shorter channel was padded");
    assert_eq!(t.audio_state, audio_state::STAGING);
    let bytes = encode_take(&f.db, &f.store, ID, t.idx).unwrap();
    assert!(bytes > 0);
    for channel in CHANNELS {
      assert!(!f.store.staging(ID, t.idx, channel).unwrap().exists());
      assert!(f.store.archive(ID, t.idx, channel).unwrap().exists());
    }
    let row = &f.db.takes(ID).unwrap()[0];
    assert_eq!(
      (row.audio_state.as_str(), row.audio_bytes),
      (audio_state::ENCODED, bytes)
    );
    assert_eq!(
      encode_take(&f.db, &f.store, ID, t.idx).unwrap(),
      bytes,
      "running it again changes nothing"
    );
    assert_eq!(f.db.meeting_audio_bytes_total().unwrap(), bytes);

    // One channel never reached the disk: the other is still encoded and the take is marked.
    let (idx, _) = f.db.take_start(ID).unwrap();
    write_pcm(&f.store.staging(ID, idx, CHANNEL_MIC).unwrap(), &tone(500, 300.0));
    assert!(encode_take(&f.db, &f.store, ID, idx).is_err());
    assert_eq!(f.db.takes(ID).unwrap()[1].audio_state, audio_state::FAILED);
    assert!(f.store.archive(ID, idx, CHANNEL_MIC).unwrap().exists());
  }

  #[tokio::test(flavor = "multi_thread")]
  async fn the_clean_pass_replaces_live_text_per_channel_on_the_meeting_timeline() {
    let f = fixture();
    // An earlier take pushes this one's offset to 2 s.
    encoded(&f, &silence(2_000), &silence(2_000));
    let mic = [
      silence(300),
      tone(900, 220.0),
      silence(1_600),
      tone(800, 220.0),
      silence(1_200),
    ]
    .concat();
    let system = [silence(1_500), tone(1_000, 330.0), silence(2_300)].concat();
    let t = encoded(&f, &mic, &system);
    assert_eq!(t.offset_ms, 2_000);
    live(&f, t.idx, CHANNEL_MIC, 2_300, "live words");
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = seen.clone();
    let outcome = CleanPass {
      db: &f.db,
      store: &f.store,
      meeting: ID,
      take: &t,
      stt: &stt(MockBehavior::Transcribe(vec!["clean words".into()])),
      options: PassOptions::default(),
    }
    .run(&CancellationToken::new(), &move |p| sink.lock().unwrap().push(p))
    .await
    .unwrap();
    assert_eq!(
      outcome,
      PassOutcome::Replaced {
        segments: 3,
        skipped: 0
      }
    );
    let segments = f.db.meeting_segments(ID).unwrap();
    let shape: Vec<(&str, &str)> = segments
      .iter()
      .map(|s| (s.channel.as_str(), s.speaker.as_str()))
      .collect();
    assert_eq!(
      shape,
      [("mic", "me"), ("system", "them"), ("mic", "me")],
      "in spoken order"
    );
    assert!(segments.iter().all(|s| s.text == "clean words"));
    assert!(
      (2_000..2_400).contains(&segments[0].start_ms),
      "offset by the earlier take: {}",
      segments[0].start_ms
    );
    assert!(
      (3_200..3_600).contains(&segments[1].start_ms),
      "{}",
      segments[1].start_ms
    );
    assert!(f.db.takes(ID).unwrap()[1].refined);
    assert_eq!(seen.lock().unwrap().last(), Some(&1.0));
    assert!(seen.lock().unwrap().iter().all(|p| (0.0..=1.0).contains(p)));
  }

  #[tokio::test(flavor = "multi_thread")]
  async fn the_live_text_stays_when_it_was_edited_or_the_clean_pass_is_worse() {
    let f = fixture();
    let audio = [silence(200), tone(900, 220.0), silence(1_200)].concat();
    let t = encoded(&f, &audio, &silence(2_300));
    let id = live(
      &f,
      t.idx,
      CHANNEL_MIC,
      200,
      &"the live transcript has plenty to say ".repeat(8),
    );
    // The provider hears nothing: far less text than the live pass.
    let quiet = stt(MockBehavior::Transcribe(vec![]));
    assert_eq!(
      pass(&f, &t, &quiet, PassOptions::default()).await,
      Ok(PassOutcome::KeptLive("much shorter than the live text"))
    );
    assert!(!f.db.takes(ID).unwrap()[0].refined);
    assert_eq!(f.db.meeting_segments(ID).unwrap().len(), 1);

    f.db.segment_set_text(id, "my own correction").unwrap();
    let good = stt(MockBehavior::Transcribe(vec!["clean".into()]));
    assert_eq!(
      pass(&f, &t, &good, PassOptions::default()).await,
      Ok(PassOutcome::KeptLive("edited by the user"))
    );
    assert_eq!(f.db.meeting_segments(ID).unwrap()[0].text, "my own correction");
    // Asked for explicitly, it replaces even that.
    let forced = PassOptions {
      force: true,
      ..Default::default()
    };
    assert_eq!(
      pass(&f, &t, &good, forced).await,
      Ok(PassOutcome::Replaced {
        segments: 1,
        skipped: 0
      })
    );
    assert_eq!(f.db.meeting_segments(ID).unwrap()[0].text, "clean");
  }

  #[tokio::test(flavor = "multi_thread")]
  async fn provider_failures_and_cancel_leave_the_live_transcript_alone() {
    let f = fixture();
    let audio = [silence(200), tone(900, 220.0), silence(1_200)].concat();
    let t = encoded(&f, &audio, &audio);
    live(&f, t.idx, CHANNEL_MIC, 200, "live words");
    for (behavior, expected) in [
      (MockBehavior::FailOnConnect(ProviderError::Auth), ProviderError::Auth),
      (
        MockBehavior::FailOnConnect(ProviderError::Network),
        ProviderError::Network,
      ),
    ] {
      let options = PassOptions {
        attempts: 1,
        ..Default::default()
      };
      assert_eq!(
        pass(&f, &t, &stt(behavior), options).await,
        Err(PassError::Provider(expected))
      );
    }
    let cancel = CancellationToken::new();
    cancel.cancel();
    let hung = stt(MockBehavior::HangOnFinish);
    let job = CleanPass {
      db: &f.db,
      store: &f.store,
      meeting: ID,
      take: &t,
      stt: &hung,
      options: PassOptions::default(),
    };
    assert_eq!(job.run(&cancel, &|_| {}).await, Err(PassError::Cancelled));
    assert!(!f.db.takes(ID).unwrap()[0].refined);
    assert_eq!(f.db.meeting_segments(ID).unwrap()[0].text, "live words");

    // The audio is gone: reported, nothing replaced.
    std::fs::remove_file(f.store.archive(ID, t.idx, CHANNEL_MIC).unwrap()).unwrap();
    let good = stt(MockBehavior::Transcribe(vec!["clean".into()]));
    assert!(matches!(
      pass(&f, &t, &good, PassOptions::default()).await,
      Err(PassError::Audio(_))
    ));
    assert_eq!(f.db.meeting_segments(ID).unwrap()[0].text, "live words");
  }

  fn word(start_ms: i64, end_ms: i64, text: &str) -> TimedWord {
    TimedWord {
      start_ms,
      end_ms,
      text: text.into(),
    }
  }

  #[test]
  fn words_become_lines_only_where_speech_was_heard() {
    let speech = [(0, 3_000), (6_000, 9_000)];
    let words = [
      word(100, 400, "Hello"),
      word(450, 800, "there."),
      word(2_000, 2_300, "Next"),
      // Across the end of the speech: its middle decides.
      word(2_700, 3_100, "edge"),
      word(3_000, 3_400, "over"),
      word(4_000, 4_400, "echo"),
      word(6_100, 6_300, " "),
      word(6_500, 6_900, "Back"),
      word(9_200, 9_600, "after"),
    ];
    let lines = lines_from_words(&words, &speech);
    assert_eq!(
      lines,
      [
        (100, 800, "Hello there.".to_string()),
        (2_000, 3_100, "Next edge".to_string()),
        (6_500, 6_900, "Back".to_string()),
      ],
      "a pause starts a line; words outside the speech (by their middle) and empty words are left out"
    );
    assert!(lines_from_words(&words, &[]).is_empty());
    assert!(lines_from_words(&[], &speech).is_empty());

    // Nonstop speech: past 20 s a line ends at the next sentence end, and never runs past 30 s.
    let all = [(0, 100_000)];
    let run = |from: i64, n: i64, end_at: Option<i64>| -> Vec<TimedWord> {
      (0..n)
        .map(|k| {
          let t = from + k * 500;
          word(t, t + 400, if Some(k) == end_at { "done." } else { "word" })
        })
        .collect()
    };
    let lines = lines_from_words(&run(10_000, 50, Some(44)), &all);
    assert_eq!(lines.len(), 2);
    assert_eq!(
      (lines[0].0, lines[0].1),
      (10_000, 32_400),
      "ends after the first sentence end past 20 s"
    );
    assert!(lines[0].2.ends_with("done."));
    let lines = lines_from_words(&run(10_000, 80, None), &all);
    assert_eq!(lines.len(), 2);
    assert_eq!(
      (lines[0].0, lines[0].1),
      (10_000, 39_900),
      "cut before the line passes 30 s"
    );
    assert_eq!(lines[1].0, 40_000);
    assert_eq!(
      lines.iter().map(|l| l.2.split_whitespace().count()).sum::<usize>(),
      80,
      "no word is lost at a cut"
    );
  }

  /// A take with speech (tones) where the provider's words land, and silence in between.
  fn spoken_take(f: &Fixture) -> TakeRow {
    let mic = [
      silence(300),
      tone(900, 220.0),
      silence(1_600),
      tone(800, 220.0),
      silence(1_200),
    ]
    .concat();
    let system = [silence(1_500), tone(1_000, 330.0), silence(2_300)].concat();
    encoded(f, &mic, &system)
  }

  fn file_stt(
    f: &Fixture,
    idx: i64,
    mic: Result<Vec<TimedWord>, ProviderError>,
    system: Result<Vec<TimedWord>, ProviderError>,
  ) -> (Stt, Arc<MockAdapter>) {
    let mic_path = f.store.archive(ID, idx, CHANNEL_MIC).unwrap();
    let adapter = Arc::new(
      MockAdapter::new("mock", MockBehavior::Transcribe(vec!["replayed".into()])).reads_files(move |path| {
        if path == mic_path {
          mic.clone()
        } else {
          system.clone()
        }
      }),
    );
    let stt = Stt {
      adapter: adapter.clone(),
      ..stt(MockBehavior::HangOnFinish)
    };
    (stt, adapter)
  }

  #[tokio::test(flavor = "multi_thread")]
  async fn a_provider_with_a_file_service_gets_each_channel_once_and_heard_words_only() {
    let f = fixture();
    let t = spoken_take(&f);
    live(&f, t.idx, CHANNEL_MIC, 300, "live words");
    let mic = vec![
      word(400, 700, "Hi"),
      word(750, 1_100, "there."),
      word(2_000, 2_200, "echo"),
      word(2_900, 3_400, "Bye."),
    ];
    // Out of order on purpose: lines are built in time order.
    let system = vec![
      word(2_100, 2_400, "back."),
      word(1_600, 2_000, "Hello"),
      word(4_000, 4_300, "noise"),
    ];
    let (stt, adapter) = file_stt(&f, t.idx, Ok(mic), Ok(system));
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = seen.clone();
    let outcome = CleanPass {
      db: &f.db,
      store: &f.store,
      meeting: ID,
      take: &t,
      stt: &stt,
      options: PassOptions::default(),
    }
    .run(&CancellationToken::new(), &move |p| sink.lock().unwrap().push(p))
    .await;
    assert_eq!(
      outcome,
      Ok(PassOutcome::Replaced {
        segments: 3,
        skipped: 0
      })
    );
    let rows: Vec<(String, i64, i64, String)> = f
      .db
      .meeting_segments(ID)
      .unwrap()
      .into_iter()
      .map(|s| (s.channel, s.start_ms, s.end_ms, s.text))
      .collect();
    assert_eq!(
      rows,
      [
        ("mic".to_string(), 400, 1_100, "Hi there.".to_string()),
        ("system".to_string(), 1_600, 2_400, "Hello back.".to_string()),
        ("mic".to_string(), 2_900, 3_400, "Bye.".to_string()),
      ],
      "words in the silence between speech are left out"
    );
    assert_eq!(adapter.files.load(Ordering::SeqCst), 2, "one request per channel");
    assert_eq!(adapter.streams.load(Ordering::SeqCst), 0, "nothing was replayed");
    assert!(f.db.takes(ID).unwrap()[0].refined);
    assert_eq!(seen.lock().unwrap().as_slice(), [1.0]);
  }

  #[tokio::test(flavor = "multi_thread")]
  async fn a_silent_side_is_never_uploaded() {
    let f = fixture();
    let t = encoded(
      &f,
      &[silence(300), tone(900, 220.0), silence(800)].concat(),
      &silence(2_000),
    );
    let mic_path = f.store.archive(ID, t.idx, CHANNEL_MIC).unwrap();
    let adapter = Arc::new(
      MockAdapter::new("mock", MockBehavior::HangOnFinish).reads_files(move |path| {
        // Were the silent side sent, the provider would "hear" something there.
        Ok(vec![word(400, 800, if path == mic_path { "Hello." } else { "Ghost." })])
      }),
    );
    let stt = Stt {
      adapter: adapter.clone(),
      ..stt(MockBehavior::HangOnFinish)
    };
    assert_eq!(
      pass(&f, &t, &stt, PassOptions::default()).await,
      Ok(PassOutcome::Replaced {
        segments: 1,
        skipped: 0
      })
    );
    let texts: Vec<String> = f.db.meeting_segments(ID).unwrap().into_iter().map(|s| s.text).collect();
    assert_eq!(texts, ["Hello."]);
    assert_eq!(
      adapter.files.load(Ordering::SeqCst),
      1,
      "only the side with speech was sent"
    );
  }

  #[tokio::test(flavor = "multi_thread")]
  async fn stop_during_an_upload_ends_it_at_once_and_keeps_the_live_text() {
    let f = fixture();
    let t = spoken_take(&f);
    live(&f, t.idx, CHANNEL_MIC, 300, "live words");
    let adapter = Arc::new(
      MockAdapter::new("mock", MockBehavior::HangOnFinish)
        .reads_files(|_| Ok(vec![word(400, 700, "Hi")]))
        .file_delay(Duration::from_secs(30)),
    );
    let stt = Stt {
      adapter: adapter.clone(),
      ..stt(MockBehavior::HangOnFinish)
    };
    let cancel = CancellationToken::new();
    let stop = cancel.clone();
    tokio::spawn(async move {
      tokio::time::sleep(Duration::from_millis(300)).await;
      stop.cancel();
    });
    let started = std::time::Instant::now();
    let job = CleanPass {
      db: &f.db,
      store: &f.store,
      meeting: ID,
      take: &t,
      stt: &stt,
      options: PassOptions::default(),
    };
    assert_eq!(job.run(&cancel, &|_| {}).await, Err(PassError::Cancelled));
    assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
    assert_eq!(adapter.files.load(Ordering::SeqCst), 2, "both sides were being sent");
    assert_eq!(adapter.files_answered.load(Ordering::SeqCst), 0);
    assert_eq!(adapter.streams.load(Ordering::SeqCst), 0, "no replay after Stop");
    assert_eq!(f.db.meeting_segments(ID).unwrap()[0].text, "live words");
    assert!(!f.db.takes(ID).unwrap()[0].refined);
  }

  #[tokio::test(flavor = "multi_thread")]
  async fn a_failed_file_request_falls_back_to_replay_but_a_rejected_key_does_not() {
    let f = fixture();
    let t = spoken_take(&f);
    live(&f, t.idx, CHANNEL_MIC, 300, "live words");
    let once = PassOptions {
      attempts: 1,
      ..Default::default()
    };
    let (stt, adapter) = file_stt(
      &f,
      t.idx,
      Err(ProviderError::Network),
      Ok(vec![word(1_600, 2_000, "Hello")]),
    );
    assert_eq!(
      pass(&f, &t, &stt, once).await,
      Ok(PassOutcome::Replaced {
        segments: 3,
        skipped: 0
      })
    );
    assert_eq!(adapter.files.load(Ordering::SeqCst), 2);
    assert_eq!(adapter.streams.load(Ordering::SeqCst), 3, "each utterance was replayed");
    assert!(f.db.meeting_segments(ID).unwrap().iter().all(|s| s.text == "replayed"));

    // A rejected key stops the pass: the live text stays and nothing is replayed.
    let f = fixture();
    let t = spoken_take(&f);
    live(&f, t.idx, CHANNEL_MIC, 300, "live words");
    let (stt, adapter) = file_stt(&f, t.idx, Ok(vec![]), Err(ProviderError::Auth));
    assert_eq!(
      pass(&f, &t, &stt, PassOptions::default()).await,
      Err(PassError::Provider(ProviderError::Auth))
    );
    assert_eq!(adapter.streams.load(Ordering::SeqCst), 0);
    assert_eq!(f.db.meeting_segments(ID).unwrap()[0].text, "live words");
    assert!(!f.db.takes(ID).unwrap()[0].refined);

    // An upload that ran out of time is not tried again: the replay takes over at once.
    let (stt, adapter) = file_stt(&f, t.idx, Err(ProviderError::Timeout), Ok(vec![]));
    assert!(pass(&f, &t, &stt, PassOptions::default()).await.is_ok());
    assert_eq!(
      adapter.files.load(Ordering::SeqCst),
      2,
      "one request per side, no second try"
    );
    assert!(adapter.streams.load(Ordering::SeqCst) > 0, "the audio was replayed");

    // Retries: a request that keeps failing is tried again before the replay takes over.
    let (stt, adapter) = file_stt(&f, t.idx, Err(ProviderError::RateLimited), Ok(vec![]));
    let twice = PassOptions {
      attempts: 2,
      ..Default::default()
    };
    assert!(pass(&f, &t, &stt, twice).await.is_ok());
    assert_eq!(
      adapter.files.load(Ordering::SeqCst),
      3,
      "the failing channel was asked twice"
    );

    // Stopped: nothing changes, whichever finished first.
    let cancel = CancellationToken::new();
    cancel.cancel();
    let (stt, _) = file_stt(&f, t.idx, Ok(vec![word(400, 700, "Hi")]), Ok(vec![]));
    let job = CleanPass {
      db: &f.db,
      store: &f.store,
      meeting: ID,
      take: &t,
      stt: &stt,
      options: PassOptions::default(),
    };
    assert_eq!(job.run(&cancel, &|_| {}).await, Err(PassError::Cancelled));

    // The audio is gone: reported, nothing replaced.
    std::fs::remove_file(f.store.archive(ID, t.idx, CHANNEL_SYSTEM).unwrap()).unwrap();
    let (stt, _) = file_stt(&f, t.idx, Ok(vec![]), Ok(vec![]));
    assert!(matches!(
      pass(&f, &t, &stt, PassOptions::default()).await,
      Err(PassError::Audio(_))
    ));
  }

  #[test]
  fn playback_windows_mix_both_channels_across_takes() {
    let f = fixture();
    // Take 0: you speak for the first second. Take 1: they speak for the first second.
    encoded(&f, &[tone(1_000, 400.0), silence(1_000)].concat(), &silence(2_000));
    encoded(&f, &silence(1_500), &[tone(1_000, 400.0), silence(500)].concat());
    let loud = |pcm: &[i16]| pcm.iter().filter(|s| s.abs() > 3_000).count() as i64 / 16;
    let all = mixed_audio(&f.db, &f.store, ID, 0, 10_000).unwrap();
    assert_eq!(all.len(), 3_500 * 16, "cut at the end of the recording");
    // A sine is above a third of its peak about 78% of the time.
    assert!((700..=860).contains(&loud(&all[..16_000])), "your voice from take 0");
    assert_eq!(loud(&all[16 * 1_100..16 * 1_900]), 0);
    assert!(
      (700..=860).contains(&loud(&all[16 * 2_000..16 * 3_000])),
      "their voice from take 1"
    );
    // A window across the boundary between takes lines up with the full mix.
    let window = mixed_audio(&f.db, &f.store, ID, 1_800, 600).unwrap();
    assert_eq!(window.len(), 600 * 16);
    assert_eq!(loud(&window[..16 * 180]), 0);
    assert!(loud(&window[16 * 220..]) >= 250);
    assert!(mixed_audio(&f.db, &f.store, ID, 9_000, 500).unwrap().is_empty());
    assert_eq!(mixed_audio(&f.db, &f.store, ID, -50, 100).unwrap().len(), 1_600);

    // Deleted audio plays as silence and keeps the timeline.
    f.store.remove(ID).unwrap();
    f.db.meeting_audio_deleted(ID).unwrap();
    let gone = mixed_audio(&f.db, &f.store, ID, 0, 10_000).unwrap();
    assert_eq!(gone.len(), 3_500 * 16);
    assert!(gone.iter().all(|s| *s == 0));
  }

  fn spoken(f: &Fixture, lines: &[(&'static str, &str)]) {
    let (idx, _) = f.db.take_start(ID).unwrap();
    for (i, (channel, text)) in lines.iter().enumerate() {
      live(f, idx, channel, i as i64 * 4_000, text);
    }
    f.db.take_finish(ID, idx, lines.len() as i64 * 4_000).unwrap();
  }

  #[tokio::test]
  async fn the_title_is_written_once_and_never_over_the_users() {
    let f = fixture();
    let cancel = CancellationToken::new();
    let (base, served) = serve(vec![("200 OK", sse(&["\"Launch ", "Plan Review.\""]))]).await;
    let ep = test_endpoint(&base);
    assert_eq!(
      make_title(&f.db, &ep, ID, &cancel).await,
      Ok(None),
      "nothing was said yet"
    );
    spoken(
      &f,
      &[
        (CHANNEL_MIC, "Let's review the launch plan."),
        (CHANNEL_SYSTEM, "Sure."),
      ],
    );
    assert_eq!(
      make_title(&f.db, &ep, ID, &cancel).await,
      Ok(Some("Launch Plan Review".into()))
    );
    let request = served.await.unwrap().remove(0);
    let sent = request["messages"][1]["content"].as_str().unwrap();
    assert!(
      sent.contains("You: Let's review the launch plan.\nThem: Sure.\n"),
      "{sent}"
    );
    let m = f.db.meeting(ID).unwrap().unwrap();
    assert_eq!(
      (m.title.as_str(), m.title_source.as_str()),
      ("Launch Plan Review", "auto")
    );
    // It has a title now, so no request is made (nothing is listening any more).
    assert_eq!(make_title(&f.db, &ep, ID, &cancel).await, Ok(None));
    f.db.meeting_set_title(ID, "My title", true).unwrap();
    assert_eq!(make_title(&f.db, &ep, ID, &cancel).await, Ok(None));
    assert_eq!(f.db.meeting(ID).unwrap().unwrap().title, "My title");
  }

  #[tokio::test]
  async fn a_summary_is_stored_cleaned_and_long_meetings_are_summarized_in_parts() {
    let f = fixture();
    let cancel = CancellationToken::new();
    f.db.meeting_set_notes(ID, "ask about the budget").unwrap();
    spoken(&f, &[(CHANNEL_MIC, "We ship on Friday."), (CHANNEL_SYSTEM, "Agreed.")]);
    let reply = "We agreed to ship on Friday.\n\n## Decisions\n* Ship on Friday\n";
    let (base, served) = serve(vec![("200 OK", sse(&[reply]))]).await;
    let ep = test_endpoint(&base);
    make_summary(&f.db, &ep, ID, &cancel, &|_| {}).await.unwrap();
    let m = f.db.meeting(ID).unwrap().unwrap();
    assert_eq!(
      m.summary.as_deref(),
      Some("We agreed to ship on Friday.\n\n### Decisions\n- Ship on Friday")
    );
    assert_eq!(m.summary_status, summary_status::READY);
    let request = served.await.unwrap().remove(0);
    let sent = request["messages"][1]["content"].as_str().unwrap();
    assert!(sent.contains("<notes>\nask about the budget\n</notes>"));
    assert!(
      sent.contains("[0:00] User: We ship on Friday.\n[0:04] Other participant: Agreed.\n"),
      "{sent}"
    );

    // Far more than the endpoint's 4,000 byte budget: parts first, then one merge.
    let long: Vec<(&'static str, String)> = (0..40)
      .map(|i| {
        (
          if i % 2 == 0 { CHANNEL_MIC } else { CHANNEL_SYSTEM },
          format!("point number {i} {}", "and more detail ".repeat(18)),
        )
      })
      .collect();
    let lines: Vec<(&'static str, &str)> = long.iter().map(|(c, t)| (*c, t.as_str())).collect();
    spoken(&f, &lines);
    let parts = prompts::chunks(&Material::load(&f.db, ID).unwrap().unwrap().paras, 4_000).len();
    assert!(parts >= 3, "{parts}");
    let mut replies: Vec<(&'static str, Vec<String>)> = (0..parts).map(|_| ("200 OK", sse(&["- a point"]))).collect();
    replies.push(("200 OK", sse(&["Merged summary."])));
    let (base, served) = serve(replies).await;
    let ep = test_endpoint(&base);
    let steps = std::sync::Mutex::new(Vec::new());
    make_summary(&f.db, &ep, ID, &cancel, &|p| steps.lock().unwrap().push(p))
      .await
      .unwrap();
    let requests = served.await.unwrap();
    assert_eq!(requests.len(), parts + 1, "one request per part, then the merge");
    let first = requests[0]["messages"][0]["content"].as_str().unwrap();
    assert!(first.contains(&format!("part 1 of {parts}")), "{first}");
    let merge = requests[parts]["messages"][1]["content"].as_str().unwrap();
    assert!(merge.contains("<part-notes>\nPart 1:\n- a point\n"), "{merge}");
    assert!(merge.contains("<notes>\nask about the budget\n</notes>"));
    let steps = steps.into_inner().unwrap();
    assert_eq!(steps.len(), parts);
    assert!(steps.windows(2).all(|w| w[0] < w[1]) && steps.iter().all(|p| *p < 1.0));
    assert_eq!(
      f.db.meeting(ID).unwrap().unwrap().summary.as_deref(),
      Some("Merged summary.")
    );
  }

  #[tokio::test]
  async fn a_model_with_a_smaller_context_gets_smaller_requests_and_failures_surface() {
    let f = fixture();
    let cancel = CancellationToken::new();
    let long: Vec<(&'static str, String)> = (0..12)
      .map(|i| (CHANNEL_MIC, format!("item {i} {}", "with some detail ".repeat(12))))
      .collect();
    let lines: Vec<(&'static str, &str)> = long.iter().map(|(c, t)| (*c, t.as_str())).collect();
    spoken(&f, &lines);
    let too_long = "{\"error\":{\"message\":\"maximum context length is 2048 tokens\"}}".to_string();
    let mut replies = vec![("400 Bad Request", vec![too_long])];
    replies.extend((0..8).map(|_| ("200 OK", sse(&["- noted"]))));
    let (base, served) = serve(replies).await;
    let ep = test_endpoint(&base);
    let done = tokio::time::timeout(Duration::from_secs(20), make_summary(&f.db, &ep, ID, &cancel, &|_| {})).await;
    served.abort();
    assert_eq!(done, Ok(Ok(())), "retried with half the text per request");
    assert_eq!(f.db.meeting(ID).unwrap().unwrap().summary.as_deref(), Some("- noted"));

    let (base, _served) = serve(vec![("401 Unauthorized", vec!["{}".into()])]).await;
    assert_eq!(
      make_summary(&f.db, &test_endpoint(&base), ID, &cancel, &|_| {}).await,
      Err(ChatError::Auth)
    );
    let empty = fixture();
    assert_eq!(
      make_summary(&empty.db, &test_endpoint("http://127.0.0.1:9"), ID, &cancel, &|_| {}).await,
      Err(ChatError::Empty),
      "nothing to summarize makes no request"
    );
  }

  #[test]
  fn notes_export_as_markdown_and_plain_transcript() {
    let f = fixture();
    spoken(&f, &[(CHANNEL_MIC, "Hello."), (CHANNEL_SYSTEM, "Hi there.")]);
    let mut speakers = f.db.meeting(ID).unwrap().unwrap().speakers;
    speakers.insert("them".into(), "Rahim".into());
    f.db.meeting_set_speakers(ID, &speakers).unwrap();
    let bare = Material::load(&f.db, ID).unwrap().unwrap();
    assert_eq!(bare.spoken_chars(), 15);
    let text = markdown(&f.db, &bare);
    assert!(text.starts_with("# Untitled note\n\n20"), "{text}");
    assert!(text.contains(" · under a minute\n"));
    assert!(!text.contains("## Summary") && !text.contains("## My notes"));
    assert!(text.ends_with("## Transcript\n\n**You** [0:00]\nHello.\n\n**Rahim** [0:04]\nHi there.\n"));
    assert_eq!(
      transcript_text(&bare.paras),
      "You [0:00]\nHello.\n\nRahim [0:04]\nHi there.\n"
    );

    f.db.meeting_set_title(ID, "Kickoff", true).unwrap();
    f.db.meeting_set_notes(ID, "my note").unwrap();
    f.db
      .meeting_set_summary(ID, Some("A short summary."), summary_status::READY)
      .unwrap();
    let text = markdown(&f.db, &Material::load(&f.db, ID).unwrap().unwrap());
    assert!(text.starts_with("# Kickoff\n"));
    assert!(text.contains("\n## Summary\n\nA short summary.\n\n## My notes\n\nmy note\n\n## Transcript\n"));
    assert_eq!(clock(59 * 60_000 + 40_000), "1 h");
    assert_eq!(clock(95 * 60_000), "1 h 35 min");
    assert_eq!(clock(4 * 60_000), "4 min");
  }
}
