//! Mac window and control identities are retained Accessibility elements in Target.m.
use super::*;
use std::ffi::{c_char, CStr};
use std::time::{Duration, Instant};

extern "C" {
  fn dh_track();
  fn dh_target() -> *mut c_char;
  fn dh_last() -> *mut c_char;
  fn dh_valid(token: isize, pid: i32) -> bool;
  fn dh_activate(token: isize, pid: i32) -> bool;
  fn dh_center(token: isize, x: *mut f64, y: *mut f64) -> bool;
  fn dh_focus(token: isize) -> *mut c_char;
  fn dh_tab(token: isize) -> *mut c_char;
  fn dh_text(limit: usize, before_caret: bool, window: isize, field: isize) -> *mut c_char;
  fn dh_cursor(window: isize, field: isize) -> *mut c_char;
  fn dh_cursor_matches(field: isize) -> bool;
  fn dh_modifiers() -> bool;
  fn dh_paste(token: isize, field: isize) -> bool;
  fn dh_request_access();
  fn dh_has_access() -> bool;
}
fn decode<T: serde::de::DeserializeOwned>(raw: *mut c_char) -> Option<T> {
  if raw.is_null() {
    return None;
  }
  unsafe {
    let value = serde_json::from_slice(CStr::from_ptr(raw).to_bytes()).ok();
    libc::free(raw.cast());
    value
  }
}
pub fn start_foreground_tracker() {
  unsafe { dh_track() }
}
pub fn request_access() {
  unsafe { dh_request_access() }
}
pub fn has_access() -> bool {
  unsafe { dh_has_access() }
}
pub fn capture() -> Option<Target> {
  decode(unsafe { dh_target() })
}
pub fn last_app_target() -> Option<Target> {
  decode(unsafe { dh_last() })
}
pub fn validate(t: &Target) -> Validation {
  if unsafe { dh_valid(t.hwnd, t.pid as i32) } {
    Validation::Valid
  } else {
    Validation::Closed
  }
}
pub fn foreground_relative_to(t: &Target) -> Foreground {
  match capture() {
    Some(now) if now.hwnd == t.hwnd && now.pid == t.pid => Foreground::Target,
    Some(now) if now.kind == TargetKind::OwnApp => Foreground::Neutral,
    _ => Foreground::OtherApp,
  }
}
pub fn activate(t: &Target) -> bool {
  unsafe { dh_activate(t.hwnd, t.pid as i32) }
}
pub fn window_center(hwnd: isize) -> Option<(i32, i32)> {
  let (mut x, mut y) = (0.0, 0.0);
  unsafe { dh_center(hwnd, &mut x, &mut y) }.then_some((x as i32, y as i32))
}
pub fn start_focus(target: &Target) -> Option<FocusSnapshot> {
  if target.focus_hwnd == 0 {
    return None;
  }
  let field = target.focus_hwnd as i32;
  // Capture the control from the original AX window query, even if focus already moved.
  Some(FocusSnapshot {
    runtime_id: vec![field],
    secure: !cursor_field_matches(&[field]),
    tab: None,
  })
}
pub fn focus_snapshot(hwnd: isize) -> Option<FocusSnapshot> {
  decode(unsafe { dh_focus(hwnd) })
}
pub fn selected_tab(hwnd: isize) -> Option<TabPos> {
  decode(unsafe { dh_tab(hwnd) })
}
pub fn focused_text(max: usize) -> Option<(Vec<i32>, String)> {
  decode(unsafe { dh_text(max, false, 0, 0) })
}
pub fn context_before_caret(window: isize, focus: &FocusSnapshot, max: usize) -> Option<String> {
  let field = *focus.runtime_id.first()? as isize;
  decode::<(Vec<i32>, String)>(unsafe { dh_text(max, true, window, field) }).map(|(_, text)| text)
}
pub fn cursor_context(t: &Target) -> Option<crate::insertion::CursorContext> {
  decode(unsafe { dh_cursor(t.hwnd, t.focus_hwnd) })
}
pub fn cursor_field_matches(id: &[i32]) -> bool {
  matches!(id, [field] if unsafe { dh_cursor_matches(*field as isize) })
}
pub fn wait_modifiers_released(timeout: Duration) -> bool {
  let start = Instant::now();
  while unsafe { dh_modifiers() } && start.elapsed() < timeout {
    std::thread::sleep(Duration::from_millis(10));
  }
  !unsafe { dh_modifiers() }
}
pub fn send_paste(target: &Target) -> bool {
  unsafe { dh_paste(target.hwnd, target.focus_hwnd) }
}
