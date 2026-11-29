//! Explicit draft controls. The session actor still owns all recording transitions.
use crate::{
  db::{drafts::Draft, Db},
  session::{Phase, SessionHandle},
};
use tauri::{AppHandle, Emitter, Manager, State};

pub const DRAFT_EVENT: &str = "draft://changed";

pub async fn require_idle(app: &AppHandle) -> Result<(), String> {
  let snapshot = app
    .state::<SessionHandle>()
    .snapshot()
    .await
    .ok_or("The session manager is unavailable.")?;
  if !matches!(snapshot.phase, Phase::Idle | Phase::Error) {
    return Err("Pause the recording and wait for it to finish first.".into());
  }
  Ok(())
}
pub fn changed(app: &AppHandle) {
  let _ = app.emit(DRAFT_EVENT, ());
}

#[tauri::command]
pub async fn drafts_list(db: State<'_, Db>) -> Result<Vec<Draft>, String> {
  db.drafts().map_err(|_| "Could not load drafts.".into())
}

#[tauri::command]
pub async fn draft_create(app: AppHandle) -> Result<Draft, String> {
  require_idle(&app).await?;
  let draft = app.state::<Db>().create_draft()?;
  changed(&app);
  Ok(draft)
}

#[tauri::command]
pub async fn draft_activate(app: AppHandle, id: String, active: bool) -> Result<Draft, String> {
  require_idle(&app).await?;
  let draft = app.state::<Db>().set_draft_active(&id, active)?;
  changed(&app);
  Ok(draft)
}

#[tauri::command]
pub async fn draft_edit(app: AppHandle, id: String, revision: i64, text: String) -> Result<Draft, String> {
  require_idle(&app).await?;
  let draft = app.state::<Db>().edit_draft(&id, revision, &text)?;
  changed(&app);
  Ok(draft)
}

#[tauri::command]
pub async fn draft_delete(app: AppHandle, id: String, revision: i64) -> Result<(), String> {
  require_idle(&app).await?;
  app.state::<Db>().delete_draft(&id, revision)?;
  changed(&app);
  Ok(())
}

#[tauri::command]
pub async fn draft_paste(app: AppHandle, id: String) -> Result<crate::quick_paste::PasteResult, String> {
  require_idle(&app).await?;
  let draft = app.state::<Db>().draft(&id)?;
  if draft.text.trim().is_empty() {
    return Err("Record or type something into the draft first.".into());
  }
  // Stop collecting before delivery. The full draft stays saved, including after copy fallback.
  app.state::<Db>().set_draft_active(&id, false)?;
  changed(&app);
  crate::quick_paste::paste_text(app, draft.text).await
}
