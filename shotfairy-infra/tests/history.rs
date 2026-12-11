use std::path::Path;

use shotfairy_core::json::parse_timestamp;
use shotfairy_core::models::*;
use shotfairy_infra::history::{RemoveOutcome, SeriesEntry};
use shotfairy_infra::session_store::JsonSessionStore;
use uuid::Uuid;

const SAMPLE_PNG: &[u8] = include_bytes!("fixtures/sample.png");

fn start() -> shotfairy_core::json::Timestamp {
    parse_timestamp("2026-10-19T09:20:05+00:00").unwrap()
}

/// Saves a session with `captures` PNG-backed captures; the first capture carries `note`.
fn seeded(store: &JsonSessionStore, captures: usize, note: &str) -> ShotFairySession {
    let mut session = ShotFairySession::create(start());
    for index in 0..captures {
        let mut capture = CaptureItem::create("x", 455, 476);
        capture.source_image_path = store.save_original_png(session.id, capture.id, &mut &SAMPLE_PNG[..]).unwrap();
        if index == 0 {
            capture.note = note.to_owned();
        }
        session.captures.push(capture);
    }
    store.save(&session).unwrap();
    session
}

fn store_in(dir: &Path) -> JsonSessionStore {
    JsonSessionStore::new(dir).unwrap()
}

fn ok_summaries(store: &JsonSessionStore) -> Vec<shotfairy_infra::history::SeriesSummary> {
    store
        .summaries()
        .into_iter()
        .filter_map(|entry| match entry {
            SeriesEntry::Ok(summary) => Some(summary),
            SeriesEntry::Damaged { .. } => None,
        })
        .collect()
}

#[test]
fn session_without_title_loads_with_empty_title() {
    let dir = tempfile::tempdir().unwrap();
    let store = store_in(dir.path());
    let id = Uuid::new_v4();
    let folder = store.session_directory(id);
    std::fs::create_dir_all(&folder).unwrap();
    let json = format!(
        "{{\"id\":\"{id}\",\"schemaVersion\":1,\"createdAtUtc\":\"2026-10-19T09:20:05+00:00\",\
         \"modifiedAtUtc\":\"2026-10-19T09:20:05+00:00\",\"revision\":0,\"globalNote\":\"\",\
         \"selectedTargetProfileId\":null,\"captures\":[]}}"
    );
    std::fs::write(folder.join("session.json"), json).unwrap();
    assert_eq!(store.load(id).unwrap().unwrap().title, "");
}

#[test]
fn title_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let store = store_in(dir.path());
    let mut session = ShotFairySession::create(start());
    session.title = "Баг логина".into();
    store.save(&session).unwrap();
    assert_eq!(store.load(session.id).unwrap().unwrap().title, "Баг логина");
}

#[test]
fn summaries_are_newest_first() {
    let dir = tempfile::tempdir().unwrap();
    let store = store_in(dir.path());
    let first = seeded(&store, 1, "");
    let second = seeded(&store, 1, "");
    store.update(second.id, parse_timestamp("2026-10-20T09:20:05+00:00").unwrap(), |_| {}).unwrap();
    store.update(first.id, parse_timestamp("2026-10-19T10:00:00+00:00").unwrap(), |_| {}).unwrap();
    let summaries = ok_summaries(&store);
    assert_eq!(summaries.len(), 2);
    assert_eq!(summaries[0].id, second.id);
    assert_eq!(summaries[1].id, first.id);
}

#[test]
fn summary_counts_and_first_note() {
    let dir = tempfile::tempdir().unwrap();
    let store = store_in(dir.path());
    let session = seeded(&store, 2, "Проверить");
    let summary = ok_summaries(&store).remove(0);
    assert_eq!(summary.capture_count, 2);
    assert_eq!(summary.note_count, 1);
    assert_eq!(summary.first_note.as_deref(), Some("Проверить"));
    let (cover_id, cover_path) = summary.cover.unwrap();
    assert_eq!(cover_id, session.captures[0].id);
    assert!(cover_path.is_absolute());
    assert!(cover_path.is_file());
}

