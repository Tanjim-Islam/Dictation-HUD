//! Storage and pipeline contracts for the five writing workflows. No personal data or keys.
use dictation_hud::db::{
  history::TextUpdate,
  sessions::{NewSession, Outcome, Processing},
  versions::TextVariant,
  Db,
};

fn start(db: &Db, id: &str) {
  db.create_session(&NewSession {
    id,
    trigger: "test",
    provider: "deepgram",
    model: "nova-3",
    language: "en",
    retry_of: None,
  })
  .unwrap();
  db.start_attempt(id, "live", "deepgram", "nova-3", "en").unwrap();
}
fn processed(db: &Db, id: &str, raw: &str, formatted: &str, text: &str) {
  db.save_processing(
    id,
    &Processing {
      raw_text: raw,
      formatted_text: formatted,
      final_text: text,
      refine_status: "ok",
      ..Default::default()
    },
  )
  .unwrap();
}
fn finish(db: &Db, id: &str) {
  db.finalize(
    id,
    &Outcome {
      status: "completed",
      failure: None,
      delivery: Some("copied"),
      delivery_reason: None,
      duration_ms: Some(1000),
    },
  )
  .unwrap();
}

#[test]
fn quick_paste_uses_last_completed_and_exact_pre_ai_stage() {
  let db = Db::open_in_memory().unwrap();
  assert_eq!(db.last_text(TextVariant::Final).unwrap(), None);
  start(&db, "one");
  processed(&db, "one", "raw words", "Formatted words.", "AI words.");
  finish(&db, "one");
  start(&db, "running");
  processed(&db, "running", "unfinished", "Unfinished.", "Unfinished.");
  assert_eq!(db.last_text(TextVariant::Final).unwrap().as_deref(), Some("AI words."));
  assert_eq!(
    db.last_text(TextVariant::BeforeAi).unwrap().as_deref(),
    Some("Formatted words.")
  );
  assert_eq!(
    db.history_text("one", TextVariant::Raw).unwrap().as_deref(),
    Some("raw words")
  );
}

#[test]
fn retry_is_an_immutable_candidate_until_selected_and_can_be_reverted() {
  let db = Db::open_in_memory().unwrap();
  start(&db, "one");
  processed(&db, "one", "old raw", "Old formatted.", "Old final.");
  finish(&db, "one");
  let original = db.selected_version("one").unwrap().unwrap();
  let attempt = db
    .start_retry_attempt("one", "elevenlabs", "scribe_v2_realtime", "en")
    .unwrap();
  db.finish_attempt(attempt, "ok", None, Some("retry raw")).unwrap();
  let retry = db
    .save_version(
      "one",
      Some(attempt),
      "retry",
      &TextUpdate {
        raw_text: "retry raw",
        formatted_text: "Retry formatted.",
        final_text: "Retry final.",
        refine_status: "ok",
        ..Default::default()
      },
      false,
    )
    .unwrap();
  assert_eq!(db.last_text(TextVariant::Final).unwrap().as_deref(), Some("Old final."));
  db.choose_version("one", retry).unwrap();
  assert_eq!(
    db.last_text(TextVariant::Final).unwrap().as_deref(),
    Some("Retry final.")
  );
  assert_eq!(
    db.last_text(TextVariant::BeforeAi).unwrap().as_deref(),
    Some("Retry formatted.")
  );
  db.choose_version("one", original).unwrap();
  // An old AI task can return after the user has recovered or selected another version.
  assert!(!db
    .save_processing(
      "one",
      &Processing {
        raw_text: "late",
        formatted_text: "Late.",
        final_text: "Stale.",
        ..Default::default()
      }
    )
    .unwrap());
  assert_eq!(db.selected_version("one").unwrap(), Some(original));
  assert_eq!(
    db.session("one").unwrap().unwrap().delivery_status.as_deref(),
    Some("copied")
  );
  assert_eq!(db.versions("one").unwrap().len(), 2);
  assert_eq!(db.last_text(TextVariant::Final).unwrap().as_deref(), Some("Old final."));
  start(&db, "other");
  finish(&db, "other");
  assert!(db.choose_version("other", retry).is_err());
  assert!(db.choose_version("one", 99999).is_err());
}

