//! System audio capture: what the computer plays (the other people in a call).
//!
//! This is a loopback of the default output device. Two things differ from a microphone:
//! - Nothing arrives while nothing is playing, so the DSP thread fills quiet stretches with
//!   silence from the wall clock. The channel then stays in step with the microphone channel.
//! - The default output can change mid-meeting (headphones plugged in). The device thread checks
//!   every couple of seconds and reopens on the new device.
//!
//! Opening never fails the meeting: with no output device the channel is silence until one
//! appears.
//!
//! On Windows this is a WASAPI loopback of the default output. On macOS it is a Core Audio
//! process tap of every app but this one (see `audio::mac_tap`); the tap needs the System Audio
//! Recording permission, and without it macOS hands over silence instead of an error.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait};

use crate::audio::capture::{open_stream, AudioError, FrameSink, RING};
use crate::audio::dsp::{to_i16, Resample, FRAME};
use crate::audio::levels::LevelMeter;

/// After this long without device audio, silence is written to keep the timeline moving.
const GAP: Duration = Duration::from_millis(200);
/// How far behind the wall clock the silence stops, so audio that resumes is not pushed late.
const LAG_FRAMES: u64 = 5;
const DEVICE_CHECK: Duration = Duration::from_secs(2);

pub struct SystemOutputs {
  pub levels: Arc<LevelMeter>,
  pub frame_sinks: Vec<FrameSink>,
  /// Set once the device hands over a sample that is not silence.
  pub heard: Arc<AtomicBool>,
}

struct Feed {
  consumer: rtrb::Consumer<f32>,
  rate: u32,
}

struct Open {
  // Dropped (and the stream closed) when a new device replaces it.
  _stream: cpal::Stream,
  // The stream reads the tap's device, so it goes first (fields drop in order).
  #[cfg(target_os = "macos")]
  _tap: crate::audio::mac_tap::Tap,
  id: Option<String>,
  lost: Arc<AtomicBool>,
}

pub struct SystemCapture {
  stop: Arc<AtomicBool>,
  stop_device: Option<mpsc::Sender<()>>,
  device_thread: Option<JoinHandle<()>>,
  dsp_thread: Option<JoinHandle<u64>>,
}

/// Identifies what the channel follows. A change reopens the capture.
#[cfg(not(target_os = "macos"))]
fn default_output_id(host: &cpal::Host) -> Option<String> {
  host
    .default_output_device()
    .and_then(|d| d.id().ok())
    .map(|i| i.to_string())
}

/// The tap hears every output device, but its format follows the default one: a new default
/// output or a new sample rate reopens it so the audio is never resampled at the wrong rate.
#[cfg(target_os = "macos")]
fn default_output_id(host: &cpal::Host) -> Option<String> {
  let device = host.default_output_device()?;
  let id = device.id().ok()?;
  let rate = device.default_output_config().map(|c| c.sample_rate()).unwrap_or(0);
  Some(format!("{id}@{rate}"))
}

#[cfg(not(target_os = "macos"))]
fn open_default(host: &cpal::Host) -> Result<(Open, Feed), AudioError> {
  let device = host.default_output_device().ok_or(AudioError::NoDevice)?;
  let config = device
    .default_output_config()
    .map_err(|e| AudioError::Open(e.to_string()))?;
  let (producer, consumer) = rtrb::RingBuffer::<f32>::new(RING);
  let lost = Arc::new(AtomicBool::new(false));
  let (stream, rate) = open_stream(&device, config, producer, Arc::new(AtomicU64::new(0)), lost.clone())?;
  Ok((
    Open {
      _stream: stream,
      id: device.id().ok().map(|i| i.to_string()),
      lost,
    },
    Feed { consumer, rate },
  ))
}

#[cfg(target_os = "macos")]
fn open_default(host: &cpal::Host) -> Result<(Open, Feed), AudioError> {
  // Read before the tap opens, so a change during setup is noticed on the next check.
  let id = default_output_id(host);
  let (tap, device) = crate::audio::mac_tap::Tap::system(host)?;
  let config = device
    .default_input_config()
    .map_err(|e| AudioError::Open(e.to_string()))?;
  let (producer, consumer) = rtrb::RingBuffer::<f32>::new(RING);
  let lost = Arc::new(AtomicBool::new(false));
  let (stream, rate) = open_stream(&device, config, producer, Arc::new(AtomicU64::new(0)), lost.clone())?;
  Ok((
    Open {
      _stream: stream,
      _tap: tap,
      id,
      lost,
    },
    Feed { consumer, rate },
  ))
}

