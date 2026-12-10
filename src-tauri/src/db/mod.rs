//! Local SQLite store, owned by Rust. The WebView never sees SQL; it calls typed commands.
//!
//! One connection behind a mutex: writes are small (a handful per dictation) and never happen
//! inside audio callbacks. Schema changes are ordered migrations tracked by `user_version`.

pub mod audio;
pub mod drafts;
pub mod history;
pub mod insights;
pub mod lexicon;
pub mod meetings;
pub mod sessions;
pub mod versions;

use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use rusqlite::Connection;

const MIGRATIONS: &[&str] = &[
  // v1: session spine.
  r#"
  CREATE TABLE sessions (
    id              TEXT PRIMARY KEY,
    created_at      INTEGER NOT NULL,
    ended_at        INTEGER,
    trigger         TEXT NOT NULL,
    status          TEXT NOT NULL,
    failure         TEXT,
    provider        TEXT NOT NULL,
    model           TEXT NOT NULL,
    language        TEXT NOT NULL,
    raw_text        TEXT,
    formatted_text  TEXT,
    final_text      TEXT,
    refine_provider TEXT,
    refine_model    TEXT,
    refine_status   TEXT,
    delivery_status TEXT,
    target_app      TEXT,
    target_title    TEXT,
    target_process  TEXT,
    duration_ms     INTEGER,
    word_count      INTEGER,
    retry_of        TEXT REFERENCES sessions(id) ON DELETE SET NULL
  );
  CREATE INDEX sessions_created ON sessions(created_at DESC);
  CREATE INDEX sessions_status ON sessions(status);

  CREATE TABLE attempts (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id   TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    kind         TEXT NOT NULL,
    provider     TEXT NOT NULL,
    model        TEXT NOT NULL,
    language     TEXT NOT NULL,
    started_at   INTEGER NOT NULL,
    ended_at     INTEGER,
    status       TEXT NOT NULL,
    error        TEXT,
    text         TEXT
  );
  CREATE INDEX attempts_session ON attempts(session_id);

  CREATE TABLE segments (
    attempt_id INTEGER NOT NULL REFERENCES attempts(id) ON DELETE CASCADE,
    seq        INTEGER NOT NULL,
    text       TEXT NOT NULL,
    PRIMARY KEY (attempt_id, seq)
  );
  "#,
  // v2: local audio for each session (staging while recording, Ogg Opus after).
  r#"
  CREATE TABLE audio (
    session_id  TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,
    state       TEXT NOT NULL,
    path        TEXT NOT NULL,
    bytes       INTEGER,
    duration_ms INTEGER,
    codec       TEXT,
    error       TEXT,
    created_at  INTEGER NOT NULL,
    encoded_at  INTEGER
  );
  CREATE INDEX audio_state ON audio(state);
  "#,
  // v3: why delivery copied instead of pasting.
  r#"
  ALTER TABLE sessions ADD COLUMN delivery_reason TEXT;
  "#,
  // v4: retry lineage between attempts; what a recovered session was before recovery.
  r#"
  ALTER TABLE attempts ADD COLUMN parent_id INTEGER REFERENCES attempts(id) ON DELETE SET NULL;
  ALTER TABLE sessions ADD COLUMN recovered_from TEXT;
  "#,
  // v5: personal dictionary (vocabulary and corrections) and snippets.
  r#"
  CREATE TABLE dictionary (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    phrase     TEXT NOT NULL,
    heard      TEXT,
    source     TEXT NOT NULL DEFAULT 'manual',
    status     TEXT NOT NULL DEFAULT 'active',
    uses       INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
  );
  CREATE UNIQUE INDEX dictionary_unique ON dictionary(lower(phrase), lower(COALESCE(heard, '')));

  CREATE TABLE snippets (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    trigger    TEXT NOT NULL,
    expansion  TEXT NOT NULL,
    uses       INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
  );
  CREATE UNIQUE INDEX snippets_trigger ON snippets(lower(trigger));
  "#,
  // v6: immutable transcript choices and durable, multi-recording drafts.
  r#"
  CREATE TABLE transcript_versions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    attempt_id INTEGER REFERENCES attempts(id) ON DELETE SET NULL,
    kind TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    raw_text TEXT NOT NULL,
    formatted_text TEXT NOT NULL,
    final_text TEXT NOT NULL,
    refine_provider TEXT,
    refine_model TEXT,
    refine_status TEXT NOT NULL
  );
  CREATE INDEX versions_session ON transcript_versions(session_id);
  ALTER TABLE sessions ADD COLUMN selected_version_id INTEGER REFERENCES transcript_versions(id) ON DELETE SET NULL;
  INSERT INTO transcript_versions (session_id, attempt_id, kind, created_at, raw_text, formatted_text, final_text,
                                  refine_provider, refine_model, refine_status)
    SELECT id, (SELECT id FROM attempts WHERE session_id = sessions.id AND status = 'ok' ORDER BY id DESC LIMIT 1),
           'saved', COALESCE(ended_at, created_at), COALESCE(raw_text, final_text),
           COALESCE(formatted_text, raw_text, final_text), final_text, refine_provider, refine_model, COALESCE(refine_status, 'off')
    FROM sessions WHERE final_text IS NOT NULL AND trim(final_text) != '';
  UPDATE sessions SET selected_version_id = (SELECT id FROM transcript_versions WHERE session_id = sessions.id);
  CREATE TABLE drafts (
    id TEXT PRIMARY KEY,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    active INTEGER NOT NULL DEFAULT 1,
    revision INTEGER NOT NULL DEFAULT 0,
    text TEXT NOT NULL DEFAULT ''
  );
  CREATE UNIQUE INDEX one_active_draft ON drafts(active) WHERE active = 1;
  CREATE TABLE draft_parts (
    session_id TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,
    draft_id TEXT NOT NULL REFERENCES drafts(id) ON DELETE CASCADE,
    appended INTEGER NOT NULL DEFAULT 0
  );
  "#,
  "DROP INDEX IF EXISTS sessions_created; CREATE INDEX sessions_created ON sessions(created_at DESC, id DESC);",
  // v8: Notetaker. A meeting is recorded in takes (one per start or resume). Each take has a
  // microphone and a system-audio file. Segments are kept per pass: 1 is the live text, 2 is
  // the clean pass made from the stored audio; a take shows pass 2 once `refined` is set.
  r#"
  CREATE TABLE meeting_folders (
    id         TEXT PRIMARY KEY,
    name       TEXT NOT NULL,
    created_at INTEGER NOT NULL
  );
  CREATE TABLE meetings (
    id               TEXT PRIMARY KEY,
    created_at       INTEGER NOT NULL,
    updated_at       INTEGER NOT NULL,
    title            TEXT NOT NULL DEFAULT '',
    title_source     TEXT NOT NULL DEFAULT 'none',
    status           TEXT NOT NULL,
    stage            TEXT,
    progress         REAL,
    failure          TEXT,
    notes            TEXT NOT NULL DEFAULT '',
    summary          TEXT,
    summary_status   TEXT NOT NULL DEFAULT 'none',
    recorded_ms      INTEGER NOT NULL DEFAULT 0,
    stt_provider     TEXT NOT NULL,
    stt_model        TEXT NOT NULL,
    language         TEXT NOT NULL,
    speakers         TEXT NOT NULL DEFAULT '{}',
    folder_id        TEXT REFERENCES meeting_folders(id) ON DELETE SET NULL,
    audio_deleted_at INTEGER
  );
  CREATE INDEX meetings_created ON meetings(created_at DESC, id DESC);
  CREATE TABLE meeting_takes (
    meeting_id  TEXT NOT NULL REFERENCES meetings(id) ON DELETE CASCADE,
    idx         INTEGER NOT NULL,
    started_at  INTEGER NOT NULL,
    offset_ms   INTEGER NOT NULL,
    duration_ms INTEGER NOT NULL DEFAULT 0,
    audio_state TEXT NOT NULL,
    audio_bytes INTEGER NOT NULL DEFAULT 0,
    refined     INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (meeting_id, idx)
  );
  CREATE TABLE meeting_segments (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    meeting_id TEXT NOT NULL REFERENCES meetings(id) ON DELETE CASCADE,
    pass       INTEGER NOT NULL,
    take       INTEGER NOT NULL,
    channel    TEXT NOT NULL,
    speaker    TEXT NOT NULL,
    start_ms   INTEGER NOT NULL,
    end_ms     INTEGER NOT NULL,
    text       TEXT NOT NULL,
    edited     INTEGER NOT NULL DEFAULT 0
  );
  CREATE INDEX meeting_segments_order ON meeting_segments(meeting_id, take, pass, start_ms);
  CREATE TABLE meeting_messages (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    meeting_id TEXT REFERENCES meetings(id) ON DELETE CASCADE,
    role       TEXT NOT NULL,
    content    TEXT NOT NULL,
    status     TEXT NOT NULL DEFAULT 'ok',
    model      TEXT,
    created_at INTEGER NOT NULL
  );
  CREATE INDEX meeting_messages_thread ON meeting_messages(meeting_id, id);
  "#,
];