#[test]
fn damaged_series_is_listed_not_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let store = store_in(dir.path());
    let broken = seeded(&store, 1, "");
    let healthy = seeded(&store, 1, "");
    std::fs::write(store.session_directory(broken.id).join("session.json"), "{\"broken\"").unwrap();
    let entries = store.summaries();
    assert_eq!(entries.len(), 2);
    assert!(matches!(&entries[0], SeriesEntry::Ok(summary) if summary.id == healthy.id));
    assert!(matches!(&entries[1], SeriesEntry::Damaged { id, .. } if *id == broken.id));
    assert!(store.session_directory(broken.id).is_dir());
}

#[test]
fn folder_without_session_json_is_ignored() {
    let dir = tempfile::tempdir().unwrap();
    let store = store_in(dir.path());
    std::fs::create_dir_all(store.session_directory(Uuid::new_v4())).unwrap();
    assert!(store.summaries().is_empty());
}

#[test]
fn update_bumps_revision_and_keeps_id() {
    let dir = tempfile::tempdir().unwrap();
    let store = store_in(dir.path());
    let session = seeded(&store, 1, "");
    let later = parse_timestamp("2026-10-21T09:20:05+00:00").unwrap();
    let updated = store.update(session.id, later, |s| s.title = "Новое".into()).unwrap();
    assert_eq!(updated.id, session.id);
    assert_eq!(updated.revision, session.revision + 1);
    assert_eq!(updated.modified_at_utc, later);
    assert_eq!(store.load(session.id).unwrap().unwrap(), updated);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn update_missing_series_fails() {
    let dir = tempfile::tempdir().unwrap();
    let store = store_in(dir.path());
    assert!(store.update(Uuid::new_v4(), start(), |_| {}).is_err());
}

#[test]
fn remove_capture_deletes_png() {
    let dir = tempfile::tempdir().unwrap();
    let store = store_in(dir.path());
    let session = seeded(&store, 2, "");
    let removed = &session.captures[0];
    let png = store.resolve(session.id, &removed.source_image_path).unwrap();
    assert!(png.is_file());
    assert_eq!(store.remove_capture(session.id, removed.id, start()).unwrap(), RemoveOutcome::CaptureRemoved);
    assert!(!png.exists());
    let loaded = store.load(session.id).unwrap().unwrap();
    assert_eq!(loaded.captures.len(), 1);
    assert_eq!(loaded.captures[0].id, session.captures[1].id);
}

#[test]
fn remove_last_capture_deletes_series() {
    let dir = tempfile::tempdir().unwrap();
    let store = store_in(dir.path());
    let session = seeded(&store, 1, "");
    assert_eq!(store.remove_capture(session.id, session.captures[0].id, start()).unwrap(), RemoveOutcome::SeriesDeleted);
    assert!(!store.session_directory(session.id).exists());
}

#[test]
fn compact_removes_exports_and_orphans() {
    let dir = tempfile::tempdir().unwrap();
    let store = store_in(dir.path());
    let session = seeded(&store, 1, "");
    let folder = store.session_directory(session.id);
    std::fs::create_dir_all(folder.join("exports").join("revision-000001-x")).unwrap();
    std::fs::write(folder.join("exports").join("revision-000001-x").join("a.png"), b"x").unwrap();
    std::fs::write(folder.join("source").join("orphan.png"), b"x").unwrap();
    std::fs::write(folder.join(".session-x.tmp"), b"x").unwrap();
    std::fs::create_dir_all(folder.join(".staging-y")).unwrap();
    store.compact(session.id).unwrap();
    assert!(!folder.join("exports").exists());
    assert!(!folder.join("source").join("orphan.png").exists());
    assert!(!folder.join(".session-x.tmp").exists());
    assert!(!folder.join(".staging-y").exists());
    assert!(store.resolve(session.id, &session.captures[0].source_image_path).unwrap().is_file());
    assert!(folder.join("session.json").is_file());
}

#[test]
fn compact_empty_series_deletes_folder() {
    let dir = tempfile::tempdir().unwrap();
    let store = store_in(dir.path());
    let session = seeded(&store, 0, "");
    assert!(store.session_directory(session.id).is_dir());
    store.compact(session.id).unwrap();
    assert!(!store.session_directory(session.id).exists());
}