/// Keeps a loopback stream open on whatever the default output is until told to stop.
fn device_loop(feeds: mpsc::Sender<Feed>, stop: mpsc::Receiver<()>) {
  let host = cpal::default_host();
  let mut open: Option<Open> = None;
  let mut warned = false;
  loop {
    let stale = match &open {
      Some(o) => o.lost.load(Ordering::SeqCst) || default_output_id(&host).is_some_and(|id| o.id.as_ref() != Some(&id)),
      None => true,
    };
    if stale {
      let had = open.take().is_some();
      match open_default(&host) {
        Ok((o, feed)) => {
          tracing::info!(rate = feed.rate, reopened = had, "system audio capture open");
          if feeds.send(feed).is_err() {
            return;
          }
          open = Some(o);
          warned = false;
        }
        Err(e) if !warned => {
          warned = true;
          tracing::warn!(error = %e, "system audio unavailable; the channel records silence until a device appears");
        }
        Err(_) => {}
      }
    }
    match stop.recv_timeout(DEVICE_CHECK) {
      Err(RecvTimeoutError::Timeout) => {}
      _ => return,
    }
  }
}

struct Emitter {
  outputs: SystemOutputs,
  frames: u64,
}

impl Emitter {
  fn frame(&mut self, frame: &[f32; FRAME]) {
    self.outputs.levels.push(frame);
    let pcm = to_i16(frame);
    for sink in self.outputs.frame_sinks.iter_mut() {
      sink(&pcm);
    }
    self.frames += 1;
  }

  /// Emits every whole frame in `buf` and keeps the remainder.
  fn drain(&mut self, buf: &mut Vec<f32>) {
    let mut used = 0;
    while buf.len() - used >= FRAME {
      let mut frame = [0.0f32; FRAME];
      frame.copy_from_slice(&buf[used..used + FRAME]);
      used += FRAME;
      self.frame(&frame);
    }
    buf.drain(..used);
  }

  fn silence_until(&mut self, frames: u64) {
    while self.frames < frames {
      self.frame(&[0.0; FRAME]);
    }
  }
}

/// Frames the wall clock says should exist `elapsed` after the start.
pub fn due_frames(elapsed: Duration) -> u64 {
  elapsed.as_millis() as u64 / 10
}

fn dsp_loop(stop: Arc<AtomicBool>, feeds: mpsc::Receiver<Feed>, outputs: SystemOutputs) -> u64 {
  let mut out = Emitter { outputs, frames: 0 };
  let mut feed: Option<Feed> = None;
  let mut resample: Option<Resample> = None;
  let mut raw = Vec::<f32>::with_capacity(RING);
  let mut buf = Vec::<f32>::with_capacity(16_000);
  let started = Instant::now();
  let mut last_audio = Instant::now();
  loop {
    let stopping = stop.load(Ordering::SeqCst);
    while let Ok(next) = feeds.try_recv() {
      resample = Some(Resample::new(next.rate));
      feed = Some(next);
      buf.clear();
    }
    raw.clear();
    if let Some(f) = feed.as_mut() {
      while let Ok(s) = f.consumer.pop() {
        raw.push(s);
      }
    }
    if let (false, Some(rs)) = (raw.is_empty(), resample.as_mut()) {
      last_audio = Instant::now();
      if raw.iter().any(|s| *s != 0.0) {
        out.outputs.heard.store(true, Ordering::Relaxed);
      }
      rs.push(&raw, &mut buf);
      out.drain(&mut buf);
    }
    if last_audio.elapsed() >= GAP {
      out.silence_until(due_frames(started.elapsed()).saturating_sub(LAG_FRAMES));
    }
    if stopping {
      if let Some(rs) = resample.as_mut() {
        rs.flush(&mut buf);
        out.drain(&mut buf);
      }
      // Both channels end at the same wall-clock moment.
      out.silence_until(due_frames(started.elapsed()));
      return out.frames;
    }
    if raw.is_empty() {
      std::thread::sleep(Duration::from_millis(5));
    }
  }
}

