//! Cuts one audio channel into utterances by signal energy.
//!
//! The recorder feeds 10 ms frames on the capture thread, so this is allocation-light and never
//! blocks. An utterance starts after a few loud frames (with some audio from just before, so the
//! first syllable is kept) and ends after a pause. Long speech is cut at the next short pause,
//! and at a hard limit, so no single request to a speech model grows without bound.

use std::collections::VecDeque;

use crate::audio::dsp::FRAME;

const FRAME_MS: i64 = 10;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SegmenterConfig {
  /// Pause that ends an utterance.
  pub silence_ms: i64,
  /// Past this length a shorter pause ends the utterance.
  pub soft_max_ms: i64,
  pub soft_silence_ms: i64,
  /// Hard limit: the utterance is cut here even mid-word.
  pub max_ms: i64,
  /// Audio kept from before the first loud frame.
  pub pre_roll_ms: i64,
  /// Quiet audio kept after the last loud frame.
  pub tail_ms: i64,
  /// Utterances with less loud audio than this are dropped (clicks, key presses).
  pub min_speech_ms: i64,
}

impl SegmenterConfig {
  /// Live captions: short pauses and short pieces. A provider that only answers once a piece
  /// is complete still shows text every few seconds while someone keeps talking.
  pub const LIVE: Self = Self {
    silence_ms: 700,
    soft_max_ms: 6_000,
    soft_silence_ms: 300,
    max_ms: 15_000,
    pre_roll_ms: 300,
    tail_ms: 200,
    min_speech_ms: 200,
  };

  /// Clean pass from stored audio: longer chunks give the speech model more context.
  pub const CLEAN: Self = Self {
    silence_ms: 1_000,
    soft_max_ms: 20_000,
    soft_silence_ms: 350,
    max_ms: 30_000,
    pre_roll_ms: 300,
    tail_ms: 250,
    min_speech_ms: 200,
  };
}

#[derive(Debug, Clone, PartialEq)]
pub struct Utterance {
  /// Position in the channel, from sample counts (not wall time).
  pub start_ms: i64,
  pub end_ms: i64,
  pub pcm: Vec<i16>,
  /// Ended at the length limit, in the middle of speech, and not at a pause.
  pub cut: bool,
}

/// The utterance being spoken right now, so its audio can be sent on before it ends.
pub struct Progress<'a> {
  pub start_ms: i64,
  /// Where the last loud audio ended: later words cannot have been said after this.
  pub voiced_ms: i64,
  /// Enough loud audio that this will not be dropped as a click.
  pub confirmed: bool,
  /// Everything heard so far, pre-roll included.
  pub pcm: &'a [i16],
}

/// Loudest noise floor the detector adapts to, and the quietest level it still calls speech.
const MAX_FLOOR_DB: f32 = -42.0;
const MIN_THRESHOLD_DB: f32 = -52.0;
/// Speech must be this far above the noise floor.
const MARGIN_DB: f32 = 9.0;
/// Loud frames in a row that start an utterance.
const ONSET_FRAMES: usize = 3;

fn rms_db(frame: &[i16]) -> f32 {
  if frame.is_empty() {
    return -100.0;
  }
  let sum: f64 = frame.iter().map(|s| (*s as f64 / 32_768.0).powi(2)).sum();
  let rms = (sum / frame.len() as f64).sqrt();
  if rms <= 1e-5 {
    -100.0
  } else {
    (20.0 * rms.log10()) as f32
  }
}

pub struct Segmenter {
  cfg: SegmenterConfig,
  /// Frames seen so far.
  frames: i64,
  noise_db: f32,
  /// Recent frames while idle, newest last.
  pre_roll: VecDeque<Vec<i16>>,
  onset: usize,
  speech: Option<Speech>,
}

struct Speech {
  start_frame: i64,
  pcm: Vec<i16>,
  loud_frames: i64,
  quiet_run: i64,
}

impl Segmenter {
  pub fn new(cfg: SegmenterConfig) -> Self {
    Self {
      cfg,
      frames: 0,
      noise_db: -70.0,
      pre_roll: VecDeque::new(),
      onset: 0,
      speech: None,
    }
  }

  /// Someone is talking on this channel right now.
  pub fn speaking(&self) -> bool {
    self.speech.as_ref().is_some_and(|s| s.quiet_run < 30)
  }

  pub fn position_ms(&self) -> i64 {
    self.frames * FRAME_MS
  }

