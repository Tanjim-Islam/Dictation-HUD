//! Notetaker commands for the main window, the Notepad and the recording pill.

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State};
use tauri_plugin_clipboard_manager::ClipboardExt;

use super::pipeline::{self, Material};
use super::service::{self, changed, db_err, LiveInfo, Notetaker};
use super::window;
use crate::db::meetings::{
  audio_state, FolderRow, MeetingItem, MeetingQuery, MeetingRow, MessageRow, SegmentRow, TakeRow, SPEAKER_ME,
  SPEAKER_THEM,
};
use crate::db::Db;

const GONE: &str = "This note no longer exists.";
const WORKING: &str = "This note is still being worked on. Try again in a moment.";
const MAX_TITLE: usize = 200;
const MAX_NOTES: usize = 200_000;
const MAX_NAME: usize = 60;
const MAX_SEGMENT: usize = 20_000;

#[derive(Serialize)]
pub struct MeetingDetail {
  #[serde(flatten)]
  pub meeting: MeetingRow,
  pub takes: Vec<TakeRow>,
  pub segments: Vec<SegmentRow>,
  /// Being recorded right now.
  pub recording: bool,
  /// A background job (saving, transcript, summary) is running.
  pub busy: bool,
  /// At least part of the recording can be played.
  pub has_audio: bool,
  pub audio_bytes: i64,
}

fn detail(app: &AppHandle, id: &str) -> Result<MeetingDetail, String> {
  let db = app.state::<Db>();
  let nt = app.state::<Notetaker>();
  let meeting = db.meeting(id).map_err(db_err)?.ok_or(GONE)?;
  let takes = db.takes(id).map_err(db_err)?;
  let segments = db.meeting_segments(id).map_err(db_err)?;
  let encoded = takes.iter().filter(|t| t.audio_state == audio_state::ENCODED);
  Ok(MeetingDetail {
    recording: nt.recording(id),
    busy: nt.busy(id),
    has_audio: encoded.clone().next().is_some(),
    audio_bytes: encoded.map(|t| t.audio_bytes).sum(),
    meeting,
    takes,
    segments,
  })
}

/// Edits to the transcript wait until recording and background work are done, so a clean pass
/// can never overwrite them half way.
fn editable(app: &AppHandle, id: &str) -> Result<(), String> {
  let nt = app.state::<Notetaker>();
  if nt.recording(id) || nt.busy(id) {
    return Err(WORKING.into());
  }
  Ok(())
}

/// The note a set of segments belongs to. All of them must be in the same note.
fn owner(db: &Db, ids: &[i64]) -> Result<String, String> {
  let mut meeting: Option<String> = None;
  for id in ids {
    let (m, _) = db
      .segment(*id)
      .map_err(db_err)?
      .ok_or("That part of the transcript no longer exists.")?;
    match &meeting {
      Some(seen) if *seen != m => return Err("Those lines belong to different notes.".into()),
      _ => meeting = Some(m),
    }
  }
  meeting.ok_or_else(|| "Nothing was selected.".into())
}

fn clean_name(name: &str) -> Result<String, String> {
  let name: String = name.split_whitespace().collect::<Vec<_>>().join(" ");
  if name.is_empty() {
    return Err("Type a name first.".into());
  }
  if name.chars().count() > MAX_NAME {
    return Err("That name is too long.".into());
  }
  Ok(name)
}

#[tauri::command]
pub async fn meetings_list(db: State<'_, Db>, query: Option<MeetingQuery>) -> Result<Vec<MeetingItem>, String> {
  db.meetings(&query.unwrap_or_default()).map_err(db_err)
}

#[tauri::command]
pub async fn meeting_get(app: AppHandle, id: String) -> Result<MeetingDetail, String> {
  detail(&app, &id)
}

#[tauri::command]
pub async fn meeting_live(nt: State<'_, Notetaker>) -> Result<Option<LiveInfo>, String> {
  Ok(nt.live())
}

/// Microphone and system-audio access for meetings. Everything is allowed outside macOS.
#[tauri::command]
pub async fn meeting_permissions() -> Result<super::permissions::Permissions, String> {
  Ok(super::permissions::current())
}

/// Shows the system prompt for `kind`, or System Settings when it was refused before.
#[tauri::command]
pub async fn meeting_fix_permission(kind: super::permissions::Kind) -> Result<(), String> {
  super::permissions::fix(kind);
  Ok(())
}

