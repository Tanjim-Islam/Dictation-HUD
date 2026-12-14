pub mod app_host;
pub mod audio;
pub mod commands;
pub mod credentials;
pub mod cues;
pub mod custom;
pub mod db;
pub mod delivery;
pub mod dictionary;
pub mod drafts;
pub mod engine;
pub mod flowbar;
pub mod history;
pub mod hotkey;
pub mod insertion;
pub mod learning;
pub mod local_asr;
pub mod local_llm;
pub mod logging;
pub mod meeting;
#[cfg(windows)]
mod paste_clipboard;
#[cfg(target_os = "macos")]
#[path = "paste_clipboard_mac.rs"]
mod paste_clipboard;
pub mod prompt;
pub mod providers;
#[cfg(all(debug_assertions, target_os = "macos"))]
mod qa;
pub mod quick_paste;
#[cfg(target_os = "macos")]
mod quit_mac;
pub mod refine;
pub mod services;
pub mod session;
pub mod settings;
mod sparkle;
pub mod target;
pub mod textproc;
pub mod transcript;
pub mod tray;

use std::sync::Arc;
use std::time::Duration;

use serde::Deserialize;
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};
use tauri_plugin_autostart::ManagerExt as _;

use session::{Input, SessionHandle, Snapshot, Trigger};

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Intent {
  Toggle,
  Start,
  Finish,
  Cancel,
}

#[derive(Debug, Clone, Copy, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
enum IntentSource {
  FlowBar,
  #[default]
  App,
}

/// The only way a WebView can change session state.
#[tauri::command]
async fn session_intent(
  session: State<'_, SessionHandle>,
  intent: Intent,
  source: Option<IntentSource>,
) -> Result<(), String> {
  let trigger = match source.unwrap_or_default() {
    IntentSource::FlowBar => Trigger::FlowBar,
    IntentSource::App => Trigger::App,
  };
  let input = match intent {
    Intent::Toggle => Input::Toggle(trigger),
    Intent::Start => Input::Start(trigger),
    Intent::Finish => Input::Finish(trigger),
    Intent::Cancel => Input::Cancel(trigger),
  };
  session.send(input).await;
  Ok(())
}

#[tauri::command]
async fn session_snapshot(session: State<'_, SessionHandle>, db: State<'_, db::Db>) -> Result<Snapshot, String> {
  let mut snapshot = session
    .snapshot()
    .await
    .ok_or_else(|| "session manager unavailable".to_string())?;
  snapshot.is_draft = snapshot
    .session_id
    .as_deref()
    .is_some_and(|id| db.draft_for_session(id).ok().flatten().is_some());
  Ok(snapshot)
}

#[tauri::command]
async fn set_hotkey(app: AppHandle, combo: String) -> Result<(), String> {
  hotkey::set_hotkey(&app, &combo)
}

#[tauri::command]
async fn get_hotkey(app: AppHandle) -> Result<String, String> {
  Ok(hotkey::get_hotkey(&app))
}

#[tauri::command]
async fn set_autostart(app: AppHandle, enabled: bool) -> Result<(), String> {
  let autolaunch = app.autolaunch();
  if enabled {
    autolaunch.enable().map_err(|e| e.to_string())?;
  } else {
    autolaunch.disable().map_err(|e| e.to_string())?;
  }
  let mut prefs = settings::load(&app);
  prefs.autostart = enabled;
  settings::save(&app, &prefs)?;
  tracing::info!(enabled, "autostart updated");
  Ok(())
}

#[tauri::command]
fn get_autostart(app: AppHandle) -> Result<bool, String> {
  app.autolaunch().is_enabled().map_err(|e| e.to_string())
}

fn show_main_window(app: &AppHandle) {
  if let Some(w) = app.get_webview_window("main") {
    let _ = w.unminimize();
    let _ = w.show();
    let _ = w.set_focus();
  }
}

#[tauri::command]
fn drag_main_toolbar(window: tauri::WebviewWindow) -> Result<(), String> {
  #[cfg(target_os = "macos")]
  {
    extern "C" {
      fn dh_drag_main_toolbar(window: *mut std::ffi::c_void);
    }
    let main = window.clone();
    window
      .run_on_main_thread(move || {
        if let Ok(ptr) = main.ns_window() {
          unsafe { dh_drag_main_toolbar(ptr) }
        }
      })
      .map_err(|e| e.to_string())
  }
  #[cfg(not(target_os = "macos"))]
  window.start_dragging().map_err(|e| e.to_string())
}

