//! Core Audio process taps (macOS 14.2 and later), read through cpal as an ordinary input.
//!
//! A tap is wrapped in a private aggregate device. cpal finds that device by its UID and
//! records it like a microphone. Dropping the [`Tap`] destroys the device and the tap.

use std::ffi::{c_char, CString};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait};

use super::capture::AudioError;

extern "C" {
  fn dh_open_output_tap(output: *const c_char, aggregate: *const c_char, tap: *mut u32, device: *mut u32) -> i32;
  fn dh_open_system_tap(aggregate: *const c_char, tap: *mut u32, device: *mut u32) -> i32;
  fn dh_close_output_tap(tap: u32, device: u32);
}

pub struct Tap {
  tap: u32,
  device: u32,
}

impl Drop for Tap {
  fn drop(&mut self) {
    if self.device != 0 {
      unsafe { dh_close_output_tap(self.tap, self.device) };
    }
  }
}

fn aggregate_uid(kind: &str) -> (String, CString) {
  let uid = format!("com.r0ju.dictationhud.{kind}.{}", uuid::Uuid::new_v4());
  let c = CString::new(uid.as_str()).expect("generated ASCII UID");
  (uid, c)
}

/// Waits for the aggregate device to show up in cpal's device list.
fn find(host: &cpal::Host, tap: Tap, uid: String) -> Result<(Tap, cpal::Device), AudioError> {
  let id = cpal::DeviceId::new(host.id(), uid);
  let limit = Instant::now() + Duration::from_millis(500);
  loop {
    if let Some(input) = host.device_by_id(&id) {
      return Ok((tap, input));
    }
    if Instant::now() >= limit {
      return Err(AudioError::Open("Core Audio tap did not appear".into()));
    }
    std::thread::sleep(Duration::from_millis(10));
  }
}

impl Tap {
  /// What one output device plays. A full-duplex device (AirPods, a USB headset) also has a
  /// microphone; the tap exposes only its playback.
  pub fn output(host: &cpal::Host, output: &cpal::Device) -> Result<(Tap, cpal::Device), AudioError> {
    let id = output.id().map_err(|e| AudioError::Open(e.to_string()))?;
    let output_uid = CString::new(id.id()).map_err(|e| AudioError::Open(e.to_string()))?;
    let (uid, c_uid) = aggregate_uid("echo");
    let (mut tap, mut device) = (0, 0);
    let status = unsafe { dh_open_output_tap(output_uid.as_ptr(), c_uid.as_ptr(), &mut tap, &mut device) };
    if status != 0 {
      return Err(AudioError::Open(format!("Core Audio playback tap failed ({status})")));
    }
    find(host, Tap { tap, device }, uid)
  }

  /// Everything the computer plays, from every app but this one, on any output device.
  pub fn system(host: &cpal::Host) -> Result<(Tap, cpal::Device), AudioError> {
    let (uid, c_uid) = aggregate_uid("meeting");
    let (mut tap, mut device) = (0, 0);
    let status = unsafe { dh_open_system_tap(c_uid.as_ptr(), &mut tap, &mut device) };
    if status != 0 {
      return Err(AudioError::Open(format!("Core Audio system tap failed ({status})")));
    }
    find(host, Tap { tap, device }, uid)
  }
}