pub struct Db {
  conn: Mutex<Connection>,
}

impl Db {
  pub fn open(path: &Path) -> rusqlite::Result<Db> {
    if let Some(dir) = path.parent() {
      let _ = std::fs::create_dir_all(dir);
    }
    Self::init(Connection::open(path)?)
  }

  pub fn open_in_memory() -> rusqlite::Result<Db> {
    Self::init(Connection::open_in_memory()?)
  }

  fn init(conn: Connection) -> rusqlite::Result<Db> {
    conn.execute_batch(
      "PRAGMA journal_mode = WAL;
       PRAGMA synchronous = NORMAL;
       PRAGMA foreign_keys = ON;
       PRAGMA busy_timeout = 3000;",
    )?;
    migrate(&conn)?;
    Ok(Db { conn: Mutex::new(conn) })
  }

  pub fn conn(&self) -> MutexGuard<'_, Connection> {
    self.conn.lock().unwrap_or_else(|p| p.into_inner())
  }
}

fn migrate(conn: &Connection) -> rusqlite::Result<()> {
  let current: usize = conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? as usize;
  for (i, sql) in MIGRATIONS.iter().enumerate().skip(current) {
    let tx = conn.unchecked_transaction()?;
    tx.execute_batch(sql)?;
    tx.execute_batch(&format!("PRAGMA user_version = {}", i + 1))?;
    tx.commit()?;
    tracing::info!(version = i + 1, "database migrated");
  }
  Ok(())
}