/// Remembers the main window size (logical pixels) for the next start.
fn save_window_size(app: &AppHandle) {
  let Some(w) = app.get_webview_window("main") else {
    return;
  };
  let (Ok(size), Ok(scale)) = (w.inner_size(), w.scale_factor()) else {
    return;
  };
  if w.is_maximized().unwrap_or(false) || w.is_minimized().unwrap_or(false) || w.is_fullscreen().unwrap_or(false) {
    return;
  }
  let logical = size.to_logical::<f64>(scale);
  let mut s = settings::load(app);
  let new = Some([logical.width.round() as u32, logical.height.round() as u32]);
  if s.window_size != new {
    s.window_size = new;
    let _ = settings::save(app, &s);
  }
}

fn restore_window_size(app: &AppHandle) {
  let Some([w, h]) = settings::load(app).window_size else {
    return;
  };
  if let Some(win) = app.get_webview_window("main") {
    let _ = win.set_size(tauri::LogicalSize::new(w as f64, h as f64));
    let _ = win.center();
  }
}

/// Stops any active session safely, then exits.
fn graceful_exit(app: &AppHandle) {
  close_down(app, |app| app.exit(0));
}

/// Stops dictation and a recording meeting, restores muted apps, then calls `done`.
fn close_down(app: &AppHandle, done: fn(&AppHandle)) {
  save_window_size(app);
  let app = app.clone();
  tauri::async_runtime::spawn(async move {
    if let Some(session) = app.try_state::<SessionHandle>() {
      session.shutdown(Duration::from_secs(5)).await;
    }
    // A meeting still recording is closed properly; the next start finishes the note.
    if app
      .try_state::<meeting::service::Notetaker>()
      .is_some_and(|n| n.live().is_some())
    {
      let _ = tokio::time::timeout(Duration::from_secs(8), meeting::service::stop(&app, None)).await;
    }
    audio::mute::restore_now();
    tracing::info!("exiting");
    done(&app);
  });
}

