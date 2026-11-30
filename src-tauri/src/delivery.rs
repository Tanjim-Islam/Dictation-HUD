//! Safe delivery of the final text.
//!
//! The text always goes to the clipboard first. A paste keystroke is sent only when the
//! session's target window still exists, belongs to the same process, and is (or can safely be
//! brought back to) the foreground. If the user moved to another application, the target
//! closed, or input would be blocked, the text stays on the clipboard and the reason is
//! reported. After a successful paste the previous clipboard text is restored.

use std::time::Duration;

use serde::Serialize;
use tauri::AppHandle;
use tauri_plugin_clipboard_manager::ClipboardExt;

use crate::target::{self, Foreground, TabPos, Target, TargetKind, Validation};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CopyReason {
  AutoPasteOff,
  #[cfg(target_os = "macos")]
  AccessibilityPermission,
  NoTarget,
  TargetClosed,
  TargetChanged,
  SwitchedApp,
  ElevatedTarget,
  FocusFailed,
  KeystrokeFailed,
  /// A different tab of the same window is selected than when dictation started.
  TabChanged,
  FocusChanged,
  ModifiersHeld,
}

impl CopyReason {
  pub fn code(self) -> &'static str {
    match self {
      CopyReason::AutoPasteOff => "auto_paste_off",
      #[cfg(target_os = "macos")]
      CopyReason::AccessibilityPermission => "accessibility_permission",
      CopyReason::NoTarget => "no_target",
      CopyReason::TargetClosed => "target_closed",
      CopyReason::TargetChanged => "target_changed",
      CopyReason::SwitchedApp => "switched_app",
      CopyReason::ElevatedTarget => "elevated_target",
      CopyReason::FocusFailed => "focus_failed",
      CopyReason::KeystrokeFailed => "keystroke_failed",
      CopyReason::TabChanged => "tab_changed",
      CopyReason::FocusChanged => "focus_changed",
      CopyReason::ModifiersHeld => "modifiers_held",
    }
  }

  /// Short explanation shown in the Flow Bar notice.
  pub fn notice(self) -> Option<&'static str> {
    match self {
      CopyReason::AutoPasteOff => None,
      #[cfg(target_os = "macos")]
      CopyReason::AccessibilityPermission => {
        Some("Copied. Allow Dictation HUD to control this Mac in Privacy & Security.")
      }
      CopyReason::NoTarget => Some("Copied. No text field was active when you started."),
      CopyReason::TargetClosed | CopyReason::TargetChanged => Some("Copied. The original window was closed."),
      CopyReason::SwitchedApp => Some("Copied. You switched to another app."),
      CopyReason::ElevatedTarget => Some("Copied. That app runs as administrator, so it can't be typed into."),
      CopyReason::FocusFailed => Some("Copied. The original window could not be focused."),
      CopyReason::KeystrokeFailed => Some("Copied. The paste keystroke was blocked."),
      CopyReason::TabChanged => Some("Copied. You switched tabs."),
      CopyReason::FocusChanged => Some("Copied. The text field changed before pasting."),
      CopyReason::ModifiersHeld => Some("Copied. Release the shortcut keys before pasting."),
    }
  }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Delivered {
  Pasted,
  Copied(CopyReason),
  /// Even the clipboard write failed.
  Failed,
}

/// Decides whether a paste is safe. Pure, so the rules are unit tested.
pub fn decide(
  auto_paste: bool,
  target: Option<&Target>,
  validation: Option<Validation>,
  fg: Option<Foreground>,
) -> Result<(), CopyReason> {
  if !auto_paste {
    return Err(CopyReason::AutoPasteOff);
  }
  let Some(t) = target else {
    return Err(CopyReason::NoTarget);
  };
  if t.kind != TargetKind::App {
    return Err(CopyReason::NoTarget);
  }
  match validation {
    Some(Validation::Valid) => {}
    Some(Validation::Replaced) => return Err(CopyReason::TargetChanged),
    _ => return Err(CopyReason::TargetClosed),
  }
  if t.elevated_mismatch {
    return Err(CopyReason::ElevatedTarget);
  }
  if fg == Some(Foreground::OtherApp) {
    return Err(CopyReason::SwitchedApp);
  }
  Ok(())
}

fn write_clipboard(app: &AppHandle, text: &str) -> bool {
  // Another app may hold the clipboard open briefly; retry instead of failing.
  for attempt in 0..6 {
    if app.clipboard().write_text(text.to_string()).is_ok() {
      return true;
    }
    std::thread::sleep(Duration::from_millis(30 * (attempt + 1)));
  }
  false
}

