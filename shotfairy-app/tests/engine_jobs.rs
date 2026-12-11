//! Drives the engine worker through its public jobs: strip edits, restore, History and exit.
//! Only paths that never publish to the real Windows clipboard are used here.

use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::Duration;

use eframe::egui;
use shotfairy_app::capture::Capture;
use shotfairy_app::engine::{self, Engine, EngineHandle, Finished, HistoryEvent, UiEvent};
use shotfairy_app::workspace::SessionWorkspace;
use shotfairy_infra::history::SeriesEntry;
use shotfairy_infra::settings::HotkeySettings;
use shotfairy_render::RgbaImage;
use uuid::Uuid;

struct Fixture {
    _dir: tempfile::TempDir,
    handle: EngineHandle,
    events: Receiver<UiEvent>,
    captures: Vec<Capture>,
    settings_path: std::path::PathBuf,
    startup: Vec<UiEvent>,
}

/// Runs `job` on the engine worker and returns its value.
fn on_worker<T: Send + 'static>(handle: &EngineHandle, job: impl FnOnce(&mut Engine) -> T + Send + 'static) -> T {
    let (sender, receiver) = channel();
    handle.run(move |engine| {
        let _ = sender.send(job(engine));
    });
    receiver.recv_timeout(Duration::from_secs(10)).expect("engine job finished")
}

fn image(shade: u8) -> Arc<RgbaImage> {
    Arc::new(RgbaImage::filled(24, 16, [shade, shade, shade, 255]))
}

/// A session with two saved captures, started by the engine like a restart after a crash.
fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let mut workspace = SessionWorkspace::new(&data).unwrap();
    let first = workspace.add_image(image(10)).unwrap();
    let second = workspace.add_image(image(200)).unwrap();
    let seeded = vec![first, second];
    workspace.save(&seeded, "global note", None).unwrap();

    let mut settings = HotkeySettings::default_settings();
    settings.save_directory = dir.path().join("saves").to_string_lossy().into_owned();
    let settings_path = dir.path().join("settings.json");
    let (handle, events) = engine::start(workspace, settings, settings_path.clone(), egui::Context::default());
    let loaded = on_worker(&handle, |engine| {
        engine.restore();
        engine.pending_count()
    });
    assert_eq!(loaded, 2, "the two saved captures are restored");
    let startup = drain(&events);
    let captures = startup.iter().filter_map(|e| match e { UiEvent::Captures { captures, .. } => Some(captures.clone()), _ => None }).last().unwrap_or_default();
    Fixture { _dir: dir, handle, events, captures, settings_path, startup }
}

fn restored_captures(events: &Receiver<UiEvent>) -> Vec<Capture> {
    events
        .try_iter()
        .filter_map(|event| match event {
            UiEvent::Captures { captures, .. } => Some(captures),
            _ => None,
        })
        .last()
        .unwrap_or_default()
}

fn drain(events: &Receiver<UiEvent>) -> Vec<UiEvent> {
    events.try_iter().collect()
}

#[test]
fn restore_emits_strip_and_finish_events() {
    let fixture = fixture();
    assert!(fixture.startup.iter().any(|e| matches!(e, UiEvent::Finished(Finished::Restored { after_crash: true }))));
    assert_eq!(fixture.captures.len(), 2);
}

#[test]
fn remove_then_restore_brings_the_capture_back() {
    let fixture = fixture();
    let id = fixture.captures[0].id;
    on_worker(&fixture.handle, move |engine| engine.remove(id));
    let events = drain(&fixture.events);
    assert!(events.iter().any(|e| matches!(e, UiEvent::Toast(toast) if toast.action.is_some())), "removal offers an undo toast");
    assert_eq!(on_worker(&fixture.handle, |engine| engine.pending_count()), 1);

    on_worker(&fixture.handle, |engine| engine.restore_removed());
    assert_eq!(on_worker(&fixture.handle, |engine| engine.pending_count()), 2);
}

#[test]
fn reorder_and_replace_keep_the_strip_consistent() {
    let fixture = fixture();
    let (first, second) = (fixture.captures[0].id, fixture.captures[1].id);
    on_worker(&fixture.handle, move |engine| engine.reorder(second, first));
    let order = restored_captures(&fixture.events).iter().map(|c| c.id).collect::<Vec<_>>();
    assert_eq!(order, vec![second, first]);

    let mut replacement = fixture.captures[0].clone();
    replacement.note = "edited".into();
    let changed = on_worker(&fixture.handle, move |engine| engine.replace(replacement));
    assert!(changed);
    let after = restored_captures(&fixture.events);
    assert!(after.iter().any(|c| c.note == "edited"));
}

