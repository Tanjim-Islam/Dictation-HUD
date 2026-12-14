//! The Notetaker's two extra windows: the Notepad, docked to the right edge of the screen, and a
//! small pill that stays on top while a meeting records with the Notepad closed.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use tauri::{AppHandle, Emitter, Manager, WebviewWindow};
#[cfg(not(target_os = "macos"))]
use tauri::{PhysicalPosition, PhysicalSize};

use crate::flowbar::{Edge, Rect};

pub const NOTEPAD: &str = "notepad";
pub const PILL: &str = "meetingpill";
/// Tells one window which note to show: `{ id, window }`.
pub const OPEN_EVENT: &str = "meeting://open";

/// Notepad width: this share of the work area, kept within a readable range.
const DOCK_SHARE: f64 = 0.30;
const DOCK_MIN: f64 = 420.0;
const DOCK_MAX: f64 = 640.0;
/// Pill window size in logical pixels (the capsule plus room for its shadow).
pub const PILL_W: f64 = 44.0;
pub const PILL_H: f64 = 84.0;
const PILL_GAP: f64 = 6.0;

static DOCKED: AtomicBool = AtomicBool::new(false);
/// The note the Notepad should show. A window that is still loading reads it when it is ready.
static TARGET: Mutex<Option<String>> = Mutex::new(None);

/// The Notepad and the pill are built on first use, not at startup, so people who never use the
/// Notetaker pay nothing for them. Call this from a command or a task, never from a window
/// event handler: building a window there can deadlock on Windows.
fn ensure(app: &AppHandle, label: &str) -> Option<WebviewWindow> {
  if let Some(win) = app.get_webview_window(label) {
    return Some(win);
  }
  let config = app.config().app.windows.iter().find(|w| w.label == label)?;
  match tauri::WebviewWindowBuilder::from_config(app, config).and_then(|b| b.build()) {
    Ok(win) => {
      #[cfg(target_os = "macos")]
      super::window_mac::style(
        &win,
        if label == PILL {
          super::window_mac::Kind::Pill
        } else {
          super::window_mac::Kind::Notepad
        },
      );
      protect(app);
      Some(win)
    }
    Err(e) => {
      tracing::error!(error = %e, label, "could not create a Notetaker window");
      None
    }
  }
}

/// Windows that are created on first use instead of at startup.
pub fn lazy(label: &str) -> bool {
  label == NOTEPAD || label == PILL
}

/// The note the Notepad was last asked to show.
pub fn target() -> Option<String> {
  TARGET.lock().unwrap().clone()
}

/// Where the Notepad sits: the right edge of the work area, full height.
pub fn dock(work: Rect, scale: f64) -> Rect {
  let wanted = (work.w as f64 * DOCK_SHARE).clamp(DOCK_MIN * scale, DOCK_MAX * scale);
  let w = (wanted.round() as u32).min(work.w);
  Rect {
    x: work.x + (work.w - w) as i32,
    y: work.y,
    w,
    h: work.h,
  }
}

/// Where the pill sits: the right edge, vertically centered. When the Flow Bar docks to the
/// right edge too, the pill moves below it so the two never overlap.
pub fn pill_place(work: Rect, scale: f64, beside_flowbar: bool) -> Rect {
  let (w, h) = ((PILL_W * scale).round() as u32, (PILL_H * scale).round() as u32);
  let shift = if beside_flowbar {
    ((crate::flowbar::PILL_LONG / 2.0 + PILL_H / 2.0 + 12.0) * scale).round() as i32
  } else {
    0
  };
  let x = work.x + work.w as i32 - w as i32 - (PILL_GAP * scale).round() as i32;
  let y = work.y + (work.h as i32 - h as i32) / 2 + shift;
  Rect {
    x,
    y: y.clamp(work.y, work.y + (work.h as i32 - h as i32).max(0)),
    w,
    h,
  }
}

/// Work area and scale of the screen the user is on: the main window's when it is showing, else
/// the one under the cursor.
#[cfg(not(target_os = "macos"))]
fn monitor(app: &AppHandle) -> Option<(Rect, f64)> {
  let main = app
    .get_webview_window("main")
    .filter(|w| w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(false))
    .and_then(|w| w.current_monitor().ok().flatten());
  let m = main
    .or_else(|| {
      let p = app.cursor_position().ok()?;
      app.monitor_from_point(p.x, p.y).ok().flatten()
    })
    .or_else(|| app.primary_monitor().ok().flatten())?;
  let wa = m.work_area();
  Some((
    Rect {
      x: wa.position.x,
      y: wa.position.y,
      w: wa.size.width,
      h: wa.size.height,
    },
    m.scale_factor(),
  ))
}