#[cfg(windows)]
mod keys {
  use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
    VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
  };

  fn held(vk: VIRTUAL_KEY) -> bool {
    (unsafe { GetAsyncKeyState(vk.0 as i32) } as u16 & 0x8000) != 0
  }

  /// Waits (bounded) for the user to release shortcut modifiers so Ctrl+V is not read as
  /// Ctrl+Shift+V or Ctrl+Alt+V.
  pub fn wait_modifiers_released(max: std::time::Duration) -> bool {
    let deadline = std::time::Instant::now() + max;
    while std::time::Instant::now() < deadline {
      if ![VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN, VK_CONTROL]
        .iter()
        .any(|k| held(*k))
      {
        return true;
      }
      std::thread::sleep(std::time::Duration::from_millis(20));
    }
    false
  }

  pub fn send_paste(_: &super::Target) -> bool {
    let key = |vk: VIRTUAL_KEY, up: bool| INPUT {
      r#type: INPUT_KEYBOARD,
      Anonymous: INPUT_0 {
        ki: KEYBDINPUT {
          wVk: vk,
          wScan: 0,
          dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) },
          time: 0,
          dwExtraInfo: 0,
        },
      },
    };
    const VK_V: VIRTUAL_KEY = VIRTUAL_KEY(0x56);
    let inputs = [
      key(VK_CONTROL, false),
      key(VK_V, false),
      key(VK_V, true),
      key(VK_CONTROL, true),
    ];
    let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
    sent as usize == inputs.len()
  }
}

#[cfg(target_os = "macos")]
use crate::target as keys;
#[cfg(not(any(windows, target_os = "macos")))]
mod keys {
  pub fn wait_modifiers_released(_: std::time::Duration) -> bool {
    true
  }
  pub fn send_paste(_: &super::Target) -> bool {
    false
  }
}

/// Delivers `text` for a session. Blocking (focus changes and key timing); call from a
/// blocking-capable task. `tab_at_start` is the selected tab of the target window when the
/// session started (tabbed windows share one handle, so a tab switch needs its own check).
pub fn deliver(
  app: &AppHandle,
  text: &str,
  target: Option<&Target>,
  tab_at_start: Option<TabPos>,
  auto_paste: bool,
) -> Delivered {
  deliver_with_options(app, text, target, tab_at_start, None, auto_paste, false)
}

pub fn deliver_with_options(
  app: &AppHandle,
  text: &str,
  target: Option<&Target>,
  tab_at_start: Option<TabPos>,
  field_at_start: Option<&[i32]>,
  auto_paste: bool,
  smart: bool,
) -> Delivered {
  let copy = |reason| {
    if write_clipboard(app, text) {
      Delivered::Copied(reason)
    } else {
      Delivered::Failed
    }
  };
  #[cfg(target_os = "macos")]
  if auto_paste && !target::has_access() {
    return copy(CopyReason::AccessibilityPermission);
  }
  let validation = target.map(target::validate);
  let fg = target.map(target::foreground_relative_to);
  if let Err(reason) = decide(auto_paste, target, validation, fg) {
    // When a window closes, focus jumps to another app before the handle disappears; report
    // the real cause.
    if reason == CopyReason::SwitchedApp {
      std::thread::sleep(Duration::from_millis(200));
      if target.map(target::validate) == Some(Validation::Closed) {
        return copy(CopyReason::TargetClosed);
      }
    }
    return copy(reason);
  }
  let t = target.expect("decide checked");
  if !keys::wait_modifiers_released(Duration::from_millis(1500)) {
    return copy(CopyReason::ModifiersHeld);
  }
  // Bring the target back (if a neutral window was in front) and restore the focused control.
  // This also cancels a menu/access-key mode the shortcut's modifier release may have opened.
  if target::foreground_relative_to(t) != Foreground::Target && !target::activate(t) {
    // The window may have been closing when it was first validated.
    return copy(match target::validate(t) {
      Validation::Closed => CopyReason::TargetClosed,
      Validation::Replaced => CopyReason::TargetChanged,
      Validation::Valid => CopyReason::FocusFailed,
    });
  }
  // Last checks right before the keystroke: still the same window in front, same tab.
  if target::foreground_relative_to(t) != Foreground::Target {
    return copy(CopyReason::FocusFailed);
  }
  if tab_at_start.is_some() && target::tab_changed(tab_at_start.as_ref(), target::selected_tab(t.hwnd).as_ref()) {
    return copy(CopyReason::TabChanged);
  }
  let context = if smart && !crate::textproc::Target::from_process(&t.process).is_code() {
    target::cursor_context(t)
  } else {
    None
  };
  let insertion = context
    .as_ref()
    .map(|c| {
      let lexicon = crate::app_host::lexicon(app);
      let literal_edges = (
        lexicon
          .snippets
          .iter()
          .any(|s| !s.expansion.is_empty() && text.starts_with(&s.expansion)),
        lexicon
          .snippets
          .iter()
          .any(|s| !s.expansion.is_empty() && text.ends_with(&s.expansion)),
      );
      crate::insertion::adapt(text, c, literal_edges)
    })
    .unwrap_or_else(|| text.into());
  // Reading the target accessibility tree can be slow. Revalidate after the read, before touching the clipboard again.
  if target::validate(t) != Validation::Valid || target::foreground_relative_to(t) != Foreground::Target {
    return copy(CopyReason::SwitchedApp);
  }
  if tab_at_start.is_some() && target::tab_changed(tab_at_start.as_ref(), target::selected_tab(t.hwnd).as_ref()) {
    return copy(CopyReason::TabChanged);
  }
  if context
    .as_ref()
    .is_some_and(|c| !target::cursor_field_matches(&c.focus_id))
  {
    return copy(CopyReason::FocusChanged);
  }
  // Field identity is checked even when smart formatting is disabled. Recheck after
  // the clipboard operation because delayed rendering can call into another process.
  let same_field = || field_at_start.is_none_or(|id| !id.is_empty() && target::cursor_field_matches(id));
  if !same_field() {
    tracing::debug!(
      known = field_at_start.is_some_and(|id| !id.is_empty()),
      "start field could not be verified"
    );
    return copy(CopyReason::FocusChanged);
  }
  #[cfg(any(windows, target_os = "macos"))]
  let Some((owner, sequence)) = crate::paste_clipboard::publish(app, &insertion) else {
    return Delivered::Failed;
  };
  #[cfg(not(any(windows, target_os = "macos")))]
  if !write_clipboard(app, &insertion) {
    return Delivered::Failed;
  }
  let reason = if target::foreground_relative_to(t) != Foreground::Target {
    Some(CopyReason::SwitchedApp)
  } else if !same_field() {
    Some(CopyReason::FocusChanged)
  } else if target::foreground_relative_to(t) != Foreground::Target {
    Some(CopyReason::SwitchedApp)
  } else if !keys::send_paste(t) {
    Some(CopyReason::KeystrokeFailed)
  } else {
    None
  };
  // A copy fallback publishes a fresh generation, invalidating temporary restoration.
  let outcome = reason.map_or(Delivered::Pasted, copy);
  #[cfg(any(windows, target_os = "macos"))]
  crate::paste_clipboard::restore_later(owner, sequence);
  outcome
}

