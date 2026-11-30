//! Quick paste uses the same guarded delivery path as live dictation.
use crate::{
  db::{versions::TextVariant, Db},
  delivery::{self, Delivered},
  flowbar, settings, target,
};
use serde::Serialize;
use tauri::{AppHandle, Manager};

#[derive(Serialize)]
pub struct PasteResult {
  pub pasted: bool,
  pub message: String,
}

#[derive(Default)]
pub struct PasteLock(pub tokio::sync::Mutex<()>);

pub async fn paste_text(app: AppHandle, text: String) -> Result<PasteResult, String> {
  let state = app.state::<PasteLock>();
  let _guard = state.0.try_lock().map_err(|_| "A paste is already in progress.")?;
  crate::drafts::require_idle(&app).await?;
  let target = target::capture()
    .filter(|t| t.kind == target::TargetKind::App)
    .or_else(target::last_app_target);
  let smart = settings::load(&app).smart_paste;
  let a = app.clone();
  let result = tauri::async_runtime::spawn_blocking(move || {
    let tab = target.as_ref().and_then(|t| target::selected_tab(t.hwnd));
    delivery::deliver_with_options(&a, &text, target.as_ref(), tab, None, true, smart)
  })
  .await
  .map_err(|_| "Could not paste the text.")?;
  let result = match result {
    Delivered::Pasted => PasteResult {
      pasted: true,
      message: "Pasted.".into(),
    },
    Delivered::Copied(reason) => PasteResult {
      pasted: false,
      message: reason.notice().unwrap_or("Copied to clipboard.").into(),
    },
    Delivered::Failed => return Err("Could not copy or paste the text. It remains saved.".into()),
  };
  flowbar::notice(&app, &result.message);
  Ok(result)
}

#[tauri::command]
pub async fn quick_paste(app: AppHandle, variant: Option<TextVariant>) -> Result<PasteResult, String> {
  let text = app
    .state::<Db>()
    .last_text(variant.unwrap_or_default())
    .map_err(|_| "Could not load the last dictation.")?
    .filter(|s| !s.trim().is_empty())
    .ok_or("No transcript to paste yet.")?;
  paste_text(app, text).await
}

pub fn from_shortcut(app: &AppHandle, variant: TextVariant) {
  let app = app.clone();
  tauri::async_runtime::spawn(async move {
    if let Err(message) = quick_paste(app.clone(), Some(variant)).await {
      flowbar::notice(&app, &message);
    }
  });
}