pub fn now_ms() -> i64 {
  std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map(|d| d.as_millis() as i64)
    .unwrap_or(0)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn v5_history_upgrades_without_changing_text_or_attempts() {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch("PRAGMA foreign_keys = ON").unwrap();
    for sql in &MIGRATIONS[..5] {
      conn.execute_batch(sql).unwrap();
    }
    conn
      .execute_batch(
        "PRAGMA user_version = 5;
      INSERT INTO sessions (id,created_at,trigger,status,provider,model,language,raw_text,formatted_text,final_text)
      VALUES ('old',1,'hotkey','completed','deepgram','nova-3','en','raw','formatted','final');
      INSERT INTO attempts (session_id,kind,provider,model,language,started_at,status,text)
      VALUES ('old','live','deepgram','nova-3','en',1,'ok','raw');",
      )
      .unwrap();
    migrate(&conn).unwrap();
    migrate(&conn).unwrap();
    let row: (String, String, String, i64) = conn
      .query_row(
        "SELECT raw_text,formatted_text,final_text,selected_version_id FROM sessions WHERE id='old'",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
      )
      .unwrap();
    assert_eq!((&*row.0, &*row.1, &*row.2), ("raw", "formatted", "final"));
    let version: (String, String, String, i64) = conn
      .query_row(
        "SELECT raw_text,formatted_text,final_text,attempt_id FROM transcript_versions WHERE id=?1",
        [row.3],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
      )
      .unwrap();
    assert_eq!((&*version.0, &*version.1, &*version.2), ("raw", "formatted", "final"));
    assert_eq!(
      conn
        .query_row("SELECT count(*) FROM transcript_versions", [], |r| r.get::<_, i64>(0))
        .unwrap(),
      1
    );
    assert_eq!(
      conn
        .query_row("SELECT count(*) FROM attempts", [], |r| r.get::<_, i64>(0))
        .unwrap(),
      1
    );
  }

  #[test]
  fn migrations_apply_once_and_are_idempotent() {
    let dir = std::env::temp_dir().join(format!("dh-db-{}", uuid::Uuid::new_v4()));
    let path = dir.join("test.db");
    {
      let db = Db::open(&path).unwrap();
      let v: i64 = db.conn().query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
      assert_eq!(v as usize, MIGRATIONS.len());
    }
    // Reopen: no re-run, no error.
    let db = Db::open(&path).unwrap();
    let n: i64 = db
      .conn()
      .query_row("SELECT count(*) FROM sqlite_master WHERE name='sessions'", [], |r| {
        r.get(0)
      })
      .unwrap();
    assert_eq!(n, 1);
    drop(db);
    let _ = std::fs::remove_dir_all(dir);
  }
}
