//! macOS side of the Notetaker windows (see `macos/Notetaker.m`).
//!
//! Tauri's macOS work area keeps the top of the whole screen, so a window placed there would
//! sit under the menu bar (and the notch). Placement here reads `NSScreen.visibleFrame` directly
//! and sets the frame in AppKit points.

use std::ffi::c_void;

use tauri::{AppHandle, Manager, WebviewWindow};

use crate::flowbar::Rect;

extern "C" {
  fn dh_nt_style(window: *mut c_void, kind: i32);
  fn dh_nt_order_front(window: *mut c_void);
  fn dh_nt_screen(main: *mut c_void, visible: *mut f64, frame: *mut f64) -> bool;
  fn dh_nt_frame(window: *mut c_void, frame: *mut f64) -> bool;
  fn dh_nt_set_frame(window: *mut c_void, x: f64, y: f64, w: f64, h: f64);
  fn dh_nt_covered(window: *mut c_void) -> bool;
  fn dh_nt_protected(window: *mut c_void) -> bool;
}

/// An AppKit rectangle: origin at the bottom left, in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
  pub x: f64,
  pub y: f64,
  pub w: f64,
  pub h: f64,
}

impl Frame {
  fn from(v: [f64; 4]) -> Frame {
    Frame {
      x: v[0],
      y: v[1],
      w: v[2],
      h: v[3],
    }
  }

  /// The same area as a top-left rectangle, as the shared layout code expects.
  pub fn as_rect(self) -> Rect {
    Rect {
      x: self.x.round() as i32,
      y: 0,
      w: self.w.max(0.0).round() as u32,
      h: self.h.max(0.0).round() as u32,
    }
  }

  /// Turns `r`, laid out inside `self.as_rect()`, back into AppKit coordinates.
  pub fn place(self, r: Rect) -> Frame {
    Frame {
      x: r.x as f64,
      y: self.y + self.h - r.y as f64 - r.h as f64,
      w: r.w as f64,
      h: r.h as f64,
    }
  }
}

fn ns(win: &WebviewWindow) -> Option<*mut c_void> {
  win.ns_window().ok().filter(|p| !p.is_null())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
  Notepad = 0,
  Pill = 1,
}

pub fn style(win: &WebviewWindow, kind: Kind) {
  if let Some(p) = ns(win) {
    unsafe { dh_nt_style(p, kind as i32) };
  }
}

/// Shows the window above other apps without making this app active.
pub fn order_front(win: &WebviewWindow) {
  if let Some(p) = ns(win) {
    unsafe { dh_nt_order_front(p) };
  }
}

/// The visible frame of the screen the user is on.
pub fn visible(app: &AppHandle) -> Option<Frame> {
  let main = app
    .get_webview_window("main")
    .and_then(|w| ns(&w))
    .unwrap_or(std::ptr::null_mut());
  let (mut visible, mut frame) = ([0.0f64; 4], [0.0f64; 4]);
  unsafe { dh_nt_screen(main, visible.as_mut_ptr(), frame.as_mut_ptr()) }.then(|| Frame::from(visible))
}

pub fn frame(win: &WebviewWindow) -> Option<Frame> {
  let p = ns(win)?;
  let mut f = [0.0f64; 4];
  unsafe { dh_nt_frame(p, f.as_mut_ptr()) }.then(|| Frame::from(f))
}

pub fn set_frame(win: &WebviewWindow, f: Frame) {
  if let Some(p) = ns(win) {
    unsafe { dh_nt_set_frame(p, f.x, f.y, f.w, f.h) };
  }
}

pub fn covered(win: &WebviewWindow) -> bool {
  ns(win).is_some_and(|p| unsafe { dh_nt_covered(p) })
}

/// Whether macOS was asked to keep the window out of screenshots and sharing.
pub fn protected(win: &WebviewWindow) -> bool {
  ns(win).is_some_and(|p| unsafe { dh_nt_protected(p) })
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::meeting::window::{dock, pill_place};

  // A 14-inch MacBook: 1512 x 982 points, a 38 point menu bar with the notch, the Dock at the
  // bottom taking 70 points.
  const NOTCHED: Frame = Frame {
    x: 0.0,
    y: 70.0,
    w: 1512.0,
    h: 874.0,
  };

  #[test]
  fn the_notepad_fills_the_visible_height_below_the_menu_bar_and_above_the_dock() {
    let f = NOTCHED.place(dock(NOTCHED.as_rect(), 1.0));
    assert_eq!(f.y, 70.0, "starts at the top of the Dock");
    assert_eq!(f.y + f.h, 944.0, "ends at the bottom of the menu bar");
    assert_eq!(f.x + f.w, 1512.0, "flush with the right edge");
    assert_eq!(f.w, 454.0, "30 percent of the width");
  }

  #[test]
  fn a_second_screen_left_of_the_main_one_and_lower() {
    let left = Frame {
      x: -1920.0,
      y: -300.0,
      w: 1920.0,
      h: 1055.0,
    };
    let f = left.place(dock(left.as_rect(), 1.0));
    assert_eq!((f.x + f.w, f.y, f.h), (0.0, -300.0, 1055.0));
  }

  #[test]
  fn the_pill_sits_in_the_middle_of_the_right_edge_and_drops_below_a_right_flow_bar() {
    let mid = NOTCHED.place(pill_place(NOTCHED.as_rect(), 1.0, false));
    assert_eq!(mid.x + mid.w, 1512.0 - 6.0);
    let centre = mid.y + mid.h / 2.0;
    assert!((centre - (70.0 + 874.0 / 2.0)).abs() <= 1.0, "centred: {centre}");
    let lower = NOTCHED.place(pill_place(NOTCHED.as_rect(), 1.0, true));
    assert!(lower.y < mid.y - 90.0, "moves down, which is a smaller AppKit y");
    assert!(lower.y >= NOTCHED.y, "stays above the Dock");
  }

  #[test]
  fn a_dock_on_the_left_moves_the_visible_frame_not_the_right_edge() {
    let left_dock = Frame {
      x: 80.0,
      y: 0.0,
      w: 1432.0,
      h: 944.0,
    };
    let f = left_dock.place(dock(left_dock.as_rect(), 1.0));
    assert_eq!(f.x + f.w, 1512.0);
    assert_eq!((f.y, f.h), (0.0, 944.0));
  }
}
