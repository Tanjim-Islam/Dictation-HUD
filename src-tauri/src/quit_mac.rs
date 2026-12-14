//! macOS: Quit in the app menu, Command-Q, logging out and a quit Apple event go through AppKit,
//! not the tray's Exit, and AppKit ends the process without asking the event loop. AppKit is
//! asked to wait while dictation and a recording close properly, then it quits as usual, so a
//! logout or shutdown carries on.
use std::sync::OnceLock;

use tauri::AppHandle;

static APP: OnceLock<AppHandle> = OnceLock::new();

extern "C" {
  fn dh_quit_install(requested: extern "C" fn());
  fn dh_quit_finish();
}

extern "C" fn requested() {
  tracing::info!("quit requested by the system");
  match APP.get() {
    Some(app) => crate::close_down(app, |_| unsafe { dh_quit_finish() }),
    None => unsafe { dh_quit_finish() },
  }
}

/// Call once from setup, after AppKit has finished launching.
pub fn install(app: &AppHandle) {
  let _ = APP.set(app.clone());
  unsafe { dh_quit_install(requested) };
}