pub fn run(context: tauri::Context<tauri::Wry>) -> tauri::Result<()> {
  #[cfg(target_os = "macos")]
  let mut context = context;
  #[cfg(target_os = "macos")]
  if let Some(main) = context.config_mut().app.windows.iter_mut().find(|w| w.label == "main") {
    // AppKit owns the title bar and its drag surface above the webview toolbar.
    main.decorations = true;
    main.hidden_title = true;
    main.title_bar_style = tauri::TitleBarStyle::Transparent;
  }
  #[cfg(target_os = "macos")]
  if let Some(notepad) = context
    .config_mut()
    .app
    .windows
    .iter_mut()
    .find(|w| w.label == meeting::window::NOTEPAD)
  {
    // The Notepad gets the standard traffic-light buttons and a native resizable frame. Its
    // close button only hides it (see the window events below).
    notepad.decorations = true;
    notepad.hidden_title = true;
    notepad.title_bar_style = tauri::TitleBarStyle::Overlay;
    // Centred on the 44 px header row.
    notepad.traffic_light_position = Some(tauri::utils::config::LogicalPosition { x: 16.0, y: 22.0 });
  }
  let app = tauri::Builder::default()
    .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
      show_main_window(app)
    }))
    .plugin(tauri_plugin_store::Builder::default().build())
    .plugin(tauri_plugin_autostart::init(
      tauri_plugin_autostart::MacosLauncher::LaunchAgent,
      Some(vec!["--hidden"]),
    ))
    .plugin(hotkey::plugin())
    .plugin(tauri_plugin_clipboard_manager::init())
    .plugin(tauri_plugin_updater::Builder::new().build())
    .plugin(tauri_plugin_process::init())
    // Folder picker for local speech models, opened only from Rust (no WebView permission).
    .plugin(tauri_plugin_dialog::init())
    .setup(|app| {
      if let Ok(dir) = app.path().app_log_dir() {
        if let Some(guard) = logging::init(&dir) {
          app.manage(guard);
        }
      }
      tracing::info!(version = %app.package_info().version, "Dictation HUD starting");
      #[cfg(all(debug_assertions, target_os = "macos"))]
      qa::start(app.handle());
      let data_dir = app.path().app_local_data_dir().expect("app data dir");
      audio::mute::init(Some(data_dir.clone()));
      let db = db::Db::open(&data_dir.join("history").join("dictation.db")).map_err(|e| {
        tracing::error!(error = %e, "could not open history database");
        e
      })?;
      match db.reconcile_interrupted() {
        Ok(0) => {}
        Ok(n) => tracing::warn!(sessions = n, "reconciled sessions left in progress by a previous run"),
        Err(e) => tracing::warn!(error = %e, "reconcile failed"),
      }
      let recordings = audio::store::RecordingsDir::new(data_dir.join("recordings"));
      app.manage(recordings.clone());
      app.manage(db);
      // Leftover raw recordings from a crash are encoded and attached in the background.
      {
        let handle = app.handle().clone();
        let dir = recordings.clone();
        tauri::async_runtime::spawn_blocking(move || {
          let db = handle.state::<db::Db>();
          let n = dir.recover(&db);
          if n > 0 {
            tracing::warn!(recordings = n, "recovered recordings left by a previous run");
            let _ = handle.emit(app_host::HISTORY_EVENT, ());
          }
        });
      }
      app.manage(services::Services::init(app.handle()));
      app.manage(app_host::CopyReasons::default());
      app.manage(history::Busy::default());
      app.manage(quick_paste::PasteLock::default());
      app.manage(hotkey::Bindings::default());
      app.manage(commands::LocalPulls::default());
      app.manage(local_asr::commands::LocalDownloads::default());
      app.manage(meeting::service::Notetaker::new(data_dir.join("meetings")));
      // Notes a crash left recording or processing are finished from what is on disk.
      meeting::service::recover(app.handle());
      history::start_retention(app.handle());
      target::start_foreground_tracker();
      let session = session::actor::spawn(Arc::new(app_host::TauriHost::new(app.handle().clone())));
      app.manage(session);
      // A WebView can invoke commands as soon as it loads, including while setup is running.
      // Both windows opt out of automatic creation so their first requests see all managed state.
      // The Notetaker's windows are built on first use (see meeting::window).
      for config in app
        .config()
        .app
        .windows
        .iter()
        .filter(|w| !meeting::window::lazy(&w.label))
      {
        tauri::WebviewWindowBuilder::from_config(app.handle(), config)?.build()?;
      }
      restore_window_size(app.handle());
      #[cfg(target_os = "macos")]
      if let Some(main) = app.get_webview_window("main") {
        extern "C" {
          fn dh_track_toolbar_clicks(window: *mut std::ffi::c_void);
        }
        unsafe { dh_track_toolbar_clicks(main.ns_window()?) };
      }
      // Launched at login: stay in the tray. Otherwise open the main window.
      if std::env::args().any(|a| a == "--hidden") {
        tracing::info!("started hidden (login launch)");
      } else {
        show_main_window(app.handle());
      }
      flowbar::hide(app.handle());
      #[cfg(target_os = "macos")]
      quit_mac::install(app.handle());
      if let Err(error) = tray::build(app, graceful_exit) {
        tracing::warn!(%error, "notification area unavailable; opening main window");
        show_main_window(app.handle());
      }
      hotkey::register_stored(app.handle());
      Ok(())
    })
    .on_window_event(|window, event| {
      // Closing the main window hides it; only tray Exit quits.
      match (window.label(), event) {
        // Closing the Notepad only hides it: a recording goes on and the pill takes over.
        (meeting::window::NOTEPAD, WindowEvent::CloseRequested { api, .. }) => {
          api.prevent_close();
          meeting::window::hide_notepad(window.app_handle());
        }
        (meeting::window::PILL, WindowEvent::CloseRequested { api, .. }) => api.prevent_close(),
        // Minimizing or restoring the Notepad swaps it with the pill.
        (meeting::window::NOTEPAD, WindowEvent::Resized(_) | WindowEvent::Focused(_)) => {
          meeting::window::sync_pill(window.app_handle());
        }
        _ => {}
      }
      if let WindowEvent::CloseRequested { api, .. } = event {
        if window.label() == "main" {
          api.prevent_close();
          save_window_size(window.app_handle());
          if window.app_handle().tray_by_id(tray::TRAY_ID).is_some() {
            let _ = window.hide();
          } else {
            graceful_exit(window.app_handle());
          }
        }
      }
    })
    .invoke_handler(tauri::generate_handler![
      sparkle::sparkle_update,
      drag_main_toolbar,
      session_intent,
      session_snapshot,
      set_hotkey,
      get_hotkey,
      hotkey::get_shortcut,
      hotkey::set_shortcut,
      quick_paste::quick_paste,
      drafts::drafts_list,
      drafts::draft_create,
      drafts::draft_activate,
      drafts::draft_edit,
      drafts::draft_delete,
      drafts::draft_paste,
      set_autostart,
      get_autostart,
      commands::get_settings,
      commands::update_settings,
      commands::save_custom_connection,
      commands::providers_overview,
      commands::set_provider_key,
      commands::clear_provider_key,
      commands::test_provider,
      commands::list_refine_models,
      commands::local_llm_status,
      commands::local_llm_start,
      commands::local_llm_pull,
      commands::local_llm_cancel_pull,
      local_asr::commands::local_stt_models,
      local_asr::commands::local_stt_download,
      local_asr::commands::local_stt_cancel,
      local_asr::commands::local_stt_remove,
      local_asr::commands::local_stt_link,
      local_asr::commands::local_stt_folder,
      local_asr::commands::local_stt_choose_folder,
      local_asr::commands::local_stt_reset_folder,
      commands::elevenlabs_pool_view,
      commands::elevenlabs_pool_add,
      commands::elevenlabs_pool_import,
      commands::elevenlabs_pool_remove,
      commands::elevenlabs_pool_clear,
      commands::elevenlabs_pool_set_multi,
      commands::elevenlabs_pool_refresh,
      commands::elevenlabs_pool_watch,
      commands::audio_devices,
      meeting::commands::meetings_list,
      meeting::commands::meeting_get,
      meeting::commands::meeting_live,
      meeting::commands::meeting_permissions,
      meeting::commands::meeting_fix_permission,
      meeting::commands::meeting_start,
      meeting::commands::meeting_resume,
      meeting::commands::meeting_stop,
      meeting::commands::meeting_update,
      meeting::commands::meeting_delete,
      meeting::commands::meeting_rename_speaker,
      meeting::commands::meeting_add_speaker,
      meeting::commands::meeting_remove_speaker,
      meeting::commands::meeting_segments_edit,
      meeting::commands::meeting_segments_speaker,
      meeting::commands::meeting_segments_delete,
      meeting::commands::meeting_audio,
      meeting::commands::meeting_summarize,
      meeting::commands::meeting_retranscribe,
      meeting::commands::meeting_ask,
      meeting::commands::meeting_messages,
      meeting::commands::meeting_chat_stop,
      meeting::commands::meeting_chat_clear,
      meeting::commands::meeting_copy,
      meeting::commands::meeting_folders,
      meeting::commands::meeting_folder_create,
      meeting::commands::meeting_folder_rename,
      meeting::commands::meeting_folder_delete,
      meeting::commands::meeting_storage,
      meeting::commands::notepad_open,
      meeting::commands::notepad_target,
      meeting::commands::notepad_close,
      meeting::commands::notetaker_open_main,
      history::history_list,
      history::history_detail,
      history::history_choose_version,
      history::history_fix,
      history::history_audio,
      history::history_copy,
      history::history_retry,
      history::history_recover,
      history::history_retry_refinement,
      history::history_export_wav,
      history::history_show_export,
      history::history_delete,
      history::history_storage,
      history::insights,
      history::home_stats,
      dictionary::dictionary_list,
      dictionary::dictionary_add,
      dictionary::dictionary_update,
      dictionary::dictionary_delete,
      dictionary::dictionary_accept,
      dictionary::dictionary_import,
      dictionary::snippets_list,
      dictionary::snippets_add,
      dictionary::snippets_update,
      dictionary::snippets_delete,
    ])
    .build(context)?;
  app.run(|_handle, _event| {
    #[cfg(target_os = "macos")]
    if matches!(_event, tauri::RunEvent::Reopen { .. }) {
      show_main_window(_handle);
    }
  });
  Ok(())
}