/// Test and diagnostic source: plays `samples` in real time, then silence until stop.
fn synthetic_loop(stop: Arc<AtomicBool>, samples: Arc<Vec<i16>>, outputs: SystemOutputs) -> u64 {
  let mut out = Emitter { outputs, frames: 0 };
  let started = Instant::now();
  let mut pos = 0usize;
  while !stop.load(Ordering::SeqCst) {
    let mut frame = [0.0f32; FRAME];
    for (i, s) in frame.iter_mut().enumerate() {
      *s = samples.get(pos + i).map(|v| *v as f32 / 32_768.0).unwrap_or(0.0);
    }
    pos += FRAME;
    if frame.iter().any(|s| *s != 0.0) {
      out.outputs.heard.store(true, Ordering::Relaxed);
    }
    out.frame(&frame);
    if let Some(wait) = Duration::from_millis(out.frames * 10).checked_sub(started.elapsed()) {
      std::thread::sleep(wait);
    }
  }
  out.frames
}

impl SystemCapture {
  pub fn start(synthetic: Option<Arc<Vec<i16>>>, outputs: SystemOutputs) -> Result<SystemCapture, AudioError> {
    let stop = Arc::new(AtomicBool::new(false));
    let spawn_error = |e: std::io::Error| AudioError::Open(e.to_string());
    if let Some(samples) = synthetic {
      let flag = stop.clone();
      let dsp_thread = std::thread::Builder::new()
        .name("system-synthetic".into())
        .spawn(move || synthetic_loop(flag, samples, outputs))
        .map_err(spawn_error)?;
      return Ok(SystemCapture {
        stop,
        stop_device: None,
        device_thread: None,
        dsp_thread: Some(dsp_thread),
      });
    }
    let (feed_tx, feed_rx) = mpsc::channel::<Feed>();
    let (stop_tx, stop_rx) = mpsc::channel::<()>();
    let device_thread = std::thread::Builder::new()
      .name("system-device".into())
      .spawn(move || device_loop(feed_tx, stop_rx))
      .map_err(spawn_error)?;
    let flag = stop.clone();
    let dsp_thread = std::thread::Builder::new()
      .name("system-dsp".into())
      .spawn(move || dsp_loop(flag, feed_rx, outputs))
      .map_err(spawn_error)?;
    Ok(SystemCapture {
      stop,
      stop_device: Some(stop_tx),
      device_thread: Some(device_thread),
      dsp_thread: Some(dsp_thread),
    })
  }

  /// Stops capture, flushes everything to the sinks, and returns the frames written.
  pub fn stop(mut self) -> u64 {
    self.shutdown()
  }

  fn shutdown(&mut self) -> u64 {
    // The device goes first so no audio arrives after the final flush.
    if let Some(tx) = self.stop_device.take() {
      let _ = tx.send(());
    }
    if let Some(t) = self.device_thread.take() {
      let _ = t.join();
    }
    self.stop.store(true, Ordering::SeqCst);
    self.dsp_thread.take().and_then(|t| t.join().ok()).unwrap_or(0)
  }
}

