//! Notetaker storage: meetings, takes, transcript segments, folders, and chat messages.
//!
//! A meeting is recorded in takes (one per start or resume). The live text is pass 1; the clean
//! pass made from stored audio is pass 2. A take shows pass 2 once it is marked refined, so a
//! failed second pass never loses the live transcript.

use std::collections::BTreeMap;

use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

use super::{now_ms, Db};

pub mod status {
  pub const RECORDING: &str = "recording";
  pub const PROCESSING: &str = "processing";
  pub const COMPLETE: &str = "complete";
}

pub mod audio_state {
  pub const STAGING: &str = "staging";
  pub const ENCODED: &str = "encoded";
  pub const FAILED: &str = "failed";
  pub const DELETED: &str = "deleted";
}

pub mod summary_status {
  pub const NONE: &str = "none";
  pub const PENDING: &str = "pending";
  pub const READY: &str = "ready";
  pub const FAILED: &str = "failed";
  /// Too short for an automatic summary; the user can ask for one.
  pub const SKIPPED: &str = "skipped";
}

pub const SPEAKER_ME: &str = "me";
pub const SPEAKER_THEM: &str = "them";
pub const CHANNEL_MIC: &str = "mic";
pub const CHANNEL_SYSTEM: &str = "system";

/// Speaker id for a channel before anyone is renamed or reassigned.
pub fn channel_speaker(channel: &str) -> &'static str {
  if channel == CHANNEL_MIC {
    SPEAKER_ME
  } else {
    SPEAKER_THEM
  }
}

/// What the two channels are called until the user renames them.
pub const NAME_ME: &str = "You";
pub const NAME_THEM: &str = "Them";