/// Lays a window out on the screen the user is on with `layout` (given that screen's work area
/// and scale) and puts it there.
fn put(app: &AppHandle, win: &tauri::WebviewWindow, layout: impl Fn(Rect, f64) -> Rect) {
  #[cfg(target_os = "macos")]
  {
    // AppKit points with the menu bar, notch, Dock and Stage Manager strip left out.
    if let Some(visible) = super::window_mac::visible(app) {
      super::window_mac::set_frame(win, visible.place(layout(visible.as_rect(), 1.0)));
    }
  }
  #[cfg(not(target_os = "macos"))]
  if let Some((work, scale)) = monitor(app) {
    place(win, layout(work, scale));
  }
}

#[cfg(not(target_os = "macos"))]
fn place(win: &tauri::WebviewWindow, r: Rect) {
  // Move first (a screen with another scale may resize the window), then size, then move again.
  let _ = win.set_position(PhysicalPosition { x: r.x, y: r.y });
  let _ = win.set_size(PhysicalSize {
    width: r.w,
    height: r.h,
  });
  let _ = win.set_position(PhysicalPosition { x: r.x, y: r.y });
  // `set_position` moves the outer frame. A resizable window's frame is wider than what is drawn
  // (invisible resize borders), which would leave the Notepad a few pixels past the screen edge.
  // Shift it so the content itself lands on `r`.
  if let (Ok(outer), Ok(inner)) = (win.outer_position(), win.inner_position()) {
    let (dx, dy) = (inner.x - outer.x, inner.y - outer.y);
    if (dx, dy) != (0, 0) {
      let _ = win.set_position(PhysicalPosition {
        x: r.x - dx,
        y: r.y - dy,
      });
    }
  }
}

/// Whether other windows hide most of the Notepad. Showing but buried under the app the user
/// works in is as good as closed, so the pill takes over then too.
#[cfg(windows)]
fn covered(win: &tauri::WebviewWindow) -> bool {
  use windows::Win32::Foundation::{HWND, POINT};
  use windows::Win32::UI::WindowsAndMessaging::{GetAncestor, WindowFromPoint, GA_ROOT};
  let (Ok(at), Ok(size), Ok(h)) = (win.inner_position(), win.inner_size(), win.hwnd()) else {
    return false;
  };
  // Tauri's HWND comes from another `windows` crate version; rebuild ours from the raw value.
  let own = HWND(h.0);
  let x = at.x + size.width as i32 / 2;
  let hidden = (1..=3)
    .filter(|i| {
      let point = POINT {
        x,
        y: at.y + size.height as i32 * i / 4,
      };
      unsafe { GetAncestor(WindowFromPoint(point), GA_ROOT) != own }
    })
    .count();
  hidden >= 2
}

#[cfg(target_os = "macos")]
fn covered(win: &tauri::WebviewWindow) -> bool {
  super::window_mac::covered(win)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn covered(_win: &tauri::WebviewWindow) -> bool {
  false
}

/// Keeps the Notepad and the pill out of screen shares and screenshots when the setting is on.
pub fn protect(app: &AppHandle) {
  let hide = crate::settings::load(app).notetaker_hide_from_capture;
  for label in [NOTEPAD, PILL] {
    if let Some(win) = app.get_webview_window(label) {
      let _ = win.set_content_protected(hide);
    }
  }
}

/// Builds the pill window (if needed) and shows it when it should be on screen.
pub fn prepare_pill(app: &AppHandle) {
  let _ = ensure(app, PILL);
  sync_pill(app);
}

/// Shows the pill only while a meeting records and the user cannot see the Notepad (closed,
/// minimized, or covered by other windows). Safe to call from window event handlers: it never
/// builds a window.
pub fn sync_pill(app: &AppHandle) {
  apply_pill(app, true);
}

/// The same check on a timer while recording: another app coming to the front sends the Notepad
/// no event. A pill that is already showing stays where it is, so it never hops between screens.
pub fn watch_pill(app: &AppHandle) {
  apply_pill(app, false);
}

fn apply_pill(app: &AppHandle, replace: bool) {
  let Some(pill) = app.get_webview_window(PILL) else {
    return;
  };
  let recording = app
    .try_state::<super::service::Notetaker>()
    .is_some_and(|n| n.live().is_some());
  let notepad_seen = app
    .get_webview_window(NOTEPAD)
    .is_some_and(|w| w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(false) && !covered(&w));
  let showing = pill.is_visible().unwrap_or(false);
  if recording && !notepad_seen {
    if replace || !showing {
      let beside = Edge::parse(&crate::settings::load(app).flowbar_edge) == Some(Edge::Right);
      put(app, &pill, |work, scale| pill_place(work, scale, beside));
    }
    // On macOS the pill is shown without making the app active (the keyboard stays in the
    // meeting) and keeps the level its style gave it.
    #[cfg(target_os = "macos")]
    super::window_mac::order_front(&pill);
    #[cfg(not(target_os = "macos"))]
    {
      if !showing {
        let _ = pill.show();
      }
      let _ = pill.set_always_on_top(true);
    }
  } else if showing {
    let _ = pill.hide();
  }
}

/// Whether the Notepad takes the keyboard when it opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
  /// The user asked for the Notepad itself.
  Take,
  /// It opens as a side effect (a recording started): only when the app already has the
  /// keyboard, so typing in another app is never interrupted.
  IfAppActive,
}

