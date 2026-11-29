//! Immutable choices. Selecting a result never re-runs a provider or changes earlier text.
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::{history::TextUpdate, lexicon::clean_phrase, now_ms, Db};

#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextVariant {
  #[default]
  Final,
  BeforeAi,
  Raw,
}

#[derive(Debug, Clone, Serialize)]
pub struct Version {
  pub id: i64,
  pub attempt_id: Option<i64>,
  pub kind: String,
  pub created_at: i64,
  pub raw_text: String,
  pub formatted_text: String,
  pub final_text: String,
  pub refine_status: String,
  pub provider: Option<String>,
  pub model: Option<String>,
}

pub(super) fn insert(
  conn: &Connection,
  session: &str,
  attempt: Option<i64>,
  kind: &str,
  t: &TextUpdate<'_>,
  select: bool,
) -> rusqlite::Result<i64> {
  conn.execute(
    "INSERT INTO transcript_versions (session_id, attempt_id, kind, created_at, raw_text, formatted_text, final_text,
                                     refine_provider, refine_model, refine_status)
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
    params![
      session,
      attempt,
      kind,
      now_ms(),
      t.raw_text,
      t.formatted_text,
      t.final_text,
      t.refine_provider,
      t.refine_model,
      t.refine_status
    ],
  )?;
  let id = conn.last_insert_rowid();
  if select {
    select_in(conn, session, id)?;
  }
  Ok(id)
}

fn select_in(conn: &Connection, session: &str, id: i64) -> rusqlite::Result<bool> {
  Ok(
    conn.execute(
      "UPDATE sessions SET selected_version_id = ?2,
       (raw_text, formatted_text, final_text, refine_provider, refine_model, refine_status) =
       (SELECT raw_text, formatted_text, final_text, refine_provider, refine_model, refine_status
        FROM transcript_versions WHERE id = ?2 AND session_id = ?1)
     WHERE id = ?1 AND EXISTS (SELECT 1 FROM transcript_versions WHERE id = ?2 AND session_id = ?1)",
      params![session, id],
    )? > 0,
  )
}

impl Db {
  pub fn versions(&self, session: &str) -> rusqlite::Result<Vec<Version>> {
    let conn = self.conn();
    let mut q = conn.prepare(
      "SELECT v.id, v.attempt_id, v.kind, v.created_at, v.raw_text, v.formatted_text, v.final_text,
              v.refine_status, a.provider, a.model
       FROM transcript_versions v LEFT JOIN attempts a ON a.id = v.attempt_id WHERE v.session_id = ?1 ORDER BY v.id",
    )?;
    let rows = q.query_map([session], |r| {
      Ok(Version {
        id: r.get(0)?,
        attempt_id: r.get(1)?,
        kind: r.get(2)?,
        created_at: r.get(3)?,
        raw_text: r.get(4)?,
        formatted_text: r.get(5)?,
        final_text: r.get(6)?,
        refine_status: r.get(7)?,
        provider: r.get(8)?,
        model: r.get(9)?,
      })
    })?;
    rows.collect()
  }

  pub fn selected_version(&self, session: &str) -> rusqlite::Result<Option<i64>> {
    self.conn().query_row(
      "SELECT selected_version_id FROM sessions WHERE id = ?1",
      [session],
      |r| r.get(0),
    )
  }

  pub fn save_version(
    &self,
    session: &str,
    attempt: Option<i64>,
    kind: &str,
    t: &TextUpdate<'_>,
    select: bool,
  ) -> rusqlite::Result<i64> {
    let conn = self.conn();
    let tx = conn.unchecked_transaction()?;
    let id = insert(&tx, session, attempt, kind, t, select)?;
    if select {
      tx.execute(
        "UPDATE sessions SET word_count = ?2 WHERE id = ?1",
        params![session, t.final_text.split_whitespace().count() as i64],
      )?;
      super::drafts::append(&tx, session, t.final_text)?;
    }
    tx.commit()?;
    Ok(id)
  }

  pub fn choose_version(&self, session: &str, id: i64) -> Result<(), String> {
    let conn = self.conn();
    let tx = conn.unchecked_transaction().map_err(db_error)?;
    ensure_finished(&tx, session)?;
    if !select_in(&tx, session, id).map_err(db_error)? {
      return Err("That version no longer exists.".into());
    }
    let text: String = tx
      .query_row("SELECT final_text FROM sessions WHERE id = ?1", [session], |r| r.get(0))
      .map_err(db_error)?;
    tx.execute(
      "UPDATE sessions SET word_count = ?2 WHERE id = ?1",
      params![session, text.split_whitespace().count() as i64],
    )
    .map_err(db_error)?;
    super::drafts::append(&tx, session, &text).map_err(db_error)?;
    tx.commit().map_err(db_error)
  }