#[cfg(test)]
mod tests {
  use super::*;

  fn t(kind: TargetKind, elevated: bool) -> Target {
    Target {
      hwnd: 1,
      focus_hwnd: 2,
      pid: 3,
      thread_id: 4,
      process: "notepad.exe".into(),
      title: "x".into(),
      class_name: "Notepad".into(),
      kind,
      elevated_mismatch: elevated,
    }
  }

  #[test]
  fn paste_only_when_safe() {
    let app = t(TargetKind::App, false);
    let ok = decide(true, Some(&app), Some(Validation::Valid), Some(Foreground::Target));
    assert_eq!(ok, Ok(()));
    // Tray click or the Flow Bar in front: target is brought back.
    assert_eq!(
      decide(true, Some(&app), Some(Validation::Valid), Some(Foreground::Neutral)),
      Ok(())
    );
  }

  #[test]
  fn never_pastes_into_another_app() {
    let app = t(TargetKind::App, false);
    assert_eq!(
      decide(true, Some(&app), Some(Validation::Valid), Some(Foreground::OtherApp)),
      Err(CopyReason::SwitchedApp)
    );
  }

  #[test]
  fn closed_or_reused_window_copies() {
    let app = t(TargetKind::App, false);
    assert_eq!(
      decide(true, Some(&app), Some(Validation::Closed), Some(Foreground::Neutral)),
      Err(CopyReason::TargetClosed)
    );
    assert_eq!(
      decide(true, Some(&app), Some(Validation::Replaced), Some(Foreground::Neutral)),
      Err(CopyReason::TargetChanged)
    );
  }

  #[test]
  fn shell_own_app_elevated_and_off_copy() {
    assert_eq!(decide(true, None, None, None), Err(CopyReason::NoTarget));
    let shell = t(TargetKind::Shell, false);
    assert_eq!(
      decide(true, Some(&shell), Some(Validation::Valid), Some(Foreground::Target)),
      Err(CopyReason::NoTarget)
    );
    let own = t(TargetKind::OwnApp, false);
    assert_eq!(
      decide(true, Some(&own), Some(Validation::Valid), Some(Foreground::Target)),
      Err(CopyReason::NoTarget)
    );
    let admin = t(TargetKind::App, true);
    assert_eq!(
      decide(true, Some(&admin), Some(Validation::Valid), Some(Foreground::Target)),
      Err(CopyReason::ElevatedTarget)
    );
    let app = t(TargetKind::App, false);
    assert_eq!(
      decide(false, Some(&app), Some(Validation::Valid), Some(Foreground::Target)),
      Err(CopyReason::AutoPasteOff)
    );
  }

  #[test]
  fn every_visible_reason_has_a_notice() {
    for r in [
      CopyReason::NoTarget,
      CopyReason::TargetClosed,
      CopyReason::TargetChanged,
      CopyReason::SwitchedApp,
      CopyReason::ElevatedTarget,
      CopyReason::FocusFailed,
      CopyReason::KeystrokeFailed,
      CopyReason::TabChanged,
      CopyReason::FocusChanged,
      CopyReason::ModifiersHeld,
    ] {
      assert!(r.notice().is_some(), "{r:?}");
    }
    assert!(CopyReason::AutoPasteOff.notice().is_none());
  }
}