fn app_active(app: &AppHandle) -> bool {
  app.webview_windows().values().any(|w| w.is_focused().unwrap_or(false))
}

/// Opens the Notepad. `redock` puts it back on the right edge; otherwise it is docked only the
/// first time and later keeps where the user moved it.
pub fn show_notepad(app: &AppHandle, meeting: Option<&str>, redock: bool, focus: Focus) {
  // Read before anything is shown: showing a window can change which one is active.
  let take_focus = focus == Focus::Take || app_active(app);
  let Some(win) = ensure(app, NOTEPAD) else {
    return;
  };
  protect(app);
  if let Some(id) = meeting {
    *TARGET.lock().unwrap() = Some(id.to_string());
  }
  if redock || !DOCKED.swap(true, Ordering::SeqCst) {
    if win.is_maximized().unwrap_or(false) {
      let _ = win.unmaximize();
    }
    put(app, &win, dock);
  }
  if let Some(id) = meeting {
    // Events reach every window, so the payload names the one that should act on it.
    let _ = app.emit(OPEN_EVENT, serde_json::json!({ "id": id, "window": NOTEPAD }));
  }
  let _ = win.unminimize();
  #[cfg(target_os = "macos")]
  if !take_focus {
    // Above the meeting app without taking the keyboard from it.
    super::window_mac::order_front(&win);
    sync_pill(app);
    return;
  }
  let _ = win.show();
  if take_focus {
    let _ = win.set_focus();
  } else {
    // Without the keyboard it would open behind the app the user is in. A round trip through
    // "always on top" lifts it above the other windows and leaves the keyboard where it is.
    let _ = win.set_always_on_top(true);
    let _ = win.set_always_on_top(false);
  }
  sync_pill(app);
}

pub fn hide_notepad(app: &AppHandle) {
  if let Some(win) = app.get_webview_window(NOTEPAD) {
    let _ = win.hide();
  }
  sync_pill(app);
}

/// Brings the main window forward, on a note when one is given.
pub fn show_main(app: &AppHandle, meeting: Option<&str>) {
  let Some(win) = app.get_webview_window("main") else {
    return;
  };
  let _ = win.unminimize();
  let _ = win.show();
  let _ = win.set_focus();
  let _ = app.emit(OPEN_EVENT, serde_json::json!({ "id": meeting, "window": "main" }));
}

/// Brings the main window forward with Settings open on the Notetaker section.
pub fn show_settings(app: &AppHandle) {
  let Some(win) = app.get_webview_window("main") else {
    return;
  };
  let _ = win.unminimize();
  let _ = win.show();
  let _ = win.set_focus();
  let _ = app.emit(crate::tray::OPEN_SETTINGS_EVENT, "notetaker");
}

#[cfg(test)]
mod tests {
  use super::*;

  const FULL_HD: Rect = Rect {
    x: 0,
    y: 0,
    w: 1920,
    h: 1032,
  };

  #[test]
  fn the_notepad_takes_the_right_third_at_full_height() {
    assert_eq!(
      dock(FULL_HD, 1.0),
      Rect {
        x: 1344,
        y: 0,
        w: 576,
        h: 1032
      }
    );
    // A second screen to the left, scaled 150%: the range scales with it.
    let left = Rect {
      x: -2560,
      y: 40,
      w: 2560,
      h: 1400,
    };
    let r = dock(left, 1.5);
    assert_eq!((r.w, r.x + r.w as i32, r.y, r.h), (768, 0, 40, 1400));
    // Small and huge screens stay readable; a tiny one never overflows.
    assert_eq!(dock(Rect { w: 1280, ..FULL_HD }, 1.0).w, 420);
    assert_eq!(dock(Rect { w: 3840, ..FULL_HD }, 1.0).w, 640);
    assert_eq!(
      dock(Rect { w: 300, ..FULL_HD }, 1.0),
      Rect {
        x: 0,
        w: 300,
        ..FULL_HD
      }
    );
  }

  #[test]
  fn the_pill_hugs_the_right_edge_and_avoids_a_right_docked_flow_bar() {
    let r = pill_place(FULL_HD, 1.0, false);
    assert_eq!((r.w, r.h), (44, 84));
    assert_eq!(r.x + r.w as i32, 1920 - 6);
    assert_eq!(r.y, (1032 - 84) / 2);
    let lower = pill_place(FULL_HD, 1.0, true);
    assert!(
      lower.y >= r.y + 100,
      "clear of the 100 px Flow Bar: {} vs {}",
      lower.y,
      r.y
    );
    let scaled = pill_place(FULL_HD, 2.0, false);
    assert_eq!((scaled.w, scaled.h), (88, 168));
    // On a very short screen it stays inside the work area.
    let short = Rect { h: 120, ..FULL_HD };
    let p = pill_place(short, 1.0, true);
    assert!(p.y >= 0 && p.y + p.h as i32 <= 120);
  }
}
