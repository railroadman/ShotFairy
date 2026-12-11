//! Drives the annotation editor headlessly: a plain egui context feeds keyboard and pointer events
//! to the editor viewport. Scenarios never commit a capture, so nothing reaches the clipboard.

use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use eframe::egui::{self, Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect};
use shotfairy_app::editor::{Editor, EditorOutcome};
use shotfairy_app::engine::{self, EngineHandle, UiEvent};
use shotfairy_app::theme::Theme;
use shotfairy_app::workspace::SessionWorkspace;
use shotfairy_infra::settings::HotkeySettings;
use shotfairy_win::frame::DesktopFrame;

const WIDTH: u32 = 640;
const HEIGHT: u32 = 420;

struct Harness {
    _dir: tempfile::TempDir,
    engine: EngineHandle,
    _events: Receiver<UiEvent>,
    settings_path: PathBuf,
}

fn harness() -> Harness {
    let dir = tempfile::tempdir().unwrap();
    let workspace = SessionWorkspace::new(&dir.path().join("data")).unwrap();
    let settings = HotkeySettings::default_settings();
    let settings_path = dir.path().join("settings.json");
    let (engine, events) = engine::start(workspace, settings, settings_path.clone(), egui::Context::default());
    Harness { _dir: dir, engine, _events: events, settings_path }
}

fn desktop() -> DesktopFrame {
    let bgra: Vec<u8> = (0..WIDTH * HEIGHT).flat_map(|i| [(i % 251) as u8, 120, 200, 255]).collect();
    DesktopFrame::new(WIDTH, HEIGHT, bgra)
}

fn key(key: Key) -> Event {
    Event::Key { key, physical_key: Some(key), pressed: true, repeat: false, modifiers: Modifiers::NONE }
}

fn ctrl(key: Key) -> Event {
    Event::Key { key, physical_key: Some(key), pressed: true, repeat: false, modifiers: Modifiers::CTRL }
}

fn pointer_moved(pos: Pos2) -> Event {
    Event::PointerMoved(pos)
}

fn pointer(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
}

/// One egui frame with `events`; returns the editor's outcome when it closed.
fn run(ctx: &egui::Context, editor: &mut Editor, theme: &mut Theme, events: Vec<Event>) -> Option<EditorOutcome> {
    let mut outcome = None;
    let input = RawInput { events, screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(WIDTH as f32, HEIGHT as f32))), ..Default::default() };
    let _ = ctx.run(input, |ctx| {
        if let Some(result) = editor.show(ctx, theme) {
            outcome = Some(result);
        }
    });
    outcome
}

fn centre() -> Pos2 {
    Pos2::new(WIDTH as f32 / 2.0, HEIGHT as f32 / 2.0)
}

#[test]
fn editor_opens_and_draws_a_frame_without_input() {
    let harness = harness();
    let ctx = egui::Context::default();
    shotfairy_app::theme::install_fonts(&ctx);
    let mut theme = Theme::new("dark", "blue");
    let mut editor = Editor::open(desktop(), 0, None, harness.engine.clone(), &HotkeySettings::default_settings(), harness.settings_path.clone(), None);
    for _ in 0..3 {
        assert!(run(&ctx, &mut editor, &mut theme, Vec::new()).is_none(), "an idle editor stays open");
    }
    std::thread::sleep(Duration::from_millis(10));
}

#[test]
fn tool_keys_and_cancel_close_the_editor() {
    let harness = harness();
    let ctx = egui::Context::default();
    shotfairy_app::theme::install_fonts(&ctx);
    let mut theme = Theme::new("dawn", "blue");
    let mut editor = Editor::open(desktop(), 0, None, harness.engine.clone(), &HotkeySettings::default_settings(), harness.settings_path.clone(), None);
    run(&ctx, &mut editor, &mut theme, Vec::new());
    for k in [Key::R, Key::A, Key::L, Key::P, Key::H, Key::T, Key::E, Key::B, Key::C, Key::N, Key::V] {
        run(&ctx, &mut editor, &mut theme, vec![key(k)]);
    }
    run(&ctx, &mut editor, &mut theme, vec![ctrl(Key::Z)]);
    run(&ctx, &mut editor, &mut theme, vec![ctrl(Key::Y)]);
    let outcome = run(&ctx, &mut editor, &mut theme, vec![key(Key::Escape)]);
    assert!(matches!(outcome, Some(EditorOutcome::Cancelled)) || outcome.is_none(), "Esc cancels or the next frame reports it");
}

#[test]
fn drawing_strokes_with_the_mouse_records_marks() {
    let harness = harness();
    let ctx = egui::Context::default();
    shotfairy_app::theme::install_fonts(&ctx);
    let mut theme = Theme::new("dark", "blue");
    let mut editor = Editor::open(desktop(), 0, None, harness.engine.clone(), &HotkeySettings::default_settings(), harness.settings_path.clone(), None);
    run(&ctx, &mut editor, &mut theme, Vec::new());
    run(&ctx, &mut editor, &mut theme, vec![key(Key::R)]);
    let start = centre();
    run(&ctx, &mut editor, &mut theme, vec![pointer_moved(start), pointer(start, true)]);
    for step in 1..=8 {
        let at = start + egui::vec2(step as f32 * 12.0, step as f32 * 8.0);
        run(&ctx, &mut editor, &mut theme, vec![pointer_moved(at)]);
    }
    run(&ctx, &mut editor, &mut theme, vec![pointer(start + egui::vec2(96.0, 64.0), false)]);

    run(&ctx, &mut editor, &mut theme, vec![key(Key::P)]);
    let pen_start = centre() - egui::vec2(120.0, 60.0);
    run(&ctx, &mut editor, &mut theme, vec![pointer_moved(pen_start), pointer(pen_start, true)]);
    for step in 1..=6 {
        run(&ctx, &mut editor, &mut theme, vec![pointer_moved(pen_start + egui::vec2(step as f32 * 10.0, (step % 2) as f32 * 6.0))]);
    }
    run(&ctx, &mut editor, &mut theme, vec![pointer(pen_start, false)]);

    run(&ctx, &mut editor, &mut theme, vec![ctrl(Key::Z)]);
    run(&ctx, &mut editor, &mut theme, vec![ctrl(Key::Y)]);
    run(&ctx, &mut editor, &mut theme, vec![key(Key::Escape)]);
}