#[test]
fn saving_and_profile_changes_keep_the_session() {
    let fixture = fixture();
    assert!(on_worker(&fixture.handle, |engine| engine.save()));

    let mut settings = HotkeySettings::default_settings();
    settings.show_notifications = false;
    let saved_settings = settings.clone();
    on_worker(&fixture.handle, move |engine| engine.set_settings(saved_settings));

    assert!(on_worker(&fixture.handle, |engine| !engine.settings.show_notifications));

    on_worker(&fixture.handle, |engine| engine.select_profile("unknown-profile".to_owned()));
    on_worker(&fixture.handle, |engine| engine.select_profile(shotfairy_win::types::profiles::all()[0].id.to_owned()));
    assert!(!on_worker(&fixture.handle, |engine| engine.strip_is_full(1)));
}

#[test]
fn new_series_archives_the_strip_into_history() {
    let fixture = fixture();
    on_worker(&fixture.handle, |engine| engine.new_series());
    let events = drain(&fixture.events);
    assert!(events.iter().any(|e| matches!(e, UiEvent::Toast(_))));
    assert_eq!(on_worker(&fixture.handle, |engine| engine.pending_count()), 0);

    on_worker(&fixture.handle, |engine| engine.history_list());
    let entries = drain(&fixture.events)
        .into_iter()
        .find_map(|event| match event {
            UiEvent::History(HistoryEvent::List { entries, .. }) => Some(entries),
            _ => None,
        })
        .expect("history list is sent");
    assert_eq!(entries.len(), 1);
    let series = entry_id(&entries[0]);

    on_worker(&fixture.handle, move |engine| engine.history_load(series));
    assert!(drain(&fixture.events).iter().any(|e| matches!(e, UiEvent::History(HistoryEvent::Series { .. }))));

    on_worker(&fixture.handle, move |engine| engine.history_save_text(series, "Title".into(), "Global".into(), Vec::new()));
    on_worker(&fixture.handle, move |engine| engine.open_series_on_strip(series));
    assert_eq!(on_worker(&fixture.handle, |engine| engine.pending_count()), 2, "the archived series opens back on the strip");
}

#[test]
fn history_can_delete_a_series_and_remove_a_capture() {
    let fixture = fixture();
    on_worker(&fixture.handle, |engine| engine.new_series());
    on_worker(&fixture.handle, |engine| engine.history_list());
    let entry_id = drain(&fixture.events)
        .into_iter()
        .find_map(|event| match event {
            UiEvent::History(HistoryEvent::List { entries, .. }) => entries.first().map(entry_id),
            _ => None,
        })
        .expect("archived series listed");

    on_worker(&fixture.handle, move |engine| engine.history_load(entry_id));
    let loaded = drain(&fixture.events)
        .into_iter()
        .find_map(|event| match event {
            UiEvent::History(HistoryEvent::Series { captures, .. }) => captures.first().map(|c| c.id),
            _ => None,
        })
        .expect("series has captures");
    on_worker(&fixture.handle, move |engine| engine.history_remove_capture(entry_id, loaded));
    drain(&fixture.events);

    on_worker(&fixture.handle, move |engine| engine.history_delete_series(entry_id));
    let removed = drain(&fixture.events).iter().any(|e| matches!(e, UiEvent::History(HistoryEvent::Removed { id }) if *id == entry_id));
    assert!(removed, "deleting a series reports it removed");
}

#[test]
fn clear_stack_and_exit_discard_finish_the_strip() {
    let fixture = fixture();
    assert!(on_worker(&fixture.handle, |engine| engine.clear_stack()));
    assert_eq!(on_worker(&fixture.handle, |engine| engine.pending_count()), 0);

    on_worker(&fixture.handle, |engine| engine.discard_on_exit(false));
    let exits = drain(&fixture.events).iter().any(|e| matches!(e, UiEvent::Finished(Finished::ExitReady)));
    assert!(exits, "exit discard tells the UI to close");
}

#[test]
fn unused_ids_are_ignored_quietly() {
    let fixture = fixture();
    let stranger = Uuid::new_v4();
    on_worker(&fixture.handle, move |engine| engine.remove(stranger));
    on_worker(&fixture.handle, move |engine| engine.reorder(stranger, stranger));
    assert_eq!(on_worker(&fixture.handle, |engine| engine.pending_count()), 2);
}

fn entry_id(entry: &SeriesEntry) -> Uuid {
    match entry {
        SeriesEntry::Ok(summary) => summary.id,
        SeriesEntry::Damaged { id, .. } => *id,
    }
}
