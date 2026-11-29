//! Global dictation shortcut, registered and handled in Rust.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Deserialize;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};
use tauri_plugin_store::StoreExt;

use crate::session::{Input, SessionHandle, Trigger};

pub const DEFAULT_HOTKEY: &str = "Ctrl+Shift+Alt+H";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShortcutAction {
  Dictate,
  PasteLast,
  PasteBeforeAi,
}

impl ShortcutAction {
  fn key(self) -> &'static str {
    match self {
      Self::Dictate => "hotkey",
      Self::PasteLast => "paste_hotkey",
      Self::PasteBeforeAi => "paste_before_ai_hotkey",
    }
  }
  fn default_combo(self) -> &'static str {
    match self {
      Self::Dictate => DEFAULT_HOTKEY,
      Self::PasteLast => "Ctrl+Shift+Alt+V",
      Self::PasteBeforeAi => "Ctrl+Shift+Alt+B",
    }
  }
}
const ACTIONS: [ShortcutAction; 3] = [
  ShortcutAction::Dictate,
  ShortcutAction::PasteLast,
  ShortcutAction::PasteBeforeAi,
];

#[derive(Default)]
pub struct Bindings(Mutex<Vec<(ShortcutAction, Shortcut, String)>>);

/// A press counts only after this much quiet since the previous press (accepted or not), so
/// a burst of presses acts once.
const PRESS_GUARD: Duration = Duration::from_millis(400);
static LAST_PRESS: Mutex<Option<Instant>> = Mutex::new(None);

fn accept_press(now: Instant) -> bool {
  let mut last = LAST_PRESS.lock().unwrap();
  let accept = last.is_none_or(|prev| now.saturating_duration_since(prev) >= PRESS_GUARD);
  *last = Some(now);
  accept
}

/// The shortcut swallows its main key, so the focused app sees Alt (or Win) pressed and
/// released with nothing in between. Windows treats that as "open the menu bar" (Alt) or
/// "open Start" (Win), which steals keyboard focus from the text field and breaks the later
/// paste. Injecting an unassigned virtual key while the modifier is still down cancels that,
/// the same "menu mask key" technique AutoHotkey uses.
#[cfg(windows)]
fn mask_modifier_release() {
  use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, VIRTUAL_KEY,
  };
  const VK_UNASSIGNED: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);
  let key = |flags: KEYBD_EVENT_FLAGS| INPUT {
    r#type: INPUT_KEYBOARD,
    Anonymous: INPUT_0 {
      ki: KEYBDINPUT {
        wVk: VK_UNASSIGNED,
        wScan: 0,
        dwFlags: flags,
        time: 0,
        dwExtraInfo: 0,
      },
    },
  };
  let inputs = [key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)];
  let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
  tracing::debug!(sent, "modifier release masked");
}

#[cfg(not(windows))]
fn mask_modifier_release() {}

pub fn plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
  tauri_plugin_global_shortcut::Builder::new()
    .with_handler(|app, shortcut, event| {
      use tauri_plugin_global_shortcut::Modifiers;
      tracing::debug!(state = ?event.state(), mods = ?shortcut.mods, "shortcut event");
      if event.state() == ShortcutState::Pressed && shortcut.mods.intersects(Modifiers::ALT | Modifiers::SUPER) {
        mask_modifier_release();
      }
      // The OS reports both press and release; only a press is an intent.
      if event.state() == ShortcutState::Pressed && accept_press(Instant::now()) {
        let action = app.try_state::<Bindings>().and_then(|b| {
          b.0
            .lock()
            .unwrap()
            .iter()
            .find(|(_, s, _)| s.id() == shortcut.id())
            .map(|b| b.0)
        });
        match action {
          Some(ShortcutAction::Dictate) => {
            if let Some(session) = app.try_state::<SessionHandle>() {
              session.try_send(Input::Toggle(Trigger::Hotkey));
            }
          }
          Some(ShortcutAction::PasteLast) => {
            crate::quick_paste::from_shortcut(app, crate::db::versions::TextVariant::Final)
          }
          Some(ShortcutAction::PasteBeforeAi) => {
            crate::quick_paste::from_shortcut(app, crate::db::versions::TextVariant::BeforeAi)
          }
          None => {}
        }
      }
    })
    .build()
}

pub fn get_hotkey(app: &AppHandle) -> String {
  current(app, ShortcutAction::Dictate)
}

fn stored(app: &AppHandle, action: ShortcutAction) -> String {
  app
    .store("prefs.json")
    .ok()
    .and_then(|s| s.get(action.key()))
    .and_then(|v| v.as_str().map(str::to_string))
    .filter(|s| !s.is_empty())
    .unwrap_or_else(|| action.default_combo().into())
}