impl Drop for SystemCapture {
  fn drop(&mut self) {
    if self.dsp_thread.is_some() {
      self.shutdown();
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::sync::Mutex;

  fn collector() -> (Arc<Mutex<Vec<i16>>>, SystemOutputs) {
    let (got, outputs, _) = collector_heard();
    (got, outputs)
  }

  fn collector_heard() -> (Arc<Mutex<Vec<i16>>>, SystemOutputs, Arc<AtomicBool>) {
    let got = Arc::new(Mutex::new(Vec::new()));
    let sink = got.clone();
    let heard = Arc::new(AtomicBool::new(false));
    (
      got,
      SystemOutputs {
        levels: Arc::new(LevelMeter::default()),
        frame_sinks: vec![Box::new(move |f: &[i16]| sink.lock().unwrap().extend_from_slice(f))],
        heard: heard.clone(),
      },
      heard,
    )
  }

  #[test]
  fn synthetic_source_plays_in_real_time_then_silence() {
    let (got, outputs) = collector();
    let samples = Arc::new(vec![8_000i16; 3_200]); // 200 ms
    let capture = SystemCapture::start(Some(samples), outputs).unwrap();
    std::thread::sleep(Duration::from_millis(450));
    let frames = capture.stop();
    let got = got.lock().unwrap();
    assert_eq!(got.len() as u64, frames * FRAME as u64);
    assert!((35..=60).contains(&frames), "about 450 ms of frames, got {frames}");
    assert!(got[..3_200].iter().all(|s| (*s - 8_000).abs() < 4));
    assert!(got[3_200..].iter().all(|s| *s == 0), "silence after the samples");
  }

  #[test]
  fn a_feed_of_exact_zeros_is_never_heard() {
    // What macOS hands over when System Audio Recording is refused: samples, all zero.
    let (_got, outputs, heard) = collector_heard();
    let (feed_tx, feed_rx) = mpsc::channel::<Feed>();
    let (mut producer, consumer) = rtrb::RingBuffer::<f32>::new(48_000);
    feed_tx.send(Feed { consumer, rate: 48_000 }).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let thread = std::thread::spawn(move || dsp_loop(flag, feed_rx, outputs));
    for _ in 0..20 {
      for _ in 0..480 {
        let _ = producer.push(0.0);
      }
      std::thread::sleep(Duration::from_millis(10));
    }
    stop.store(true, Ordering::SeqCst);
    assert!(thread.join().unwrap() > 0);
    assert!(!heard.load(Ordering::SeqCst), "zeros are not sound");
  }

  #[test]
  fn a_silent_feed_is_padded_from_the_wall_clock() {
    // A device that never plays anything: the ring stays empty.
    let (got, outputs) = collector();
    let (feed_tx, feed_rx) = mpsc::channel::<Feed>();
    let (_producer, consumer) = rtrb::RingBuffer::<f32>::new(64);
    feed_tx.send(Feed { consumer, rate: 48_000 }).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let thread = std::thread::spawn(move || dsp_loop(flag, feed_rx, outputs));
    std::thread::sleep(Duration::from_millis(600));
    stop.store(true, Ordering::SeqCst);
    let frames = thread.join().unwrap();
    assert!(
      (55..=75).contains(&frames),
      "the channel keeps pace without audio: {frames}"
    );
    assert!(got.lock().unwrap().iter().all(|s| *s == 0));
  }

  #[test]
  fn device_audio_is_resampled_and_never_padded_while_it_flows() {
    let (got, outputs, heard) = collector_heard();
    let (feed_tx, feed_rx) = mpsc::channel::<Feed>();
    let (mut producer, consumer) = rtrb::RingBuffer::<f32>::new(96_000);
    feed_tx.send(Feed { consumer, rate: 48_000 }).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let began = Instant::now();
    let thread = std::thread::spawn(move || dsp_loop(flag, feed_rx, outputs));
    // 400 ms of a constant signal at 48 kHz, delivered in 10 ms bursts like a device would.
    for _ in 0..40 {
      for _ in 0..480 {
        let _ = producer.push(0.25);
      }
      std::thread::sleep(Duration::from_millis(10));
    }
    stop.store(true, Ordering::SeqCst);
    let frames = thread.join().unwrap();
    let ran = due_frames(began.elapsed());
    let got = got.lock().unwrap();
    // Stop pads to the wall clock, and sleeps run long on Windows and on CI's macOS machines
    // (1.5 s for these 400 ms), so the bound is the time that really passed, not 400 ms.
    assert!(frames >= 36, "at least the 400 ms that was played: {frames}");
    assert!(
      frames <= ran + 2,
      "never more than the {ran} frames of time that passed: {frames}"
    );
    let loud = got.iter().filter(|s| **s > 7_000).count();
    assert!(loud >= 16 * 330, "the audio itself is kept: {loud} samples");
    assert!(heard.load(Ordering::SeqCst), "real sound marks the channel as heard");
  }

  #[test]
  fn wall_clock_frames() {
    assert_eq!(due_frames(Duration::from_millis(0)), 0);
    assert_eq!(due_frames(Duration::from_millis(1_234)), 123);
  }
}
