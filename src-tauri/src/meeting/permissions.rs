//! What the operating system lets the Notetaker record.
//!
//! macOS asks the user twice: once for the microphone ("You") and once for System Audio
//! Recording ("Them", through a Core Audio tap). A refused microphone fails the start with a
//! clear message. A refused tap is not an error on macOS: the channel simply stays silent, so
//! the recording checks for that while it runs. Windows asks nothing, so everything is allowed.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
  Allowed,
  Denied,
  /// The user has not been asked yet; the first recording shows the system prompt.
  NotAsked,
  /// macOS does not say (System Audio Recording has no public status call).
  Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
  Microphone,
  SystemAudio,
}

#[derive(Debug, Clone, Serialize)]
pub struct Permissions {
  pub microphone: Access,
  pub system_audio: Access,
  /// The setting the user changes to fix a refusal, in the words System Settings uses.
  pub microphone_path: &'static str,
  pub system_audio_path: &'static str,
}

pub const MIC_PATH: &str = "System Settings > Privacy & Security > Microphone";
pub const SYSTEM_PATH: &str =
  "System Settings > Privacy & Security > Screen & System Audio Recording > System Audio Recording Only";

/// Shown when the microphone is refused.
pub fn microphone_refused() -> String {
  format!("Dictation HUD is not allowed to use the microphone. Turn it on in {MIC_PATH}, then start again.")
}

/// Shown when the "Them" channel stays silent while other apps play sound.
pub fn system_audio_silent() -> String {
  format!(
    "The other side is not being recorded: macOS is not sharing the computer's sound with Dictation HUD. Turn it on in {SYSTEM_PATH}, then stop and resume."
  )
}

fn from_code(code: i32) -> Access {
  match code {
    0 => Access::Allowed,
    1 => Access::Denied,
    2 => Access::NotAsked,
    _ => Access::Unknown,
  }
}

#[cfg(target_os = "macos")]
mod native {
  extern "C" {
    pub fn dh_microphone_permission() -> i32;
    pub fn dh_request_microphone_permission();
    pub fn dh_system_audio_permission() -> i32;
    pub fn dh_request_system_audio_permission();
    pub fn dh_other_process_playing() -> bool;
  }
}

pub fn microphone() -> Access {
  #[cfg(target_os = "macos")]
  return from_code(unsafe { native::dh_microphone_permission() });
  #[cfg(not(target_os = "macos"))]
  from_code(0)
}

pub fn system_audio() -> Access {
  #[cfg(target_os = "macos")]
  return from_code(unsafe { native::dh_system_audio_permission() });
  #[cfg(not(target_os = "macos"))]
  from_code(0)
}

pub fn current() -> Permissions {
  Permissions {
    microphone: microphone(),
    system_audio: system_audio(),
    microphone_path: MIC_PATH,
    system_audio_path: SYSTEM_PATH,
  }
}

/// Whether another app is playing sound right now (macOS). Elsewhere `false`: nothing to check.
pub fn other_apps_playing() -> bool {
  #[cfg(target_os = "macos")]
  return unsafe { native::dh_other_process_playing() };
  #[cfg(not(target_os = "macos"))]
  false
}

/// Shows the system prompt when the user was never asked, otherwise opens the right page of
/// System Settings (a refusal can only be changed there).
pub fn fix(kind: Kind) {
  #[cfg(target_os = "macos")]
  {
    let (access, anchor) = match kind {
      Kind::Microphone => (microphone(), "Privacy_Microphone"),
      Kind::SystemAudio => (system_audio(), "Privacy_AudioCapture"),
    };
    if access == Access::NotAsked {
      match kind {
        Kind::Microphone => unsafe { native::dh_request_microphone_permission() },
        Kind::SystemAudio => unsafe { native::dh_request_system_audio_permission() },
      }
      return;
    }
    let url = format!("x-apple.systempreferences:com.apple.preference.security?{anchor}");
    if let Err(e) = std::process::Command::new("/usr/bin/open").arg(url).spawn() {
      tracing::warn!(error = %e, "could not open System Settings");
    }
  }
  #[cfg(not(target_os = "macos"))]
  let _ = kind;
}

/// Asks for the microphone when the user was never asked and waits for the answer.
pub async fn ensure_microphone() -> Result<(), String> {
  let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
  if microphone() == Access::NotAsked {
    fix(Kind::Microphone);
  }
  loop {
    match microphone() {
      Access::Allowed | Access::Unknown => return Ok(()),
      Access::Denied => return Err(microphone_refused()),
      Access::NotAsked if std::time::Instant::now() >= deadline => {
        return Err("Allow Dictation HUD to use the microphone, then start again.".into())
      }
      Access::NotAsked => tokio::time::sleep(std::time::Duration::from_millis(200)).await,
    }
  }
}

/// Watches the "Them" channel for the silence macOS hands over when System Audio Recording is
/// refused. It speaks up once, only after a quiet channel overlapped other apps playing sound
/// on two checks in a row, or right away when macOS reports the refusal.
#[derive(Debug, Default)]
pub struct SilentSystem {
  strikes: u8,
  told: bool,
}

impl SilentSystem {
  /// `heard`: the channel carried sound this take. `playing`: another app plays sound now.
  /// `refused`: macOS says the permission is denied. Returns true the one time to tell.
  pub fn check(&mut self, heard: bool, playing: bool, refused: bool) -> bool {
    if self.told || heard {
      self.strikes = 0;
      return false;
    }
    self.strikes = if refused || playing { self.strikes + 1 } else { 0 };
    if refused || self.strikes >= 2 {
      self.told = true;
      return true;
    }
    false
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_refused_tap_is_reported_once() {
    let mut s = SilentSystem::default();
    assert!(s.check(false, false, true));
    assert!(!s.check(false, true, true), "only once");
  }

  #[test]
  fn silence_needs_two_checks_with_other_apps_playing() {
    let mut s = SilentSystem::default();
    assert!(!s.check(false, true, false));
    assert!(!s.check(false, false, false), "a quiet moment resets the count");
    assert!(!s.check(false, true, false));
    assert!(s.check(false, true, false));
  }

  #[test]
  fn a_channel_that_carried_sound_is_never_reported() {
    let mut s = SilentSystem::default();
    for _ in 0..5 {
      assert!(!s.check(true, true, false));
    }
  }

  #[test]
  fn nobody_playing_is_a_quiet_call_not_a_refusal() {
    let mut s = SilentSystem::default();
    for _ in 0..10 {
      assert!(!s.check(false, false, false));
    }
  }

  #[test]
  fn messages_name_the_setting_to_change() {
    assert!(microphone_refused().contains("Privacy & Security > Microphone"));
    assert!(system_audio_silent().contains("System Audio Recording Only"));
    assert!(!system_audio_silent().contains('\u{2014}'), "no em dashes");
  }

  #[cfg(not(target_os = "macos"))]
  #[test]
  fn other_platforms_ask_nothing() {
    assert_eq!(microphone(), Access::Allowed);
    assert_eq!(system_audio(), Access::Allowed);
    assert!(!other_apps_playing());
  }
}