  pub fn history_text(&self, id: &str, variant: TextVariant) -> rusqlite::Result<Option<String>> {
    let column = match variant {
      TextVariant::Final => "COALESCE(final_text, formatted_text, raw_text)",
      TextVariant::BeforeAi => "COALESCE(formatted_text, raw_text)",
      TextVariant::Raw => "raw_text",
    };
    self
      .conn()
      .query_row(&format!("SELECT {column} FROM sessions WHERE id = ?1"), [id], |r| {
        r.get::<_, Option<String>>(0)
      })
      .optional()
      .map(Option::flatten)
  }

  pub fn last_text(&self, variant: TextVariant) -> rusqlite::Result<Option<String>> {
    let id: Option<String> = self
      .conn()
      .query_row(
        "SELECT id FROM sessions WHERE status = 'completed' AND length(trim(COALESCE(final_text, raw_text, ''))) > 0
       ORDER BY created_at DESC, rowid DESC LIMIT 1",
        [],
        |r| r.get(0),
      )
      .optional()?;
    match id {
      Some(id) => self.history_text(&id, variant),
      None => Ok(None),
    }
  }

  /// Both the correction and the new History version commit together, or neither does.
  pub fn fix_and_remember(&self, session: &str, expected: &str, heard: &str, replacement: &str) -> Result<(), String> {
    let heard = clean_phrase(heard, "Enter the word to fix.").map_err(|e| e.to_string())?;
    let phrase = clean_phrase(replacement, "Enter the correct spelling.").map_err(|e| e.to_string())?;
    if heard == phrase {
      return Err("Enter a different spelling.".into());
    }
    let conn = self.conn();
    let tx = conn.unchecked_transaction().map_err(db_error)?;
    ensure_finished(&tx, session)?;
    let (raw, formatted, text, attempt): (String, String, String, Option<i64>) = tx
      .query_row(
        "SELECT COALESCE(raw_text, ''), COALESCE(formatted_text, raw_text, ''), COALESCE(final_text, raw_text, ''),
              (SELECT attempt_id FROM transcript_versions WHERE id = selected_version_id) FROM sessions WHERE id = ?1",
        [session],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
      )
      .map_err(db_error)?;
    if text != expected {
      return Err("The transcript changed. Reopen the correction and try again.".into());
    }
    let matches = crate::textproc::matcher::find_all(&text, &heard);
    if matches.is_empty() {
      return Err("That word or phrase was not found in the transcript.".into());
    }
    let mut corrected = text;
    for (start, end) in matches.into_iter().rev() {
      corrected.replace_range(start..end, &phrase);
    }
    // Resolve by misheard phrase, including Unicode. Never silently discard another rule.
    let existing: Vec<(i64, String, Option<String>)> = {
      let mut q = tx
        .prepare("SELECT id, phrase, heard FROM dictionary")
        .map_err(db_error)?;
      let rows = q
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .map_err(db_error)?;
      rows.collect::<rusqlite::Result<_>>().map_err(db_error)?
    };
    let casing_only = heard.to_lowercase() == phrase.to_lowercase();
    let mut reused = None;
    for (id, p, h) in existing {
      let conflict = h.as_deref().is_some_and(|h| h.to_lowercase() == heard.to_lowercase())
        || (casing_only && h.is_none() && p.to_lowercase() == phrase.to_lowercase());
      if conflict {
        if p.to_lowercase() != phrase.to_lowercase() || reused.is_some() {
          return Err(
            "Dictionary already has a different correction for that phrase. Edit that entry in Dictionary first."
              .into(),
          );
        }
        reused = Some(id);
      }
    }
    let h = if casing_only { None } else { Some(heard.as_str()) };
    if let Some(id) = reused {
      tx.execute("UPDATE dictionary SET phrase = ?2, heard = ?3, status = 'active', source = 'manual', updated_at = ?4 WHERE id = ?1",
        params![id, phrase, h, now_ms()]).map_err(db_error)?;
    } else {
      tx.execute("INSERT INTO dictionary (phrase, heard, source, status, created_at, updated_at) VALUES (?1, ?2, 'manual', 'active', ?3, ?3)",
        params![phrase, h, now_ms()]).map_err(db_error)?;
    }
    insert(
      &tx,
      session,
      attempt,
      "correction",
      &TextUpdate {
        raw_text: &raw,
        formatted_text: &formatted,
        final_text: &corrected,
        refine_status: "edited",
        ..Default::default()
      },
      true,
    )
    .map_err(db_error)?;
    tx.execute(
      "UPDATE sessions SET word_count = ?2 WHERE id = ?1",
      params![session, corrected.split_whitespace().count() as i64],
    )
    .map_err(db_error)?;
    tx.commit().map_err(db_error)
  }
}

pub(super) fn db_error(_: rusqlite::Error) -> String {
  "Could not save the change. Please try again.".into()
}

pub(super) fn ensure_finished(conn: &Connection, id: &str) -> Result<(), String> {
  let status: Option<String> = conn
    .query_row("SELECT status FROM sessions WHERE id = ?1", [id], |r| r.get(0))
    .optional()
    .map_err(db_error)?;
  match status.as_deref() {
    None => Err("This transcript no longer exists.".into()),
    Some("in_progress") => Err("This dictation is still running.".into()),
    _ => Ok(()),
  }
}