/// Starts a new note and opens the Notepad on it. The main window steps aside, as the Notepad
/// is the place to be during a meeting.
#[tauri::command]
pub async fn meeting_start(app: AppHandle) -> Result<String, String> {
  let id = service::start(&app, None).await?;
  window::show_notepad(&app, Some(&id), true, window::Focus::IfAppActive);
  if let Some(main) = app.get_webview_window("main") {
    let _ = main.hide();
  }
  Ok(id)
}

#[tauri::command]
pub async fn meeting_resume(app: AppHandle, id: String) -> Result<String, String> {
  service::start(&app, Some(id)).await
}

#[tauri::command]
pub async fn meeting_stop(app: AppHandle) -> Result<Option<String>, String> {
  service::stop(&app, None).await
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct MeetingPatch {
  title: Option<String>,
  notes: Option<String>,
  /// `Some(None)` takes the note out of its folder.
  #[serde(deserialize_with = "double_option")]
  folder_id: Option<Option<String>>,
}

fn double_option<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Option<String>>, D::Error> {
  Option::<String>::deserialize(d).map(Some)
}

#[tauri::command]
pub async fn meeting_update(app: AppHandle, db: State<'_, Db>, id: String, patch: MeetingPatch) -> Result<(), String> {
  db.meeting(&id).map_err(db_err)?.ok_or(GONE)?;
  if let Some(title) = &patch.title {
    let title: String = title.split_whitespace().collect::<Vec<_>>().join(" ");
    if title.chars().count() > MAX_TITLE {
      return Err("That title is too long.".into());
    }
    db.meeting_set_title(&id, &title, true).map_err(db_err)?;
  }
  if let Some(notes) = &patch.notes {
    if notes.len() > MAX_NOTES {
      return Err("These notes are too long to save.".into());
    }
    db.meeting_set_notes(&id, notes).map_err(db_err)?;
  }
  if let Some(folder) = &patch.folder_id {
    if let Some(folder) = folder {
      if !db.folder_exists(folder).map_err(db_err)? {
        return Err("That folder no longer exists.".into());
      }
    }
    db.meeting_set_folder(&id, folder.as_deref()).map_err(db_err)?;
  }
  changed(&app, Some(&id));
  Ok(())
}

/// Deletes a note, or only its recording when `audio_only` is set (the transcript stays).
#[tauri::command]
pub async fn meeting_delete(
  app: AppHandle,
  db: State<'_, Db>,
  nt: State<'_, Notetaker>,
  id: String,
  audio_only: Option<bool>,
) -> Result<(), String> {
  db.meeting(&id).map_err(db_err)?.ok_or(GONE)?;
  if audio_only.unwrap_or(false) {
    editable(&app, &id)?;
    nt.store()
      .remove(&id)
      .map_err(|_| "The recording could not be deleted.".to_string())?;
    db.meeting_audio_deleted(&id).map_err(db_err)?;
    changed(&app, Some(&id));
    return Ok(());
  }
  service::abandon(&app, &id).await;
  nt.cancel_job(&id).await;
  nt.stop_chat(&id);
  if let Err(e) = nt.store().remove(&id) {
    tracing::warn!(error = %e.kind(), "meeting files could not be removed");
    return Err("The recording could not be deleted, so the note was kept.".into());
  }
  db.meeting_delete(&id).map_err(db_err)?;
  tracing::info!(meeting = %id, "meeting deleted");
  changed(&app, None);
  Ok(())
}

/// Renames a speaker everywhere in the note.
#[tauri::command]
pub async fn meeting_rename_speaker(
  app: AppHandle,
  db: State<'_, Db>,
  id: String,
  speaker: String,
  name: String,
) -> Result<(), String> {
  let name = clean_name(&name)?;
  let mut speakers = db.meeting(&id).map_err(db_err)?.ok_or(GONE)?.speakers;
  if !speakers.contains_key(&speaker) {
    return Err("That speaker is not in this note.".into());
  }
  speakers.insert(speaker, name);
  db.meeting_set_speakers(&id, &speakers).map_err(db_err)?;
  changed(&app, Some(&id));
  Ok(())
}

/// Adds a named speaker to the note and returns its key.
#[tauri::command]
pub async fn meeting_add_speaker(
  app: AppHandle,
  db: State<'_, Db>,
  id: String,
  name: String,
) -> Result<String, String> {
  let name = clean_name(&name)?;
  let mut speakers = db.meeting(&id).map_err(db_err)?.ok_or(GONE)?.speakers;
  if let Some((key, _)) = speakers.iter().find(|(_, n)| n.eq_ignore_ascii_case(&name)) {
    return Ok(key.clone());
  }
  if speakers.len() >= 40 {
    return Err("This note already has the most speakers it can hold.".into());
  }
  let key = (1..)
    .map(|n| format!("s{n}"))
    .find(|k| !speakers.contains_key(k))
    .unwrap_or_default();
  speakers.insert(key.clone(), name);
  db.meeting_set_speakers(&id, &speakers).map_err(db_err)?;
  changed(&app, Some(&id));
  Ok(key)
}

/// Removes a speaker nobody is assigned to (never "You" or "Them").
#[tauri::command]
pub async fn meeting_remove_speaker(
  app: AppHandle,
  db: State<'_, Db>,
  id: String,
  speaker: String,
) -> Result<(), String> {
  if speaker == SPEAKER_ME || speaker == SPEAKER_THEM {
    return Err("This speaker cannot be removed.".into());
  }
  let mut speakers = db.meeting(&id).map_err(db_err)?.ok_or(GONE)?.speakers;
  let used = db
    .meeting_segments(&id)
    .map_err(db_err)?
    .iter()
    .any(|s| s.speaker == speaker);
  if used {
    return Err("Move this speaker's lines to someone else first.".into());
  }
  speakers.remove(&speaker);
  db.meeting_set_speakers(&id, &speakers).map_err(db_err)?;
  changed(&app, Some(&id));
  Ok(())
}

/// Replaces the text of one paragraph (a run of segments) with the user's version.
#[tauri::command]
pub async fn meeting_segments_edit(
  app: AppHandle,
  db: State<'_, Db>,
  ids: Vec<i64>,
  text: String,
) -> Result<(), String> {
  let id = owner(&db, &ids)?;
  editable(&app, &id)?;
  let text = text.trim();
  if text.is_empty() {
    return Err("The text cannot be empty. Delete the paragraph instead.".into());
  }
  if text.len() > MAX_SEGMENT {
    return Err("That paragraph is too long.".into());
  }
  if !db.segments_merge(&id, &ids, text).map_err(db_err)? {
    return Err("That part of the transcript no longer exists.".into());
  }
  changed(&app, Some(&id));
  Ok(())
}

/// Assigns a paragraph to another speaker of the note.
#[tauri::command]
pub async fn meeting_segments_speaker(
  app: AppHandle,
  db: State<'_, Db>,
  ids: Vec<i64>,
  speaker: String,
) -> Result<(), String> {
  let id = owner(&db, &ids)?;
  editable(&app, &id)?;
  let speakers = db.meeting(&id).map_err(db_err)?.ok_or(GONE)?.speakers;
  if !speakers.contains_key(&speaker) {
    return Err("That speaker is not in this note.".into());
  }
  for segment in &ids {
    db.segment_set_speaker(*segment, &speaker).map_err(db_err)?;
  }
  changed(&app, Some(&id));
  Ok(())
}

#[tauri::command]
pub async fn meeting_segments_delete(app: AppHandle, db: State<'_, Db>, ids: Vec<i64>) -> Result<(), String> {
  let id = owner(&db, &ids)?;
  editable(&app, &id)?;
  for segment in &ids {
    db.segment_delete(*segment).map_err(db_err)?;
  }
  changed(&app, Some(&id));
  Ok(())
}

/// A window of the recording as 16 kHz mono 16-bit samples, both channels mixed.
#[tauri::command]
pub async fn meeting_audio(
  app: AppHandle,
  id: String,
  start_ms: i64,
  len_ms: i64,
) -> Result<tauri::ipc::Response, String> {
  let pcm = tauri::async_runtime::spawn_blocking(move || {
    let db = app.state::<Db>();
    let nt = app.state::<Notetaker>();
    pipeline::mixed_audio(&db, nt.store(), &id, start_ms, len_ms)
  })
  .await
  .map_err(|_| "The recording could not be read.".to_string())?
  .map_err(|e| {
    tracing::warn!(error = %e, "meeting audio could not be read");
    "The recording could not be read.".to_string()
  })?;
  let bytes: Vec<u8> = pcm.iter().flat_map(|s| s.to_le_bytes()).collect();
  Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
pub async fn meeting_summarize(app: AppHandle, id: String) -> Result<(), String> {
  service::summarize(&app, &id).await
}

#[tauri::command]
pub async fn meeting_retranscribe(app: AppHandle, id: String) -> Result<(), String> {
  service::retranscribe(&app, &id).await
}

#[tauri::command]
pub async fn meeting_ask(
  app: AppHandle,
  meeting_id: Option<String>,
  question: String,
) -> Result<Vec<MessageRow>, String> {
  service::ask(&app, meeting_id, question).await
}

#[tauri::command]
pub async fn meeting_messages(db: State<'_, Db>, meeting_id: Option<String>) -> Result<Vec<MessageRow>, String> {
  db.messages(meeting_id.as_deref()).map_err(db_err)
}

#[tauri::command]
pub async fn meeting_chat_stop(nt: State<'_, Notetaker>, meeting_id: Option<String>) -> Result<bool, String> {
  Ok(nt.stop_chat(meeting_id.as_deref().unwrap_or(service::ALL_NOTES)))
}

#[tauri::command]
pub async fn meeting_chat_clear(
  app: AppHandle,
  db: State<'_, Db>,
  nt: State<'_, Notetaker>,
  meeting_id: Option<String>,
) -> Result<(), String> {
  if nt.stop_chat(meeting_id.as_deref().unwrap_or(service::ALL_NOTES)) {
    return Err("Wait for the current answer to stop, then clear the chat.".into());
  }
  db.messages_clear(meeting_id.as_deref()).map_err(db_err)?;
  changed(&app, meeting_id.as_deref());
  Ok(())
}

#[derive(Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum CopyKind {
  Markdown,
  Transcript,
  Summary,
  Notes,
  Message,
}

/// Copies part of a note to the clipboard. The text never passes through a WebView.
#[tauri::command]
pub async fn meeting_copy(
  app: AppHandle,
  db: State<'_, Db>,
  id: Option<String>,
  kind: CopyKind,
  message_id: Option<i64>,
) -> Result<(), String> {
  let text = if kind == CopyKind::Message {
    let wanted = message_id.ok_or("Nothing to copy.")?;
    db.messages(id.as_deref())
      .map_err(db_err)?
      .into_iter()
      .find(|m| m.id == wanted)
      .map(|m| m.content)
      .unwrap_or_default()
  } else {
    let id = id.ok_or(GONE)?;
    let m = Material::load(&db, &id).map_err(db_err)?.ok_or(GONE)?;
    match kind {
      CopyKind::Markdown => pipeline::markdown(&db, &m),
      CopyKind::Transcript => pipeline::transcript_text(&m.paras),
      CopyKind::Summary => m.meeting.summary.clone().unwrap_or_default(),
      CopyKind::Notes => m.meeting.notes.clone(),
      CopyKind::Message => String::new(),
    }
  };
  if text.trim().is_empty() {
    return Err("There is nothing to copy yet.".into());
  }
  app
    .clipboard()
    .write_text(text)
    .map_err(|_| "Could not copy to the clipboard.".to_string())
}

#[tauri::command]
pub async fn meeting_folders(db: State<'_, Db>) -> Result<Vec<FolderRow>, String> {
  db.folders().map_err(db_err)
}

#[tauri::command]
pub async fn meeting_folder_create(app: AppHandle, db: State<'_, Db>, name: String) -> Result<String, String> {
  let name = clean_name(&name)?;
  let folders = db.folders().map_err(db_err)?;
  if let Some(existing) = folders.iter().find(|f| f.name.eq_ignore_ascii_case(&name)) {
    return Ok(existing.id.clone());
  }
  if folders.len() >= 200 {
    return Err("There are too many folders. Delete one first.".into());
  }
  let id = uuid::Uuid::new_v4().to_string();
  db.folder_create(&id, &name).map_err(db_err)?;
  changed(&app, None);
  Ok(id)
}

#[tauri::command]
pub async fn meeting_folder_rename(app: AppHandle, db: State<'_, Db>, id: String, name: String) -> Result<(), String> {
  let name = clean_name(&name)?;
  let taken = db
    .folders()
    .map_err(db_err)?
    .iter()
    .any(|f| f.id != id && f.name.eq_ignore_ascii_case(&name));
  if taken {
    return Err("Another folder already has that name.".into());
  }
  if !db.folder_rename(&id, &name).map_err(db_err)? {
    return Err("That folder no longer exists.".into());
  }
  changed(&app, None);
  Ok(())
}

/// Deletes a folder. Its notes are kept and simply leave the folder.
#[tauri::command]
pub async fn meeting_folder_delete(app: AppHandle, db: State<'_, Db>, id: String) -> Result<(), String> {
  db.folder_delete(&id).map_err(db_err)?;
  changed(&app, None);
  Ok(())
}

#[derive(Serialize)]
pub struct MeetingStorage {
  /// Bytes of meeting recordings kept on this computer.
  pub audio_bytes: i64,
}

#[tauri::command]
pub async fn meeting_storage(db: State<'_, Db>) -> Result<MeetingStorage, String> {
  Ok(MeetingStorage {
    audio_bytes: db.meeting_audio_bytes_total().map_err(db_err)?,
  })
}

/// Opens the Notepad window, on a note when one is given. `redock` puts it back on the right
/// edge of the screen.
#[tauri::command]
pub async fn notepad_open(app: AppHandle, id: Option<String>, redock: Option<bool>) -> Result<(), String> {
  window::show_notepad(&app, id.as_deref(), redock.unwrap_or(false), window::Focus::Take);
  Ok(())
}

/// The note the Notepad should be showing (asked by the window once it has loaded).
#[tauri::command]
pub async fn notepad_target() -> Result<Option<String>, String> {
  Ok(window::target())
}

#[tauri::command]
pub async fn notepad_close(app: AppHandle) -> Result<(), String> {
  window::hide_notepad(&app);
  Ok(())
}

/// Brings the main window forward on the Notetaker page, on a note when one is given, or on
/// the Notetaker settings when `settings` is set.
#[tauri::command]
pub async fn notetaker_open_main(
  app: AppHandle,
  id: Option<String>,
  close_notepad: Option<bool>,
  settings: Option<bool>,
) -> Result<(), String> {
  if settings.unwrap_or(false) {
    window::show_settings(&app);
  } else {
    window::show_main(&app, id.as_deref());
  }
  if close_notepad.unwrap_or(false) {
    window::hide_notepad(&app);
  }
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn names_are_tidied_and_bounded() {
    assert_eq!(clean_name("  Rahim   Uddin \n").as_deref(), Ok("Rahim Uddin"));
    assert!(clean_name("   ").is_err());
    assert!(clean_name(&"x".repeat(61)).is_err());
    assert_eq!(clean_name(&"x".repeat(60)).map(|n| n.len()), Ok(60));
  }

  #[test]
  fn a_patch_tells_no_folder_from_no_change() {
    let untouched: MeetingPatch = serde_json::from_str(r#"{"title":"A"}"#).unwrap();
    assert!(untouched.folder_id.is_none() && untouched.notes.is_none());
    assert_eq!(untouched.title.as_deref(), Some("A"));
    let cleared: MeetingPatch = serde_json::from_str(r#"{"folder_id":null}"#).unwrap();
    assert_eq!(cleared.folder_id, Some(None));
    let moved: MeetingPatch = serde_json::from_str(r#"{"folder_id":"f1"}"#).unwrap();
    assert_eq!(moved.folder_id, Some(Some("f1".into())));
  }

  #[test]
  fn segments_must_share_one_note() {
    use crate::db::meetings::{NewMeeting, NewSegment, CHANNEL_MIC};
    let db = Db::open_in_memory().unwrap();
    let mut ids = Vec::new();
    for meeting in ["a", "b"] {
      db.meeting_create(&NewMeeting {
        id: meeting,
        stt_provider: "mock",
        stt_model: "m",
        language: "en",
      })
      .unwrap();
      let (take, _) = db.take_start(meeting).unwrap();
      for start in [0, 1_000] {
        let segment = NewSegment {
          take,
          channel: CHANNEL_MIC,
          start_ms: start,
          end_ms: start + 500,
          text: "words",
        };
        ids.push(db.segment_add_live(meeting, &segment).unwrap().id);
      }
    }
    assert_eq!(owner(&db, &ids[..2]).as_deref(), Ok("a"));
    assert!(owner(&db, &ids[1..3]).is_err());
    assert!(owner(&db, &[]).is_err());
    assert!(owner(&db, &[9_999]).is_err());

    // One paragraph becomes one edited segment over the same time.
    assert_eq!(db.segments_merge("a", &[ids[1], ids[0], ids[0]], "my words"), Ok(true));
    let rows = db.meeting_segments("a").unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].id, rows[0].start_ms, rows[0].end_ms), (ids[0], 0, 1_500));
    assert!(rows[0].edited && rows[0].text == "my words");
    assert_eq!(
      db.segments_merge("a", &[ids[2]], "x"),
      Ok(false),
      "another note's segment"
    );
    assert_eq!(db.meeting_segments("b").unwrap().len(), 2);
  }
}