#[test]
fn correction_is_atomic_whole_phrase_and_applies_to_future_dictations() {
  let db = Db::open_in_memory().unwrap();
  start(&db, "one");
  processed(
    &db,
    "one",
    "city bank raw",
    "City bank formatted.",
    "City bank and city banks, city bank.",
  );
  finish(&db, "one");
  db.fix_and_remember("one", "City bank and city banks, city bank.", "city bank", "Citibank")
    .unwrap();
  assert_eq!(
    db.session("one").unwrap().unwrap().final_text.as_deref(),
    Some("Citibank and city banks, Citibank.")
  );
  assert_eq!(db.versions("one").unwrap().len(), 2);
  let lex = db.lexicon().unwrap();
  let prepared = dictation_hud::textproc::prepare("city bank", &lex, true, dictation_hud::textproc::Target::Prose);
  assert_eq!(prepared.text, "Citibank");
  assert!(db
    .fix_and_remember("one", "stale text", "city bank", "Another")
    .is_err());
  assert!(db
    .fix_and_remember("one", "Citibank and city banks, Citibank.", "missing", "Another")
    .is_err());
  assert_eq!(db.terms().unwrap().len(), 1);
  assert_eq!(db.versions("one").unwrap().len(), 2);
}

#[test]
fn corrections_reuse_existing_entries_reject_conflicts_and_support_unicode_casing() {
  let db = Db::open_in_memory().unwrap();
  start(&db, "one");
  processed(&db, "one", "", "", "école city bank");
  finish(&db, "one");
  db.add_term("École", None, "manual", "active").unwrap();
  db.fix_and_remember("one", "école city bank", "école", "École").unwrap();
  assert_eq!(db.terms().unwrap().len(), 1);
  db.add_term("Different Bank", Some("city bank"), "manual", "active")
    .unwrap();
  assert!(db
    .fix_and_remember("one", "École city bank", "city bank", "Citibank")
    .is_err());
  assert_eq!(
    db.session("one").unwrap().unwrap().final_text.as_deref(),
    Some("École city bank")
  );
  assert_eq!(db.terms().unwrap().len(), 2);
}

#[test]
fn correction_transaction_rolls_back_if_version_write_fails() {
  let db = Db::open_in_memory().unwrap();
  start(&db, "one");
  processed(&db, "one", "typo", "typo", "typo");
  finish(&db, "one");
  db.conn()
    .execute_batch(
      "CREATE TRIGGER fail_version BEFORE INSERT ON transcript_versions BEGIN SELECT RAISE(ABORT,'test'); END;",
    )
    .unwrap();
  assert!(db.fix_and_remember("one", "typo", "typo", "fixed").is_err());
  assert!(db.terms().unwrap().is_empty());
  assert_eq!(db.session("one").unwrap().unwrap().final_text.as_deref(), Some("typo"));
}

#[test]
fn multi_recording_draft_appends_once_and_survives_reopen() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("history.db");
  let db = Db::open(&path).unwrap();
  let draft = db.create_draft().unwrap();
  for (id, text) in [("one", "First part."), ("two", "Second part.")] {
    start(&db, id);
    processed(&db, id, text, text, text);
    assert!(db.append_draft_session(id).unwrap());
    assert!(db.append_draft_session(id).unwrap());
    finish(&db, id);
  }
  let d = db.draft(&draft.id).unwrap();
  assert_eq!(d.text, "First part.\n\nSecond part.");
  assert_eq!(d.recordings, 2);
  let edited = db.edit_draft(&d.id, d.revision, "Edited draft.").unwrap();
  assert!(db.edit_draft(&d.id, d.revision, "Stale edit").is_err());
  db.set_draft_active(&d.id, false).unwrap();
  drop(db);
  let db = Db::open(&path).unwrap();
  let d = db.draft(&d.id).unwrap();
  assert_eq!(d.text, "Edited draft.");
  assert_eq!(d.revision, edited.revision);
  assert!(!d.active);
  start(&db, "ordinary");
  assert!(db.draft_for_session("ordinary").unwrap().is_none());
  finish(&db, "ordinary");
  db.set_draft_active(&d.id, true).unwrap();
  start(&db, "three");
  processed(&db, "three", "Third.", "Third.", "Third.");
  db.append_draft_session("three").unwrap();
  finish(&db, "three");
  assert_eq!(db.draft(&d.id).unwrap().text, "Edited draft.\n\nThird.");
}