fn current(app: &AppHandle, action: ShortcutAction) -> String {
  app
    .try_state::<Bindings>()
    .and_then(|b| b.0.lock().unwrap().iter().find(|b| b.0 == action).map(|b| b.2.clone()))
    .unwrap_or_else(|| stored(app, action))
}

fn parse(combo: &str) -> Result<Shortcut, String> {
  combo.parse::<Shortcut>().map_err(|e| format!("Invalid shortcut: {e}"))
}

/// Registers the stored shortcut at startup, falling back to the default.
pub fn register_stored(app: &AppHandle) {
  let bindings = app.state::<Bindings>();
  let mut bindings = bindings.0.lock().unwrap();
  for action in ACTIONS {
    for combo in [stored(app, action), action.default_combo().into()] {
      let Ok(shortcut) = parse(&combo) else {
        continue;
      };
      if bindings.iter().any(|(_, s, _)| s.id() == shortcut.id()) {
        continue;
      }
      if app.global_shortcut().register(shortcut).is_ok() {
        bindings.push((action, shortcut, combo));
        break;
      }
    }
    if !bindings.iter().any(|b| b.0 == action) {
      tracing::warn!(?action, "shortcut unavailable");
    }
  }
}

/// Registers a new shortcut and persists it only if registration succeeded. On failure the
/// previous shortcut is restored.
pub fn set_hotkey(app: &AppHandle, combo: &str) -> Result<(), String> {
  set_binding(app, ShortcutAction::Dictate, combo)
}

fn set_binding(app: &AppHandle, action: ShortcutAction, combo: &str) -> Result<(), String> {
  let shortcut = parse(combo)?;
  if shortcut.mods.is_empty() {
    return Err("Use at least one modifier, like Ctrl or Alt.".into());
  }
  let state = app.state::<Bindings>();
  let mut bindings = state.0.lock().unwrap();
  if bindings.iter().any(|(a, s, _)| *a != action && s.id() == shortcut.id()) {
    return Err("Another Dictation HUD action uses that shortcut.".into());
  }
  let previous = bindings.iter().find(|b| b.0 == action).cloned();
  let same = previous.as_ref().is_some_and(|b| b.1.id() == shortcut.id());
  let store = app.store("prefs.json").map_err(|e| e.to_string())?;
  if !same {
    app
      .global_shortcut()
      .register(shortcut)
      .map_err(|_| "That shortcut is already in use.")?;
  }
  let old_value = store.get(action.key());
  store.set(action.key(), combo);
  if store.save().is_err() {
    if let Some(v) = old_value {
      store.set(action.key(), v);
    } else {
      store.delete(action.key());
    }
    if !same {
      let _ = app.global_shortcut().unregister(shortcut);
    }
    return Err("Could not save the shortcut.".into());
  }
  if !same {
    if let Some((_, old, _)) = previous {
      let _ = app.global_shortcut().unregister(old);
    }
  }
  bindings.retain(|b| b.0 != action);
  bindings.push((action, shortcut, combo.into()));
  if action == ShortcutAction::Dictate {
    let _ = app.emit("shortcut://dictate", combo);
  }
  Ok(())
}

#[tauri::command]
pub fn get_shortcut(app: AppHandle, action: ShortcutAction) -> String {
  current(&app, action)
}

#[tauri::command]
pub fn set_shortcut(app: AppHandle, action: ShortcutAction, combo: String) -> Result<(), String> {
  set_binding(&app, action, &combo)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn default_and_recorder_formats_parse() {
    for combo in [DEFAULT_HOTKEY, "Ctrl+Space", "Alt+F9", "Ctrl+Shift+D"] {
      assert!(parse(combo).is_ok(), "{combo}");
    }
    assert!(parse("NotAKey+++").is_err());
  }

  #[test]
  fn action_defaults_are_distinct_and_aliases_collide() {
    let ids: std::collections::HashSet<_> = ACTIONS.iter().map(|a| parse(a.default_combo()).unwrap().id()).collect();
    assert_eq!(ids.len(), ACTIONS.len());
    assert_eq!(
      parse("Ctrl+Shift+Alt+V").unwrap().id(),
      parse("Alt+Control+Shift+KeyV").unwrap().id()
    );
  }

  #[test]
  fn press_guard_drops_chatter() {
    let t0 = Instant::now() + Duration::from_secs(3600);
    assert!(accept_press(t0));
    assert!(!accept_press(t0 + Duration::from_millis(250)));
    assert!(
      !accept_press(t0 + Duration::from_millis(500)),
      "burst keeps resetting the guard"
    );
    assert!(accept_press(t0 + Duration::from_millis(950)));
  }
}
