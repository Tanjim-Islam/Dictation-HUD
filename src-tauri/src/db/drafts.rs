//! Drafts keep an editable document and the recordings that contributed to it.
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

use super::{now_ms, versions::db_error, Db};

pub const MAX_DRAFT_CHARS: usize = 200_000;

#[derive(Debug, Clone, Serialize)]
pub struct Draft {
  pub id: String,
  pub created_at: i64,
  pub updated_at: i64,
  pub active: bool,
  pub revision: i64,
  pub text: String,
  pub recordings: i64,
}

fn map(r: &rusqlite::Row<'_>) -> rusqlite::Result<Draft> {
  Ok(Draft {
    id: r.get(0)?,
    created_at: r.get(1)?,
    updated_at: r.get(2)?,
    active: r.get(3)?,
    revision: r.get(4)?,
    text: r.get(5)?,
    recordings: r.get(6)?,
  })
}
const SELECT: &str = "SELECT id, created_at, updated_at, active, revision, text,
  (SELECT count(*) FROM draft_parts WHERE draft_id = drafts.id AND appended = 1) FROM drafts";

pub(super) fn attach(conn: &Connection, session: &str) -> rusqlite::Result<()> {
  conn.execute(
    "INSERT INTO draft_parts (session_id, draft_id) SELECT ?1, id FROM drafts WHERE active = 1",
    [session],
  )?;
  Ok(())
}

/// Exactly once, after the actor accepts processing. Cancelled processing never adds a chunk.
pub(super) fn append(conn: &Connection, session: &str, text: &str) -> rusqlite::Result<()> {
  let draft: Option<String> = conn
    .query_row(
      "SELECT draft_id FROM draft_parts WHERE session_id = ?1 AND appended = 0",
      [session],
      |r| r.get(0),
    )
    .optional()?;
  if let Some(id) = draft {
    let prefix: i64 = conn.query_row(
      "SELECT CASE WHEN trim(text) = '' THEN 0 ELSE length(text) + 2 END FROM drafts WHERE id = ?1",
      [&id],
      |r| r.get(0),
    )?;
    if prefix as usize + text.chars().count() > MAX_DRAFT_CHARS {
      return Err(rusqlite::Error::InvalidQuery);
    }
    conn.execute(
      "UPDATE drafts SET text = CASE WHEN trim(text) = '' THEN ?2 ELSE text || char(10) || char(10) || ?2 END,
      revision = revision + 1, updated_at = ?3 WHERE id = ?1",
      params![id, text, now_ms()],
    )?;
    conn.execute("UPDATE draft_parts SET appended = 1 WHERE session_id = ?1", [session])?;
  }
  Ok(())
}

fn idle(conn: &Connection) -> Result<(), String> {
  let running: bool = conn
    .query_row(
      "SELECT EXISTS(SELECT 1 FROM sessions WHERE status = 'in_progress')",
      [],
      |r| r.get(0),
    )
    .map_err(db_error)?;
  if running {
    Err("Pause the recording and wait for it to finish first.".into())
  } else {
    Ok(())
  }
}

impl Db {
  pub fn append_draft_session(&self, session: &str) -> rusqlite::Result<bool> {
    let conn = self.conn();
    let tx = conn.unchecked_transaction()?;
    let text: Option<String> = tx
      .query_row(
        "SELECT final_text FROM sessions WHERE id = ?1 AND status = 'in_progress'
      AND EXISTS(SELECT 1 FROM draft_parts WHERE session_id = ?1)",
        [session],
        |r| r.get(0),
      )
      .optional()?
      .flatten();
    let is_draft = text.is_some();
    if let Some(text) = text {
      append(&tx, session, &text)?;
    }
    tx.commit()?;
    Ok(is_draft)
  }
  /// Retry the original destination and clear the failure in the same transaction.
  pub fn recover_draft_delivery(&self, session: &str, text: &str) -> Result<bool, String> {
    let conn = self.conn();
    let tx = conn.unchecked_transaction().map_err(db_error)?;
    let attached: bool = tx
      .query_row(
        "SELECT EXISTS(SELECT 1 FROM draft_parts WHERE session_id = ?1)",
        [session],
        |r| r.get(0),
      )
      .map_err(db_error)?;
    if !attached {
      return Ok(false);
    }
    append(&tx, session, text).map_err(|e| match e {
      rusqlite::Error::InvalidQuery => {
        "The draft is full. Shorten it and try Recover again. Your transcript is saved in History.".to_owned()
      }
      other => db_error(other),
    })?;
    tx.execute(
      "UPDATE sessions SET delivery_status='draft', delivery_reason=NULL WHERE id=?1 AND delivery_status='failed'",
      [session],
    )
    .map_err(db_error)?;
    tx.commit().map_err(db_error)?;
    Ok(true)
  }