pub fn default_speakers() -> BTreeMap<String, String> {
  BTreeMap::from([
    (SPEAKER_ME.to_string(), NAME_ME.to_string()),
    (SPEAKER_THEM.to_string(), NAME_THEM.to_string()),
  ])
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct MeetingRow {
  pub id: String,
  pub created_at: i64,
  pub updated_at: i64,
  pub title: String,
  /// `none`, `auto`, or `user`. An automatic title never replaces one the user typed.
  pub title_source: String,
  pub status: String,
  pub stage: Option<String>,
  pub progress: Option<f64>,
  pub failure: Option<String>,
  pub notes: String,
  pub summary: Option<String>,
  pub summary_status: String,
  pub recorded_ms: i64,
  pub stt_provider: String,
  pub stt_model: String,
  pub language: String,
  pub speakers: BTreeMap<String, String>,
  pub folder_id: Option<String>,
  pub audio_deleted_at: Option<i64>,
}

const MEETING_COLS: &str = "id, created_at, updated_at, title, title_source, status, stage, progress, failure, notes, \
   summary, summary_status, recorded_ms, stt_provider, stt_model, language, speakers, folder_id, audio_deleted_at";

fn map_meeting(r: &Row<'_>) -> rusqlite::Result<MeetingRow> {
  let speakers: String = r.get(16)?;
  let mut speakers: BTreeMap<String, String> = serde_json::from_str(&speakers).unwrap_or_default();
  for (id, name) in default_speakers() {
    speakers.entry(id).or_insert(name);
  }
  Ok(MeetingRow {
    id: r.get(0)?,
    created_at: r.get(1)?,
    updated_at: r.get(2)?,
    title: r.get(3)?,
    title_source: r.get(4)?,
    status: r.get(5)?,
    stage: r.get(6)?,
    progress: r.get(7)?,
    failure: r.get(8)?,
    notes: r.get(9)?,
    summary: r.get(10)?,
    summary_status: r.get(11)?,
    recorded_ms: r.get(12)?,
    stt_provider: r.get(13)?,
    stt_model: r.get(14)?,
    language: r.get(15)?,
    speakers,
    folder_id: r.get(17)?,
    audio_deleted_at: r.get(18)?,
  })
}

/// A row for the notes list: no transcript, a short preview of the summary.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct MeetingItem {
  pub id: String,
  pub created_at: i64,
  pub updated_at: i64,
  pub title: String,
  pub status: String,
  pub stage: Option<String>,
  pub progress: Option<f64>,
  pub failure: Option<String>,
  pub summary_status: String,
  pub recorded_ms: i64,
  pub folder_id: Option<String>,
  /// First paragraph of the summary as plain text.
  pub preview: Option<String>,
  pub has_audio: bool,
  pub audio_deleted_at: Option<i64>,
  pub segments: i64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct TakeRow {
  pub idx: i64,
  pub started_at: i64,
  /// Where this take starts on the meeting timeline.
  pub offset_ms: i64,
  pub duration_ms: i64,
  pub audio_state: String,
  pub audio_bytes: i64,
  pub refined: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SegmentRow {
  pub id: i64,
  pub take: i64,
  pub channel: String,
  pub speaker: String,
  /// Meeting timeline (recorded time, pauses excluded).
  pub start_ms: i64,
  pub end_ms: i64,
  pub text: String,
  pub edited: bool,
}

#[derive(Debug, Clone)]
pub struct NewSegment<'a> {
  pub take: i64,
  pub channel: &'a str,
  pub start_ms: i64,
  pub end_ms: i64,
  pub text: &'a str,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct FolderRow {
  pub id: String,
  pub name: String,
  pub created_at: i64,
  pub notes: i64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct MessageRow {
  pub id: i64,
  pub meeting_id: Option<String>,
  pub role: String,
  pub content: String,
  /// `ok`, `streaming`, `failed`, or `stopped`.
  pub status: String,
  pub model: Option<String>,
  pub created_at: i64,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct MeetingQuery {
  pub search: Option<String>,
  pub folder_id: Option<String>,
  pub before: Option<i64>,
  pub before_id: Option<String>,
  pub limit: Option<i64>,
}

pub struct NewMeeting<'a> {
  pub id: &'a str,
  pub stt_provider: &'a str,
  pub stt_model: &'a str,
  pub language: &'a str,
}

const MAX_PAGE: i64 = 200;

fn like_pattern(term: &str) -> String {
  let mut out = String::with_capacity(term.len() + 2);
  out.push('%');
  for c in term.chars() {
    if matches!(c, '%' | '_' | '\\') {
      out.push('\\');
    }
    out.push(c);
  }
  out.push('%');
  out
}

/// First paragraph of a Markdown summary as one plain line (for list previews).
pub fn summary_preview(summary: &str) -> Option<String> {
  let block = summary
    .split("\n\n")
    .map(str::trim)
    .find(|b| !b.is_empty() && !b.starts_with('#'))?;
  let mut out = String::new();
  for line in block.lines() {
    let line = line.trim().trim_start_matches(['-', '*', '•']).trim();
    if line.is_empty() || line.starts_with('#') {
      continue;
    }
    if !out.is_empty() {
      out.push(' ');
    }
    out.push_str(&line.replace("**", "").replace("__", "").replace('`', ""));
  }
  let out: String = out.chars().take(420).collect();
  (!out.trim().is_empty()).then(|| out.trim().to_string())
}

impl Db {
  pub fn meeting_create(&self, m: &NewMeeting<'_>) -> rusqlite::Result<()> {
    let now = now_ms();
    self.conn().execute(
      "INSERT INTO meetings (id, created_at, updated_at, status, stt_provider, stt_model, language, speakers)
       VALUES (?1, ?2, ?2, 'recording', ?3, ?4, ?5, ?6)",
      params![
        m.id,
        now,
        m.stt_provider,
        m.stt_model,
        m.language,
        serde_json::to_string(&default_speakers()).unwrap_or_else(|_| "{}".into())
      ],
    )?;
    Ok(())
  }

  pub fn meeting(&self, id: &str) -> rusqlite::Result<Option<MeetingRow>> {
    self
      .conn()
      .query_row(
        &format!("SELECT {MEETING_COLS} FROM meetings WHERE id = ?1"),
        [id],
        map_meeting,
      )
      .optional()
  }

  pub fn meetings(&self, q: &MeetingQuery) -> rusqlite::Result<Vec<MeetingItem>> {
    let mut sql = String::from(
      "SELECT m.id, m.created_at, m.updated_at, m.title, m.status, m.stage, m.progress, m.failure,
         m.summary_status, m.recorded_ms, m.folder_id, m.summary, m.audio_deleted_at,
         EXISTS(SELECT 1 FROM meeting_takes t WHERE t.meeting_id = m.id AND t.audio_state = 'encoded'),
         (SELECT count(*) FROM meeting_segments s WHERE s.meeting_id = m.id)
       FROM meetings m
       WHERE (m.created_at < ?1 OR (m.created_at = ?1 AND m.id < ?4))",
    );
    let search = q
      .search
      .as_deref()
      .map(str::trim)
      .filter(|t| !t.is_empty())
      .map(like_pattern);
    if search.is_some() {
      sql.push_str(
        " AND (m.title LIKE ?3 ESCAPE '\\' OR m.notes LIKE ?3 ESCAPE '\\' OR m.summary LIKE ?3 ESCAPE '\\'
           OR EXISTS(SELECT 1 FROM meeting_segments s WHERE s.meeting_id = m.id AND s.text LIKE ?3 ESCAPE '\\'))",
      );
    } else {
      sql.push_str(" AND ?3 IS NULL");
    }
    let folder = q.folder_id.as_deref().filter(|f| !f.is_empty());
    if folder.is_some() {
      sql.push_str(" AND m.folder_id = ?5");
    } else {
      sql.push_str(" AND ?5 IS NULL");
    }
    sql.push_str(" ORDER BY m.created_at DESC, m.id DESC LIMIT ?2");
    let conn = self.conn();
    let mut stmt = conn.prepare(&sql)?;
    let limit = q.limit.unwrap_or(60).clamp(1, MAX_PAGE);
    let before = q.before.unwrap_or(i64::MAX);
    let rows = stmt.query_map(params![before, limit, search, q.before_id, folder], |r| {
      let summary: Option<String> = r.get(11)?;
      Ok(MeetingItem {
        id: r.get(0)?,
        created_at: r.get(1)?,
        updated_at: r.get(2)?,
        title: r.get(3)?,
        status: r.get(4)?,
        stage: r.get(5)?,
        progress: r.get(6)?,
        failure: r.get(7)?,
        summary_status: r.get(8)?,
        recorded_ms: r.get(9)?,
        folder_id: r.get(10)?,
        preview: summary.as_deref().and_then(summary_preview),
        audio_deleted_at: r.get(12)?,
        has_audio: r.get(13)?,
        segments: r.get(14)?,
      })
    })?;
    rows.collect()
  }

  fn touch(&self, id: &str) -> rusqlite::Result<()> {
    self.conn().execute(
      "UPDATE meetings SET updated_at = ?2 WHERE id = ?1",
      params![id, now_ms()],
    )?;
    Ok(())
  }

  pub fn meeting_set_status(&self, id: &str, status: &str) -> rusqlite::Result<()> {
    self.conn().execute(
      "UPDATE meetings SET status = ?2, stage = NULL, progress = NULL, updated_at = ?3 WHERE id = ?1",
      params![id, status, now_ms()],
    )?;
    Ok(())
  }

  pub fn meeting_set_stage(&self, id: &str, stage: Option<&str>, progress: Option<f64>) -> rusqlite::Result<()> {
    self.conn().execute(
      "UPDATE meetings SET stage = ?2, progress = ?3 WHERE id = ?1",
      params![id, stage, progress],
    )?;
    Ok(())
  }

  pub fn meeting_set_failure(&self, id: &str, failure: Option<&str>) -> rusqlite::Result<()> {
    self
      .conn()
      .execute("UPDATE meetings SET failure = ?2 WHERE id = ?1", params![id, failure])?;
    Ok(())
  }

  /// Sets the title. An automatic title is ignored once the user has typed one.
  pub fn meeting_set_title(&self, id: &str, title: &str, by_user: bool) -> rusqlite::Result<bool> {
    let title = title.trim();
    let n = if by_user {
      self.conn().execute(
        "UPDATE meetings SET title = ?2, title_source = CASE WHEN ?2 = '' THEN 'none' ELSE 'user' END, updated_at = ?3
         WHERE id = ?1",
        params![id, title, now_ms()],
      )?
    } else {
      self.conn().execute(
        "UPDATE meetings SET title = ?2, title_source = 'auto', updated_at = ?3
         WHERE id = ?1 AND title_source != 'user' AND ?2 != ''",
        params![id, title, now_ms()],
      )?
    };
    Ok(n > 0)
  }

  pub fn meeting_set_notes(&self, id: &str, notes: &str) -> rusqlite::Result<()> {
    self.conn().execute(
      "UPDATE meetings SET notes = ?2, updated_at = ?3 WHERE id = ?1",
      params![id, notes, now_ms()],
    )?;
    Ok(())
  }

  pub fn meeting_set_folder(&self, id: &str, folder_id: Option<&str>) -> rusqlite::Result<()> {
    self.conn().execute(
      "UPDATE meetings SET folder_id = ?2, updated_at = ?3 WHERE id = ?1",
      params![id, folder_id, now_ms()],
    )?;
    Ok(())
  }

  pub fn meeting_set_summary(&self, id: &str, summary: Option<&str>, status: &str) -> rusqlite::Result<()> {
    match summary {
      Some(text) => self.conn().execute(
        "UPDATE meetings SET summary = ?2, summary_status = ?3, updated_at = ?4 WHERE id = ?1",
        params![id, text, status, now_ms()],
      )?,
      None => self.conn().execute(
        "UPDATE meetings SET summary_status = ?2 WHERE id = ?1",
        params![id, status],
      )?,
    };
    Ok(())
  }

  pub fn meeting_set_speakers(&self, id: &str, speakers: &BTreeMap<String, String>) -> rusqlite::Result<()> {
    self.conn().execute(
      "UPDATE meetings SET speakers = ?2, updated_at = ?3 WHERE id = ?1",
      params![
        id,
        serde_json::to_string(speakers).unwrap_or_else(|_| "{}".into()),
        now_ms()
      ],
    )?;
    Ok(())
  }

  /// The speech model a meeting was (re)transcribed with.
  pub fn meeting_set_stt(&self, id: &str, provider: &str, model: &str, language: &str) -> rusqlite::Result<()> {
    self.conn().execute(
      "UPDATE meetings SET stt_provider = ?2, stt_model = ?3, language = ?4, updated_at = ?5 WHERE id = ?1",
      params![id, provider, model, language, now_ms()],
    )?;
    Ok(())
  }

  /// A local date and time for display, such as `2026-12-10 14:05`.
  pub fn local_time(&self, ms: i64) -> String {
    self
      .conn()
      .query_row(
        "SELECT strftime('%Y-%m-%d %H:%M', ?1 / 1000, 'unixepoch', 'localtime')",
        [ms],
        |r| r.get::<_, Option<String>>(0),
      )
      .ok()
      .flatten()
      .unwrap_or_default()
  }

  pub fn meeting_delete(&self, id: &str) -> rusqlite::Result<bool> {
    Ok(self.conn().execute("DELETE FROM meetings WHERE id = ?1", [id])? > 0)
  }

  /// Meetings a crash or kill left recording or processing.
  pub fn meetings_unfinished(&self) -> rusqlite::Result<Vec<String>> {
    let conn = self.conn();
    let mut stmt = conn.prepare("SELECT id FROM meetings WHERE status != 'complete' ORDER BY created_at")?;
    let rows = stmt.query_map([], |r| r.get(0))?;
    rows.collect()
  }

  // Takes

  /// Adds the next take, starting where the recorded time ends. Returns `(idx, offset_ms)`.
  pub fn take_start(&self, meeting_id: &str) -> rusqlite::Result<(i64, i64)> {
    let conn = self.conn();
    let (idx, offset): (i64, i64) = conn.query_row(
      "SELECT COALESCE(MAX(idx) + 1, 0), COALESCE(MAX(offset_ms + duration_ms), 0) FROM meeting_takes WHERE meeting_id = ?1",
      [meeting_id],
      |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    conn.execute(
      "INSERT INTO meeting_takes (meeting_id, idx, started_at, offset_ms, audio_state) VALUES (?1, ?2, ?3, ?4, 'staging')",
      params![meeting_id, idx, now_ms(), offset],
    )?;
    conn.execute(
      "UPDATE meetings SET status = 'recording', stage = NULL, progress = NULL, failure = NULL, updated_at = ?2 WHERE id = ?1",
      params![meeting_id, now_ms()],
    )?;
    Ok((idx, offset))
  }

  /// Records a take's length and updates the meeting's recorded time.
  pub fn take_finish(&self, meeting_id: &str, idx: i64, duration_ms: i64) -> rusqlite::Result<()> {
    let conn = self.conn();
    conn.execute(
      "UPDATE meeting_takes SET duration_ms = ?3 WHERE meeting_id = ?1 AND idx = ?2",
      params![meeting_id, idx, duration_ms],
    )?;
    conn.execute(
      "UPDATE meetings SET recorded_ms = (SELECT COALESCE(SUM(duration_ms), 0) FROM meeting_takes WHERE meeting_id = ?1),
         updated_at = ?2 WHERE id = ?1",
      params![meeting_id, now_ms()],
    )?;
    Ok(())
  }

  pub fn take_set_audio(&self, meeting_id: &str, idx: i64, state: &str, bytes: i64) -> rusqlite::Result<()> {
    self.conn().execute(
      "UPDATE meeting_takes SET audio_state = ?3, audio_bytes = ?4 WHERE meeting_id = ?1 AND idx = ?2",
      params![meeting_id, idx, state, bytes],
    )?;
    Ok(())
  }

  /// Removes a take that recorded nothing, with its segments.
  pub fn take_discard(&self, meeting_id: &str, idx: i64) -> rusqlite::Result<()> {
    let conn = self.conn();
    conn.execute(
      "DELETE FROM meeting_segments WHERE meeting_id = ?1 AND take = ?2",
      params![meeting_id, idx],
    )?;
    conn.execute(
      "DELETE FROM meeting_takes WHERE meeting_id = ?1 AND idx = ?2",
      params![meeting_id, idx],
    )?;
    Ok(())
  }

  pub fn takes(&self, meeting_id: &str) -> rusqlite::Result<Vec<TakeRow>> {
    let conn = self.conn();
    let mut stmt = conn.prepare(
      "SELECT idx, started_at, offset_ms, duration_ms, audio_state, audio_bytes, refined
       FROM meeting_takes WHERE meeting_id = ?1 ORDER BY idx",
    )?;
    let rows = stmt.query_map([meeting_id], |r| {
      Ok(TakeRow {
        idx: r.get(0)?,
        started_at: r.get(1)?,
        offset_ms: r.get(2)?,
        duration_ms: r.get(3)?,
        audio_state: r.get(4)?,
        audio_bytes: r.get(5)?,
        refined: r.get(6)?,
      })
    })?;
    rows.collect()
  }

  /// Marks every take's audio deleted (the files are removed by the caller).
  pub fn meeting_audio_deleted(&self, meeting_id: &str) -> rusqlite::Result<()> {
    let conn = self.conn();
    conn.execute(
      "UPDATE meeting_takes SET audio_state = 'deleted', audio_bytes = 0 WHERE meeting_id = ?1",
      [meeting_id],
    )?;
    conn.execute(
      "UPDATE meetings SET audio_deleted_at = ?2, updated_at = ?2 WHERE id = ?1",
      params![meeting_id, now_ms()],
    )?;
    Ok(())
  }

  pub fn meeting_audio_bytes_total(&self) -> rusqlite::Result<i64> {
    self.conn().query_row(
      "SELECT COALESCE(SUM(audio_bytes), 0) FROM meeting_takes WHERE audio_state = 'encoded'",
      [],
      |r| r.get(0),
    )
  }

  // Segments

  /// Adds one live segment (pass 1). The speaker follows the channel.
  pub fn segment_add_live(&self, meeting_id: &str, s: &NewSegment<'_>) -> rusqlite::Result<SegmentRow> {
    let conn = self.conn();
    conn.execute(
      "INSERT INTO meeting_segments (meeting_id, pass, take, channel, speaker, start_ms, end_ms, text)
       VALUES (?1, 1, ?2, ?3, ?4, ?5, ?6, ?7)",
      params![
        meeting_id,
        s.take,
        s.channel,
        channel_speaker(s.channel),
        s.start_ms,
        s.end_ms,
        s.text
      ],
    )?;
    Ok(SegmentRow {
      id: conn.last_insert_rowid(),
      take: s.take,
      channel: s.channel.to_string(),
      speaker: channel_speaker(s.channel).to_string(),
      start_ms: s.start_ms,
      end_ms: s.end_ms,
      text: s.text.to_string(),
      edited: false,
    })
  }

  /// Replaces a take's clean pass in one transaction and makes it the visible one.
  pub fn segments_replace_refined(
    &self,
    meeting_id: &str,
    take: i64,
    segments: &[NewSegment<'_>],
  ) -> rusqlite::Result<()> {
    let conn = self.conn();
    let tx = conn.unchecked_transaction()?;
    tx.execute(
      "DELETE FROM meeting_segments WHERE meeting_id = ?1 AND take = ?2 AND pass = 2",
      params![meeting_id, take],
    )?;
    {
      let mut insert = tx.prepare(
        "INSERT INTO meeting_segments (meeting_id, pass, take, channel, speaker, start_ms, end_ms, text)
         VALUES (?1, 2, ?2, ?3, ?4, ?5, ?6, ?7)",
      )?;
      for s in segments {
        insert.execute(params![
          meeting_id,
          take,
          s.channel,
          channel_speaker(s.channel),
          s.start_ms,
          s.end_ms,
          s.text
        ])?;
      }
    }
    tx.execute(
      "UPDATE meeting_takes SET refined = 1 WHERE meeting_id = ?1 AND idx = ?2",
      params![meeting_id, take],
    )?;
    tx.commit()?;
    drop(conn);
    self.touch(meeting_id)
  }

  /// The transcript the user sees: per take, the clean pass when it exists, else the live one.
  pub fn meeting_segments(&self, meeting_id: &str) -> rusqlite::Result<Vec<SegmentRow>> {
    let conn = self.conn();
    let mut stmt = conn.prepare(
      "SELECT s.id, s.take, s.channel, s.speaker, s.start_ms, s.end_ms, s.text, s.edited
       FROM meeting_segments s JOIN meeting_takes t ON t.meeting_id = s.meeting_id AND t.idx = s.take
       WHERE s.meeting_id = ?1 AND s.pass = CASE WHEN t.refined = 1 THEN 2 ELSE 1 END
       ORDER BY s.start_ms, s.id",
    )?;
    let rows = stmt.query_map([meeting_id], map_segment)?;
    rows.collect()
  }

  pub fn segment(&self, id: i64) -> rusqlite::Result<Option<(String, SegmentRow)>> {
    self
      .conn()
      .query_row(
        "SELECT id, take, channel, speaker, start_ms, end_ms, text, edited, meeting_id FROM meeting_segments WHERE id = ?1",
        [id],
        |r| Ok((r.get::<_, String>(8)?, map_segment(r)?)),
      )
      .optional()
  }

  /// The user changed this take's live text or speakers, so a clean pass must not replace it.
  pub fn take_touched(&self, meeting_id: &str, take: i64) -> rusqlite::Result<bool> {
    self.conn().query_row(
      "SELECT EXISTS (SELECT 1 FROM meeting_segments WHERE meeting_id = ?1 AND take = ?2 AND pass = 1
         AND (edited = 1 OR speaker != CASE channel WHEN 'mic' THEN 'me' ELSE 'them' END))",
      params![meeting_id, take],
      |r| r.get(0),
    )
  }

  /// Total characters of a take's text in one pass (to compare the live and clean passes).
  pub fn segment_chars(&self, meeting_id: &str, take: i64, pass: i64) -> rusqlite::Result<i64> {
    self.conn().query_row(
      "SELECT COALESCE(SUM(length(text)), 0) FROM meeting_segments WHERE meeting_id = ?1 AND take = ?2 AND pass = ?3",
      params![meeting_id, take, pass],
      |r| r.get(0),
    )
  }

  pub fn segment_set_text(&self, id: i64, text: &str) -> rusqlite::Result<bool> {
    Ok(
      self.conn().execute(
        "UPDATE meeting_segments SET text = ?2, edited = 1 WHERE id = ?1",
        params![id, text],
      )? > 0,
    )
  }

  /// Replaces a run of segments (one paragraph on screen) with a single edited segment that
  /// covers the same time. Returns `false` when the segments are not all in `meeting_id`.
  pub fn segments_merge(&self, meeting_id: &str, ids: &[i64], text: &str) -> rusqlite::Result<bool> {
    let conn = self.conn();
    let tx = conn.unchecked_transaction()?;
    let mut rows: Vec<(i64, i64, i64)> = Vec::with_capacity(ids.len());
    for id in ids {
      let row = tx
        .query_row(
          "SELECT id, start_ms, end_ms FROM meeting_segments WHERE id = ?1 AND meeting_id = ?2",
          params![id, meeting_id],
          |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
      match row {
        Some(row) => rows.push(row),
        None => return Ok(false),
      }
    }
    rows.sort_by_key(|r| (r.1, r.0));
    rows.dedup_by_key(|r| r.0);
    let Some(&(keep, _, _)) = rows.first() else {
      return Ok(false);
    };
    let end = rows.iter().map(|r| r.2).max().unwrap_or(0);
    tx.execute(
      "UPDATE meeting_segments SET text = ?2, end_ms = ?3, edited = 1 WHERE id = ?1",
      params![keep, text, end],
    )?;
    for (id, _, _) in rows.iter().skip(1) {
      tx.execute("DELETE FROM meeting_segments WHERE id = ?1", [id])?;
    }
    tx.commit()?;
    drop(conn);
    self.touch(meeting_id)?;
    Ok(true)
  }

  pub fn segment_set_speaker(&self, id: i64, speaker: &str) -> rusqlite::Result<bool> {
    Ok(
      self.conn().execute(
        "UPDATE meeting_segments SET speaker = ?2 WHERE id = ?1",
        params![id, speaker],
      )? > 0,
    )
  }

  pub fn segment_delete(&self, id: i64) -> rusqlite::Result<bool> {
    Ok(
      self
        .conn()
        .execute("DELETE FROM meeting_segments WHERE id = ?1", [id])?
        > 0,
    )
  }

  // Folders

  pub fn folders(&self) -> rusqlite::Result<Vec<FolderRow>> {
    let conn = self.conn();
    let mut stmt = conn.prepare(
      "SELECT f.id, f.name, f.created_at, (SELECT count(*) FROM meetings m WHERE m.folder_id = f.id)
       FROM meeting_folders f ORDER BY f.name COLLATE NOCASE",
    )?;
    let rows = stmt.query_map([], |r| {
      Ok(FolderRow {
        id: r.get(0)?,
        name: r.get(1)?,
        created_at: r.get(2)?,
        notes: r.get(3)?,
      })
    })?;
    rows.collect()
  }

  pub fn folder_create(&self, id: &str, name: &str) -> rusqlite::Result<()> {
    self.conn().execute(
      "INSERT INTO meeting_folders (id, name, created_at) VALUES (?1, ?2, ?3)",
      params![id, name, now_ms()],
    )?;
    Ok(())
  }

  pub fn folder_rename(&self, id: &str, name: &str) -> rusqlite::Result<bool> {
    Ok(
      self
        .conn()
        .execute("UPDATE meeting_folders SET name = ?2 WHERE id = ?1", params![id, name])?
        > 0,
    )
  }

  /// Deletes a folder. Its notes stay and simply leave the folder.
  pub fn folder_delete(&self, id: &str) -> rusqlite::Result<bool> {
    Ok(self.conn().execute("DELETE FROM meeting_folders WHERE id = ?1", [id])? > 0)
  }

  pub fn folder_exists(&self, id: &str) -> rusqlite::Result<bool> {
    self.conn().query_row(
      "SELECT EXISTS(SELECT 1 FROM meeting_folders WHERE id = ?1)",
      [id],
      |r| r.get(0),
    )
  }

  // Chat

  /// Messages of one note's chat, or of the all-notes chat when `meeting_id` is `None`.
  pub fn messages(&self, meeting_id: Option<&str>) -> rusqlite::Result<Vec<MessageRow>> {
    let conn = self.conn();
    let mut stmt = conn.prepare(
      "SELECT id, meeting_id, role, content, status, model, created_at FROM meeting_messages
       WHERE meeting_id IS ?1 ORDER BY id",
    )?;
    let rows = stmt.query_map([meeting_id], map_message)?;
    rows.collect()
  }

  pub fn message_add(
    &self,
    meeting_id: Option<&str>,
    role: &str,
    content: &str,
    status: &str,
    model: Option<&str>,
  ) -> rusqlite::Result<MessageRow> {
    let conn = self.conn();
    let now = now_ms();
    conn.execute(
      "INSERT INTO meeting_messages (meeting_id, role, content, status, model, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
      params![meeting_id, role, content, status, model, now],
    )?;
    Ok(MessageRow {
      id: conn.last_insert_rowid(),
      meeting_id: meeting_id.map(str::to_string),
      role: role.to_string(),
      content: content.to_string(),
      status: status.to_string(),
      model: model.map(str::to_string),
      created_at: now,
    })
  }

  pub fn message_finish(&self, id: i64, content: &str, status: &str) -> rusqlite::Result<()> {
    self.conn().execute(
      "UPDATE meeting_messages SET content = ?2, status = ?3 WHERE id = ?1",
      params![id, content, status],
    )?;
    Ok(())
  }

  pub fn messages_clear(&self, meeting_id: Option<&str>) -> rusqlite::Result<usize> {
    self
      .conn()
      .execute("DELETE FROM meeting_messages WHERE meeting_id IS ?1", [meeting_id])
  }

  /// Answers a crash left streaming can never finish.
  pub fn messages_reconcile(&self) -> rusqlite::Result<usize> {
    self.conn().execute(
      "UPDATE meeting_messages SET status = 'stopped' WHERE status = 'streaming'",
      [],
    )
  }
}

fn map_segment(r: &Row<'_>) -> rusqlite::Result<SegmentRow> {
  Ok(SegmentRow {
    id: r.get(0)?,
    take: r.get(1)?,
    channel: r.get(2)?,
    speaker: r.get(3)?,
    start_ms: r.get(4)?,
    end_ms: r.get(5)?,
    text: r.get(6)?,
    edited: r.get(7)?,
  })
}

fn map_message(r: &Row<'_>) -> rusqlite::Result<MessageRow> {
  Ok(MessageRow {
    id: r.get(0)?,
    meeting_id: r.get(1)?,
    role: r.get(2)?,
    content: r.get(3)?,
    status: r.get(4)?,
    model: r.get(5)?,
    created_at: r.get(6)?,
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn touched_takes_and_speech_model_and_local_time() {
    let db = db_with("m");
    let (take, _) = db.take_start("m").unwrap();
    let seg = db
      .segment_add_live(
        "m",
        &NewSegment {
          take,
          channel: CHANNEL_SYSTEM,
          start_ms: 0,
          end_ms: 900,
          text: "hello",
        },
      )
      .unwrap();
    assert!(!db.take_touched("m", take).unwrap());
    db.segment_set_speaker(seg.id, "s3").unwrap();
    assert!(db.take_touched("m", take).unwrap(), "a reassigned speaker counts");
    db.segment_set_speaker(seg.id, SPEAKER_THEM).unwrap();
    assert!(!db.take_touched("m", take).unwrap());
    db.segment_set_text(seg.id, "hello!").unwrap();
    assert!(db.take_touched("m", take).unwrap(), "an edit counts");
    db.meeting_set_stt("m", "local", "whisper-turbo", "bn").unwrap();
    let m = db.meeting("m").unwrap().unwrap();
    assert_eq!(
      (m.stt_provider.as_str(), m.stt_model.as_str(), m.language.as_str()),
      ("local", "whisper-turbo", "bn")
    );
    let shown = db.local_time(1_797_000_000_000);
    assert_eq!(shown.len(), 16, "{shown}");
    assert!(shown.starts_with("2026-12-"), "{shown}");
  }

  fn db_with(id: &str) -> Db {
    let db = Db::open_in_memory().unwrap();
    db.meeting_create(&NewMeeting {
      id,
      stt_provider: "deepgram",
      stt_model: "nova-3",
      language: "multi",
    })
    .unwrap();
    db
  }

  fn seg<'a>(take: i64, channel: &'a str, start: i64, text: &'a str) -> NewSegment<'a> {
    NewSegment {
      take,
      channel,
      start_ms: start,
      end_ms: start + 1_000,
      text,
    }
  }

  #[test]
  fn new_meeting_has_default_speakers_and_is_recording() {
    let db = db_with("m");
    let m = db.meeting("m").unwrap().unwrap();
    assert_eq!(m.status, status::RECORDING);
    assert_eq!(m.speakers[SPEAKER_ME], "You");
    assert_eq!(m.speakers[SPEAKER_THEM], "Them");
    assert_eq!(m.title_source, "none");
    assert!(db.meeting("missing").unwrap().is_none());
  }

  #[test]
  fn takes_continue_the_timeline_and_sum_recorded_time() {
    let db = db_with("m");
    assert_eq!(db.take_start("m").unwrap(), (0, 0));
    db.take_finish("m", 0, 12_000).unwrap();
    assert_eq!(
      db.take_start("m").unwrap(),
      (1, 12_000),
      "a resume starts where the audio ends"
    );
    db.take_finish("m", 1, 3_000).unwrap();
    assert_eq!(db.meeting("m").unwrap().unwrap().recorded_ms, 15_000);
    let takes = db.takes("m").unwrap();
    assert_eq!(takes.len(), 2);
    assert_eq!(takes[1].offset_ms, 12_000);
    assert_eq!(takes[0].audio_state, audio_state::STAGING);
  }

  #[test]
  fn an_empty_take_is_discarded_with_its_segments() {
    let db = db_with("m");
    db.take_start("m").unwrap();
    db.take_finish("m", 0, 5_000).unwrap();
    db.take_start("m").unwrap();
    db.segment_add_live("m", &seg(1, CHANNEL_MIC, 5_000, "noise")).unwrap();
    db.take_discard("m", 1).unwrap();
    assert_eq!(db.takes("m").unwrap().len(), 1);
    assert!(db.meeting_segments("m").unwrap().is_empty());
    assert_eq!(
      db.take_start("m").unwrap(),
      (1, 5_000),
      "the index and offset are reused"
    );
  }

  #[test]
  fn clean_pass_replaces_live_text_only_for_its_take() {
    let db = db_with("m");
    db.take_start("m").unwrap();
    db.segment_add_live("m", &seg(0, CHANNEL_MIC, 0, "live one")).unwrap();
    db.segment_add_live("m", &seg(0, CHANNEL_SYSTEM, 500, "live two"))
      .unwrap();
    db.take_finish("m", 0, 4_000).unwrap();
    db.take_start("m").unwrap();
    db.segment_add_live("m", &seg(1, CHANNEL_SYSTEM, 4_200, "second take live"))
      .unwrap();

    db.segments_replace_refined(
      "m",
      0,
      &[
        seg(0, CHANNEL_MIC, 0, "Clean one."),
        seg(0, CHANNEL_SYSTEM, 600, "Clean two."),
      ],
    )
    .unwrap();
    let texts: Vec<_> = db.meeting_segments("m").unwrap().into_iter().map(|s| s.text).collect();
    assert_eq!(texts, ["Clean one.", "Clean two.", "second take live"]);
    assert_eq!(db.segment_chars("m", 0, 1).unwrap(), 16, "the live pass is kept");
    assert!(db.takes("m").unwrap()[0].refined);
    assert!(!db.takes("m").unwrap()[1].refined);

    // Running the clean pass again replaces it instead of adding to it.
    db.segments_replace_refined("m", 0, &[seg(0, CHANNEL_MIC, 0, "Again.")])
      .unwrap();
    assert_eq!(db.meeting_segments("m").unwrap().len(), 2);
  }

  #[test]
  fn segments_follow_channel_speakers_and_can_be_edited_reassigned_deleted() {
    let db = db_with("m");
    db.take_start("m").unwrap();
    let you = db.segment_add_live("m", &seg(0, CHANNEL_MIC, 0, "hello")).unwrap();
    let them = db.segment_add_live("m", &seg(0, CHANNEL_SYSTEM, 100, "hi")).unwrap();
    assert_eq!((you.speaker.as_str(), them.speaker.as_str()), ("me", "them"));
    assert!(db.segment_set_text(you.id, "Hello.").unwrap());
    assert!(db.segment_set_speaker(them.id, "s1").unwrap());
    let (meeting, row) = db.segment(them.id).unwrap().unwrap();
    assert_eq!((meeting.as_str(), row.speaker.as_str()), ("m", "s1"));
    let all = db.meeting_segments("m").unwrap();
    assert!(all[0].edited && all[0].text == "Hello.");
    assert!(db.segment_delete(you.id).unwrap());
    assert!(!db.segment_delete(you.id).unwrap());
    assert_eq!(db.meeting_segments("m").unwrap().len(), 1);
  }

  #[test]
  fn titles_from_the_user_are_never_replaced_automatically() {
    let db = db_with("m");
    assert!(db.meeting_set_title("m", "Auto title", false).unwrap());
    assert_eq!(db.meeting("m").unwrap().unwrap().title_source, "auto");
    assert!(db.meeting_set_title("m", "  Mine  ", true).unwrap());
    assert!(!db.meeting_set_title("m", "Another auto", false).unwrap());
    let m = db.meeting("m").unwrap().unwrap();
    assert_eq!((m.title.as_str(), m.title_source.as_str()), ("Mine", "user"));
    // Clearing the title lets the next automatic title in.
    db.meeting_set_title("m", "", true).unwrap();
    assert!(db.meeting_set_title("m", "Auto again", false).unwrap());
    assert!(
      !db.meeting_set_title("m", "  ", false).unwrap(),
      "an empty automatic title is ignored"
    );
  }

  #[test]
  fn list_searches_title_notes_summary_and_transcript_literally() {
    let db = db_with("a");
    db.take_start("a").unwrap();
    db.segment_add_live("a", &seg(0, CHANNEL_SYSTEM, 0, "the budget is 50% done"))
      .unwrap();
    db.meeting_create(&NewMeeting {
      id: "b",
      stt_provider: "local",
      stt_model: "whisper",
      language: "en",
    })
    .unwrap();
    db.meeting_set_title("b", "Design review", true).unwrap();
    db.meeting_set_summary(
      "b",
      Some("We agreed on the layout.\n\n### Next\n- ship"),
      summary_status::READY,
    )
    .unwrap();
    let find = |term: &str| -> Vec<String> {
      db.meetings(&MeetingQuery {
        search: Some(term.into()),
        ..Default::default()
      })
      .unwrap()
      .into_iter()
      .map(|m| m.id)
      .collect()
    };
    assert_eq!(find("budget"), ["a"]);
    assert_eq!(find("50%"), ["a"]);
    assert!(find("5_%").is_empty(), "wildcards are matched literally");
    assert_eq!(find("design"), ["b"]);
    assert_eq!(find("layout"), ["b"]);
    assert_eq!(find("   ").len(), 2, "a blank search lists everything");
    let b = &db.meetings(&MeetingQuery::default()).unwrap();
    let b = b.iter().find(|m| m.id == "b").unwrap();
    assert_eq!(b.preview.as_deref(), Some("We agreed on the layout."));
    assert!(!b.has_audio);
  }

  #[test]
  fn list_pages_by_time_and_filters_by_folder() {
    let db = Db::open_in_memory().unwrap();
    for (i, id) in ["a", "b", "c"].iter().enumerate() {
      db.meeting_create(&NewMeeting {
        id,
        stt_provider: "p",
        stt_model: "m",
        language: "en",
      })
      .unwrap();
      db.conn()
        .execute(
          "UPDATE meetings SET created_at = ?2 WHERE id = ?1",
          params![id, 1_000 + i as i64],
        )
        .unwrap();
    }
    let first = db
      .meetings(&MeetingQuery {
        limit: Some(2),
        ..Default::default()
      })
      .unwrap();
    assert_eq!(first.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["c", "b"]);
    let next = db
      .meetings(&MeetingQuery {
        limit: Some(2),
        before: Some(first[1].created_at),
        before_id: Some(first[1].id.clone()),
        ..Default::default()
      })
      .unwrap();
    assert_eq!(next.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["a"]);

    db.folder_create("f", "Clients").unwrap();
    db.meeting_set_folder("b", Some("f")).unwrap();
    let in_folder = db
      .meetings(&MeetingQuery {
        folder_id: Some("f".into()),
        ..Default::default()
      })
      .unwrap();
    assert_eq!(in_folder.len(), 1);
    assert_eq!(db.folders().unwrap()[0].notes, 1);
    // Deleting the folder keeps the note.
    assert!(db.folder_delete("f").unwrap());
    assert!(db.meeting("b").unwrap().unwrap().folder_id.is_none());
  }

  #[test]
  fn deleting_a_meeting_removes_takes_segments_and_its_chat_only() {
    let db = db_with("m");
    db.take_start("m").unwrap();
    db.segment_add_live("m", &seg(0, CHANNEL_MIC, 0, "x")).unwrap();
    db.message_add(Some("m"), "user", "q", "ok", None).unwrap();
    db.message_add(None, "user", "all notes question", "ok", None).unwrap();
    assert!(db.meeting_delete("m").unwrap());
    let count = |table: &str| -> i64 {
      db.conn()
        .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
    };
    assert_eq!(count("meeting_takes"), 0);
    assert_eq!(count("meeting_segments"), 0);
    assert_eq!(count("meeting_messages"), 1, "the all-notes chat is separate");
    assert_eq!(db.messages(None).unwrap().len(), 1);
  }

  #[test]
  fn chat_threads_are_separate_and_streaming_answers_are_reconciled() {
    let db = db_with("m");
    db.message_add(Some("m"), "user", "what did I miss?", "ok", None)
      .unwrap();
    let answer = db
      .message_add(Some("m"), "assistant", "", "streaming", Some("model-x"))
      .unwrap();
    assert_eq!(db.messages(Some("m")).unwrap().len(), 2);
    assert!(db.messages(None).unwrap().is_empty());
    assert_eq!(db.messages_reconcile().unwrap(), 1);
    assert_eq!(db.messages(Some("m")).unwrap()[1].status, "stopped");
    db.message_finish(answer.id, "You missed the intro.", "ok").unwrap();
    assert_eq!(db.messages(Some("m")).unwrap()[1].content, "You missed the intro.");
    assert_eq!(db.messages_clear(Some("m")).unwrap(), 2);
  }

  #[test]
  fn audio_deletion_is_recorded_with_a_date() {
    let db = db_with("m");
    db.take_start("m").unwrap();
    db.take_set_audio("m", 0, audio_state::ENCODED, 4_096).unwrap();
    assert_eq!(db.meeting_audio_bytes_total().unwrap(), 4_096);
    assert!(db.meetings(&MeetingQuery::default()).unwrap()[0].has_audio);
    db.meeting_audio_deleted("m").unwrap();
    let m = db.meeting("m").unwrap().unwrap();
    assert!(m.audio_deleted_at.is_some());
    assert_eq!(db.meeting_audio_bytes_total().unwrap(), 0);
    assert!(!db.meetings(&MeetingQuery::default()).unwrap()[0].has_audio);
  }

  #[test]
  fn summary_preview_is_the_first_plain_paragraph() {
    assert_eq!(
      summary_preview("## Overview\n\nThe team **agreed** on `v2`.\nShip Friday.\n\n### Next\n- a").as_deref(),
      Some("The team agreed on v2. Ship Friday.")
    );
    assert_eq!(
      summary_preview("- first point\n- second point").as_deref(),
      Some("first point second point")
    );
    assert!(summary_preview("### Only a heading").is_none());
    assert!(summary_preview("").is_none());
  }

  #[test]
  fn unfinished_meetings_are_listed_for_recovery() {
    let db = db_with("m");
    assert_eq!(db.meetings_unfinished().unwrap(), ["m"]);
    db.meeting_set_status("m", status::COMPLETE).unwrap();
    assert!(db.meetings_unfinished().unwrap().is_empty());
  }
}
