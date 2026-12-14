//! System audio spike: open the loopback of the default output for a few seconds and report how
//! many 16 kHz samples arrived and how loud they were. Nothing is saved or printed but numbers.
//! Run: cargo run --example system_probe
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use dictation_hud::audio::levels::LevelMeter;
use dictation_hud::meeting::system::{SystemCapture, SystemOutputs};

fn main() {
  let seconds = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(4u64);
  let samples = Arc::new(AtomicU64::new(0));
  let loud = Arc::new(AtomicU64::new(0));
  let peak = Arc::new(AtomicI32::new(0));
  let (n, l, p) = (samples.clone(), loud.clone(), peak.clone());
  let outputs = SystemOutputs {
    levels: Arc::new(LevelMeter::default()),
    frame_sinks: vec![Box::new(move |frame: &[i16]| {
      n.fetch_add(frame.len() as u64, Ordering::Relaxed);
      let top = frame.iter().map(|s| i32::from(*s).abs()).max().unwrap_or(0);
      if top > 0 {
        l.fetch_add(frame.len() as u64, Ordering::Relaxed);
      }
      p.fetch_max(top, Ordering::Relaxed);
    })],
    heard: Arc::new(AtomicBool::new(false)),
  };
  let access = dictation_hud::meeting::permissions::current();
  println!(
    "microphone {:?}, system audio {:?}, other apps playing {}",
    access.microphone,
    access.system_audio,
    dictation_hud::meeting::permissions::other_apps_playing()
  );
  let started = Instant::now();
  let capture = SystemCapture::start(None, outputs).expect("system capture did not start");
  println!("opened in {:?}", started.elapsed());
  std::thread::sleep(Duration::from_secs(seconds));
  let frames = capture.stop();
  let elapsed = started.elapsed().as_secs_f64();
  let got = samples.load(Ordering::Relaxed);
  println!(
    "{got} samples in {elapsed:.2} s ({:.0} per second, 16000 expected), {frames} frames written",
    got as f64 / elapsed
  );
  println!(
    "{} samples carried sound, peak {} of 32767",
    loud.load(Ordering::Relaxed),
    peak.load(Ordering::Relaxed)
  );
}