  pub fn drafts(&self) -> rusqlite::Result<Vec<Draft>> {
    let conn = self.conn();
    let mut q = conn.prepare(&format!("{SELECT} ORDER BY created_at DESC, rowid DESC"))?;
    let rows = q.query_map([], map)?;
    rows.collect()
  }

  pub fn draft(&self, id: &str) -> Result<Draft, String> {
    self
      .conn()
      .query_row(&format!("{SELECT} WHERE id = ?1"), [id], map)
      .optional()
      .map_err(db_error)?
      .ok_or_else(|| "This draft no longer exists.".into())
  }

  pub fn create_draft(&self) -> Result<Draft, String> {
    let id = uuid::Uuid::new_v4().to_string();
    {
      let conn = self.conn();
      let tx = conn.unchecked_transaction().map_err(db_error)?;
      idle(&tx)?;
      tx.execute("UPDATE drafts SET active = 0", []).map_err(db_error)?;
      tx.execute(
        "INSERT INTO drafts (id, created_at, updated_at) VALUES (?1, ?2, ?2)",
        params![id, now_ms()],
      )
      .map_err(db_error)?;
      tx.commit().map_err(db_error)?;
    }
    self.draft(&id)
  }

  pub fn set_draft_active(&self, id: &str, active: bool) -> Result<Draft, String> {
    {
      let conn = self.conn();
      let tx = conn.unchecked_transaction().map_err(db_error)?;
      idle(&tx)?;
      let exists: bool = tx
        .query_row("SELECT EXISTS(SELECT 1 FROM drafts WHERE id = ?1)", [id], |r| r.get(0))
        .map_err(db_error)?;
      if !exists {
        return Err("This draft no longer exists.".into());
      }
      if active {
        tx.execute("UPDATE drafts SET active = 0", []).map_err(db_error)?;
      }
      tx.execute(
        "UPDATE drafts SET active = ?2, updated_at = ?3 WHERE id = ?1",
        params![id, active, now_ms()],
      )
      .map_err(db_error)?;
      tx.commit().map_err(db_error)?;
    }
    self.draft(id)
  }

  pub fn edit_draft(&self, id: &str, revision: i64, text: &str) -> Result<Draft, String> {
    if text.chars().count() > MAX_DRAFT_CHARS {
      return Err("Keep drafts under 200,000 characters.".into());
    }
    {
      let conn = self.conn();
      idle(&conn)?;
      if conn
        .execute(
          "UPDATE drafts SET text = ?3, revision = revision + 1, updated_at = ?4 WHERE id = ?1 AND revision = ?2",
          params![id, revision, text, now_ms()],
        )
        .map_err(db_error)?
        == 0
      {
        return Err("The draft changed. Reload it before saving your edit.".into());
      }
    }
    self.draft(id)
  }

  pub fn draft_for_session(&self, session: &str) -> rusqlite::Result<Option<String>> {
    self
      .conn()
      .query_row(
        "SELECT draft_id FROM draft_parts WHERE session_id = ?1",
        [session],
        |r| r.get(0),
      )
      .optional()
  }

  pub fn delete_draft(&self, id: &str, revision: i64) -> Result<(), String> {
    let conn = self.conn();
    idle(&conn)?;
    // The foreign key removes draft_parts only. Each recording and transcript belongs to its session.
    let deleted = conn
      .execute(
        "DELETE FROM drafts WHERE id = ?1 AND revision = ?2",
        params![id, revision],
      )
      .map_err(db_error)?;
    if deleted == 0 {
      return Err("The draft changed or was already deleted. Review it before trying again.".into());
    }
    Ok(())
  }
}
