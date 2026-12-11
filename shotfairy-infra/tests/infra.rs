use std::io::Write;
use std::path::Path;

use shotfairy_core::exporting::{ExportImageContext, PromptWords};
use shotfairy_core::json::parse_timestamp;
use shotfairy_core::models::*;
use shotfairy_infra::export::{ExportImageRenderer, FileExportService};
use shotfairy_infra::session_store::JsonSessionStore;
use shotfairy_infra::settings::HotkeySettings;
use shotfairy_infra::{sha256_file, InfraError, InfraResult};

const SAMPLE_PNG: &[u8] = include_bytes!("fixtures/sample.png");

/// Copies the source image unchanged, like the original does for a capture without annotations.
struct CopyRenderer;

impl ExportImageRenderer for CopyRenderer {
    fn render(&self, _capture: &CaptureItem, context: &ExportImageContext, destination: &mut dyn Write) -> InfraResult<()> {
        destination.write_all(&std::fs::read(&context.source_image_path)?)?;
        Ok(())
    }
}

struct BrokenRenderer;

impl ExportImageRenderer for BrokenRenderer {
    fn render(&self, _: &CaptureItem, _: &ExportImageContext, destination: &mut dyn Write) -> InfraResult<()> {
        destination.write_all(b"not a png")?;
        Ok(())
    }
}

fn session_with_image(store: &JsonSessionStore) -> ShotFairySession {
    let mut session = ShotFairySession::create(parse_timestamp("2026-10-19T09:20:05+00:00").unwrap());
    let mut first = CaptureItem::create("x", 455, 476);
    first.source_image_path = store.save_original_png(session.id, first.id, &mut &SAMPLE_PNG[..]).unwrap();
    let mut second = CaptureItem::create("x", 455, 476);
    second.source_image_path = store.save_original_png(session.id, second.id, &mut &SAMPLE_PNG[..]).unwrap();
    let mut arrow = AnnotationItem::create(AnnotationKind::Arrow, [NormalizedPoint::new(0.1, 0.1), NormalizedPoint::new(0.5, 0.5)]);
    arrow.note = "fewfew".into();
    second.annotations.push(arrow);
    session.captures = vec![first, second];
    session.revision = 2;
    session
}

#[test]
fn session_store_saves_atomically_and_loads() {
    let dir = tempfile::tempdir().unwrap();
    let store = JsonSessionStore::new(dir.path()).unwrap();
    let session = session_with_image(&store);
    store.save(&session).unwrap();
    let folder = store.session_directory(session.id);
    assert_eq!(folder.file_name().unwrap().to_string_lossy(), session.id.simple().to_string());
    assert!(session.captures[0].source_image_path.starts_with("source\\"));
    let names: Vec<String> = std::fs::read_dir(&folder).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into()).collect();
    assert!(!names.iter().any(|n| n.ends_with(".tmp")));
    let text = std::fs::read_to_string(folder.join("session.json")).unwrap();
    assert!(text.contains("\r\n  \"schemaVersion\": 1,"));
    assert_eq!(store.load(session.id).unwrap(), Some(session.clone()));
    assert_eq!(store.load(uuid::Uuid::new_v4()).unwrap(), None);
}

#[test]
fn asset_store_rejects_non_png() {
    let dir = tempfile::tempdir().unwrap();
    let store = JsonSessionStore::new(dir.path()).unwrap();
    let err = store.save_original_png(uuid::Uuid::new_v4(), uuid::Uuid::new_v4(), &mut &b"nope"[..]).unwrap_err();
    assert!(matches!(err, InfraError::InvalidData(ref m) if m == "Capture content is not a PNG image."));
}

#[test]
fn export_writes_revision_folder_like_the_original() {
    let dir = tempfile::tempdir().unwrap();
    let store = JsonSessionStore::new(dir.path()).unwrap();
    let session = session_with_image(&store);
    let renderer = CopyRenderer;
    let service = FileExportService::new(&renderer, None, Some(&PromptWords::ENGLISH));
    let export = service.prepare(&session, &store.session_directory(session.id)).unwrap();

    let folder_name = export.root_directory.file_name().unwrap().to_string_lossy().to_string();
    assert!(folder_name.starts_with("revision-000002-"));
    let manifest = &export.manifest;
    assert_eq!(manifest.images.iter().map(|i| i.file_name.as_str()).collect::<Vec<_>>(), ["01-A.png", "02-B.png"]);
    assert_eq!(manifest.images[0].byte_length, SAMPLE_PNG.len() as i64);
    assert_eq!(manifest.prompt_text, "Capture B.\nB1: fewfew");
    assert_eq!(manifest.prompt_file_name, "prompt.md");
    assert_eq!(manifest.note_count, 1);
    assert_eq!(manifest.capture_count, 2);
    // Same prompt bytes give the same hash as the original app's prompt.md.
    assert_eq!(manifest.prompt_sha256, "abbd3812e537a0d47c07bef48146cbaa16fdd9044dc100d01b99c37466c0f89f");
    assert_eq!(sha256_file(&export.root_directory.join("prompt.md")).unwrap(), manifest.prompt_sha256);
    let written = std::fs::read_to_string(export.root_directory.join("manifest.json")).unwrap();
    assert!(written.starts_with("{\r\n  \"exportId\": "));
    assert!(written.contains("\"promptText\": \"Capture B.\\nB1: fewfew\""));
    assert_eq!(export.image_paths_in_order().len(), 2);
}

#[test]
fn failed_export_leaves_no_staging() {
    let dir = tempfile::tempdir().unwrap();
    let store = JsonSessionStore::new(dir.path()).unwrap();
    let session = session_with_image(&store);
    let renderer = BrokenRenderer;
    let service = FileExportService::new(&renderer, None, None);
    let err = service.prepare(&session, &store.session_directory(session.id)).unwrap_err();
    assert!(matches!(err, InfraError::InvalidData(ref m) if m == "The export renderer did not produce a PNG image."));
    let exports = store.session_directory(session.id).join("exports");
    assert_eq!(std::fs::read_dir(exports).unwrap().count(), 0);
}

#[test]
fn real_settings_file_round_trips_byte_for_byte() {
    let original = include_str!("fixtures/settings.json").replace('\n', "\r\n");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    std::fs::write(&path, &original).unwrap();
    let (settings, migrated) = HotkeySettings::try_read(&path).unwrap();
    assert!(!migrated);
    assert_eq!(settings.language, "en");
    assert_eq!(settings.capture_gesture().modifiers.0, 16387);
    settings.save(&path).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
}

#[test]
fn settings_defaults_and_migration() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    assert_eq!(HotkeySettings::load(&path), HotkeySettings::default_settings());
    std::fs::write(&path, r##"{"CaptureId":"bogus","PasteId":"alt-v","SoundVolume":60,"Theme":"light","CustomPaletteColors":["#112233","red"]}"##).unwrap();
    let settings = HotkeySettings::load_and_migrate(&path);
    assert_eq!(settings.capture_id, "ctrl-alt-s");
    assert_eq!(settings.paste_id, "alt-v");
    assert_eq!(settings.sound_volume, 40);
    assert_eq!(settings.theme, "dark");
    assert_eq!(settings.settings_version, 2);
    assert_eq!(settings.custom_palette_colors, vec!["#112233".to_string()]);
    assert!(std::fs::read_to_string(&path).unwrap().contains("\"SettingsVersion\": 2"));
    std::fs::write(&path, r#"{"PasteId":"alt-v"}"#).unwrap();
    assert!(HotkeySettings::try_read(&path).is_none());
    assert!(Path::new(&settings.save_directory).ends_with("ShotFairy"));
}