#[test]
fn cancelled_recordings_never_append_and_draft_mutations_are_blocked_during_capture() {
  let db = Db::open_in_memory().unwrap();
  let d = db.create_draft().unwrap();
  start(&db, "one");
  assert!(db.create_draft().is_err());
  assert!(db.set_draft_active(&d.id, false).is_err());
  assert!(db.edit_draft(&d.id, 0, "changed").is_err());
  processed(&db, "one", "discard", "discard", "discard");
  db.finalize(
    "one",
    &Outcome {
      status: "cancelled",
      failure: None,
      delivery: None,
      delivery_reason: None,
      duration_ms: None,
    },
  )
  .unwrap();
  assert!(!db.append_draft_session("one").unwrap());
  assert!(db.draft(&d.id).unwrap().text.is_empty());
  assert!(db.choose_version("missing", 1).is_err());
}

#[test]
fn recovering_an_interrupted_draft_chunk_appends_without_replacing_earlier_parts() {
  let db = Db::open_in_memory().unwrap();
  let d = db.create_draft().unwrap();
  start(&db, "one");
  db.reconcile_interrupted().unwrap();
  db.save_version(
    "one",
    None,
    "recovery",
    &TextUpdate {
      raw_text: "recovered",
      formatted_text: "Recovered.",
      final_text: "Recovered.",
      refine_status: "off",
      ..Default::default()
    },
    true,
  )
  .unwrap();
  assert_eq!(db.draft(&d.id).unwrap().text, "Recovered.");
  db.mark_recovered("one").unwrap();
  let id = db.selected_version("one").unwrap().unwrap();
  db.choose_version("one", id).unwrap();
  assert_eq!(db.draft(&d.id).unwrap().recordings, 1);
}

#[test]
fn full_draft_recovery_preserves_the_failure_until_the_text_fits() {
  let db = Db::open_in_memory().unwrap();
  let draft = db.create_draft().unwrap();
  let full = db.edit_draft(&draft.id, draft.revision, &"x".repeat(200_000)).unwrap();
  start(&db, "full");
  processed(&db, "full", "hello", "Hello.", "Hello.");
  assert!(db.append_draft_session("full").is_err());
  db.finalize(
    "full",
    &Outcome {
      status: "completed",
      failure: None,
      delivery: Some("failed"),
      delivery_reason: None,
      duration_ms: Some(1000),
    },
  )
  .unwrap();
  assert!(db
    .recover_draft_delivery("full", "Hello.")
    .unwrap_err()
    .contains("Shorten"));
  assert_eq!(
    db.session("full").unwrap().unwrap().delivery_status.as_deref(),
    Some("failed")
  );
  db.edit_draft(&draft.id, full.revision, "First").unwrap();
  for _ in 0..2 {
    assert!(db.recover_draft_delivery("full", "Hello.").unwrap());
  }
  let saved = db.draft(&draft.id).unwrap();
  assert_eq!(saved.text, "First\n\nHello.");
  assert_eq!(saved.recordings, 1);
  assert_eq!(
    db.session("full").unwrap().unwrap().delivery_status.as_deref(),
    Some("draft")
  );
}

#[test]
fn deleting_history_does_not_delete_the_composed_draft() {
  let db = Db::open_in_memory().unwrap();
  let d = db.create_draft().unwrap();
  start(&db, "one");
  processed(&db, "one", "Keep me.", "Keep me.", "Keep me.");
  db.append_draft_session("one").unwrap();
  finish(&db, "one");
  db.delete_session("one").unwrap();
  assert!(db.versions("one").unwrap().is_empty());
  assert_eq!(db.draft(&d.id).unwrap().text, "Keep me.");
}

#[test]
fn deleting_a_draft_checks_revision_and_preserves_its_history() {
  let db = Db::open_in_memory().unwrap();
  let draft = db.create_draft().unwrap();
  start(&db, "one");
  assert!(db.delete_draft(&draft.id, draft.revision).is_err());
  processed(&db, "one", "Keep me.", "Keep me.", "Keep me.");
  db.append_draft_session("one").unwrap();
  finish(&db, "one");
  assert!(db.delete_draft(&draft.id, draft.revision).is_err());
  let saved = db.draft(&draft.id).unwrap();
  db.delete_draft(&saved.id, saved.revision).unwrap();
  assert!(db.drafts().unwrap().is_empty());
  assert!(db.draft_for_session("one").unwrap().is_none());
  assert_eq!(db.versions("one").unwrap()[0].final_text, "Keep me.");
}