  pub fn progress(&self) -> Option<Progress<'_>> {
    self.speech.as_ref().map(|s| Progress {
      start_ms: s.start_frame * FRAME_MS,
      voiced_ms: (s.start_frame + (s.pcm.len() / FRAME) as i64 - s.quiet_run) * FRAME_MS,
      confirmed: s.loud_frames * FRAME_MS >= self.cfg.min_speech_ms,
      pcm: &s.pcm,
    })
  }

  fn threshold(&self) -> f32 {
    (self.noise_db + MARGIN_DB).max(MIN_THRESHOLD_DB)
  }

  /// Feeds one 10 ms frame. Returns an utterance when this frame ended one.
  pub fn push(&mut self, frame: &[i16]) -> Option<Utterance> {
    debug_assert_eq!(frame.len(), FRAME);
    let db = rms_db(frame);
    let loud = db > self.threshold();
    self.frames += 1;
    let Some(speech) = self.speech.as_mut() else {
      // The floor follows quiet audio down at once and up slowly, and only while idle, so
      // steady background noise is learned but speech never raises it.
      if db < self.noise_db {
        self.noise_db = db.max(-90.0);
      } else if !loud {
        self.noise_db = (self.noise_db + 0.05).min(MAX_FLOOR_DB);
      }
      self.onset = if loud { self.onset + 1 } else { 0 };
      self.pre_roll.push_back(frame.to_vec());
      let keep = (self.cfg.pre_roll_ms / FRAME_MS) as usize + ONSET_FRAMES;
      while self.pre_roll.len() > keep {
        self.pre_roll.pop_front();
      }
      if self.onset >= ONSET_FRAMES {
        let held = self.pre_roll.len() as i64;
        let mut pcm = Vec::with_capacity(FRAME * 400);
        for f in self.pre_roll.drain(..) {
          pcm.extend_from_slice(&f);
        }
        self.speech = Some(Speech {
          start_frame: self.frames - held,
          pcm,
          loud_frames: ONSET_FRAMES as i64,
          quiet_run: 0,
        });
        self.onset = 0;
      }
      return None;
    };
    speech.pcm.extend_from_slice(frame);
    if loud {
      speech.loud_frames += 1;
      speech.quiet_run = 0;
    } else {
      speech.quiet_run += 1;
    }
    let length_ms = (self.frames - speech.start_frame) * FRAME_MS;
    let quiet_ms = speech.quiet_run * FRAME_MS;
    let pause = if length_ms >= self.cfg.soft_max_ms {
      self.cfg.soft_silence_ms
    } else {
      self.cfg.silence_ms
    };
    if quiet_ms >= pause || length_ms >= self.cfg.max_ms {
      return self.close(quiet_ms < pause);
    }
    None
  }

  /// Ends the utterance in progress (capture stopped).
  pub fn flush(&mut self) -> Option<Utterance> {
    self.close(false)
  }

  fn close(&mut self, cut: bool) -> Option<Utterance> {
    let speech = self.speech.take()?;
    self.pre_roll.clear();
    self.onset = 0;
    if speech.loud_frames * FRAME_MS < self.cfg.min_speech_ms {
      return None;
    }
    // Keep a short quiet tail and drop the rest of the pause.
    let extra = (speech.quiet_run * FRAME_MS - self.cfg.tail_ms).max(0) / FRAME_MS;
    let mut pcm = speech.pcm;
    pcm.truncate(pcm.len().saturating_sub(extra as usize * FRAME));
    let start_ms = speech.start_frame * FRAME_MS;
    Some(Utterance {
      start_ms,
      end_ms: start_ms + (pcm.len() / FRAME) as i64 * FRAME_MS,
      pcm,
      cut,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn tone(ms: i64, amplitude: f32) -> Vec<i16> {
    (0..ms * 16)
      .map(|i| ((i as f32 / 16_000.0 * 220.0 * std::f32::consts::TAU).sin() * amplitude) as i16)
      .collect()
  }

  fn silence(ms: i64) -> Vec<i16> {
    vec![0; (ms * 16) as usize]
  }

  fn run(cfg: SegmenterConfig, audio: &[i16]) -> (Vec<Utterance>, Segmenter) {
    let mut s = Segmenter::new(cfg);
    let mut out = Vec::new();
    for frame in audio.chunks(FRAME) {
      if frame.len() == FRAME {
        out.extend(s.push(frame));
      }
    }
    (out, s)
  }

  #[test]
  fn silence_and_short_clicks_produce_nothing() {
    let (out, _) = run(SegmenterConfig::LIVE, &silence(3_000));
    assert!(out.is_empty());
    let audio = [silence(500), tone(60, 9_000.0), silence(1_500)].concat();
    let (out, mut s) = run(SegmenterConfig::LIVE, &audio);
    assert!(out.is_empty(), "a 60 ms click is not speech");
    assert!(s.flush().is_none());
  }

  #[test]
  fn an_utterance_keeps_pre_roll_and_a_short_tail() {
    let audio = [silence(1_000), tone(1_500, 8_000.0), silence(2_000)].concat();
    let (out, _) = run(SegmenterConfig::LIVE, &audio);
    assert_eq!(out.len(), 1);
    let u = &out[0];
    assert!(
      (680..=1_000).contains(&u.start_ms),
      "starts up to 300 ms before the speech: {}",
      u.start_ms
    );
    assert!(
      (2_650..=2_750).contains(&u.end_ms),
      "ends 200 ms after the speech: {}",
      u.end_ms
    );
    assert_eq!(u.pcm.len() as i64, (u.end_ms - u.start_ms) * 16);
  }

  #[test]
  fn speech_in_progress_can_be_read_before_it_ends() {
    let mut s = Segmenter::new(SegmenterConfig::LIVE);
    let audio = [silence(500), tone(60, 9_000.0), silence(100), tone(1_000, 8_000.0)].concat();
    let mut confirmed_at = None;
    for (i, frame) in audio.chunks(FRAME).enumerate() {
      assert!(s.push(frame).is_none());
      let now = (i as i64 + 1) * FRAME_MS;
      match s.progress() {
        // The click opens an utterance but is never confirmed as speech on its own.
        Some(p) if now < 660 => assert!(!p.confirmed, "{now}"),
        Some(p) if p.confirmed && confirmed_at.is_none() => {
          confirmed_at = Some(now);
          assert_eq!(
            p.pcm.len() as i64,
            (now - p.start_ms) * 16,
            "all audio so far, pre-roll included"
          );
        }
        _ => {}
      }
    }
    let at = confirmed_at.expect("speech is confirmed while it is going on");
    assert!((700..=900).contains(&at), "after about 200 ms of loud audio: {at}");
    let p = s.progress().unwrap();
    assert!(p.start_ms <= 500 && p.pcm.len() >= 16 * 1_100);
    assert_eq!(p.voiced_ms, 1_660);
    for frame in silence(300).chunks(FRAME) {
      assert!(s.push(frame).is_none());
    }
    assert_eq!(s.progress().unwrap().voiced_ms, 1_660, "a pause does not move it");
    assert!(s.flush().is_some());
    assert!(s.progress().is_none());
  }

  #[test]
  fn a_pause_splits_speech_and_a_brief_gap_does_not() {
    let audio = [
      silence(300),
      tone(800, 8_000.0),
      silence(250), // a breath
      tone(800, 8_000.0),
      silence(900), // a real pause
      tone(700, 8_000.0),
      silence(1_200),
    ]
    .concat();
    let (out, _) = run(SegmenterConfig::LIVE, &audio);
    assert_eq!(out.len(), 2);
    assert!(out[0].end_ms - out[0].start_ms >= 1_850, "the breath stays inside");
    assert!(out[1].start_ms >= out[0].end_ms, "utterances never overlap");
  }

  #[test]
  fn long_speech_is_cut_at_the_next_short_pause_then_at_the_hard_limit() {
    let cfg = SegmenterConfig {
      soft_max_ms: 2_000,
      max_ms: 4_000,
      ..SegmenterConfig::LIVE
    };
    // 2.5 s of speech, a 350 ms gap (shorter than a normal pause), then more speech.
    let audio = [
      silence(200),
      tone(2_500, 8_000.0),
      silence(350),
      tone(1_000, 8_000.0),
      silence(1_000),
    ]
    .concat();
    let (out, _) = run(cfg, &audio);
    assert_eq!(out.len(), 2, "cut at the short pause once past the soft limit");
    assert!(out.iter().all(|u| !u.cut), "a pause is not a cut");
    // Nonstop speech: cut at the hard limit, and the rest continues as the next utterance.
    let audio = [silence(200), tone(9_000, 8_000.0), silence(1_000)].concat();
    let (out, _) = run(cfg, &audio);
    assert!(out.len() >= 2);
    assert!(
      out[0].cut && !out.last().unwrap().cut,
      "only the pieces that end mid-speech are cuts"
    );
    assert_eq!(
      out[1].start_ms, out[0].end_ms,
      "the next piece starts where the cut was made"
    );
    assert!(out.iter().all(|u| u.end_ms - u.start_ms <= 4_010));
    let covered: i64 = out.iter().map(|u| u.end_ms - u.start_ms).sum();
    assert!(covered >= 8_500, "little speech is lost at the cuts: {covered}");
  }

  #[test]
  fn steady_background_noise_is_learned_and_speech_above_it_is_found() {
    let mut seed = 7u32;
    let mut noise = |ms: i64, amp: f32| -> Vec<i16> {
      (0..ms * 16)
        .map(|_| {
          seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
          (((seed >> 16) as f32 / 32_768.0) - 1.0) * amp
        })
        .map(|v| v as i16)
        .collect()
    };
    let bed = noise(6_000, 120.0);
    let (out, _) = run(SegmenterConfig::LIVE, &bed);
    assert!(out.is_empty(), "a quiet noise bed alone is not speech");
    let mut audio = noise(3_000, 120.0);
    let speech: Vec<i16> = tone(1_200, 7_000.0)
      .iter()
      .zip(noise(1_200, 120.0))
      .map(|(a, b)| a.saturating_add(b))
      .collect();
    audio.extend(speech);
    audio.extend(noise(1_500, 120.0));
    let (out, _) = run(SegmenterConfig::LIVE, &audio);
    assert_eq!(out.len(), 1);
  }

  #[test]
  fn flush_returns_speech_in_progress_and_reports_activity() {
    let audio = [silence(300), tone(900, 8_000.0)].concat();
    let (out, mut s) = run(SegmenterConfig::LIVE, &audio);
    assert!(out.is_empty());
    assert!(s.speaking());
    assert_eq!(s.position_ms(), 1_200);
    let u = s.flush().unwrap();
    assert_eq!(u.end_ms, 1_200);
    assert!(!s.speaking());
    assert!(s.flush().is_none());
  }
}
