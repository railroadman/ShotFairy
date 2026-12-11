//! Runs the History window's egui code headlessly: a plain egui context draws the list, the open
//! series with its text fields, thumbnails and the confirmation dialog without a display.

use std::sync::Arc;

use eframe::egui::{self, Rect};
use shotfairy_app::engine::HistoryEvent;
use shotfairy_app::history_view::Confirm;
use shotfairy_app::history_window::{HistoryAction, HistoryWindow};
use shotfairy_app::theme::Theme;
use shotfairy_core::models::ShotFairySession;
use shotfairy_infra::history::{SeriesEntry, SeriesSummary};
use shotfairy_render::RgbaImage;
use uuid::Uuid;

use shotfairy_app::capture::Capture;

fn session() -> ShotFairySession {
    serde_json::from_str(include_str!("../../shotfairy-core/tests/fixtures/session.json").trim_start_matches('\u{feff}')).expect("fixture session")
}

fn summary(id: Uuid, title: &str, captures: usize) -> SeriesEntry {
    let now = shotfairy_core::json::utc_now();
    SeriesEntry::Ok(SeriesSummary {
        id,
        title: title.to_owned(),
        global_note: "note".into(),
        created_at_utc: now,
        modified_at_utc: now,
        revision: 1,
        capture_count: captures,
        note_count: 0,
        first_note: None,
        cover: None,
    })
}

/// One pass of the egui frame loop with no pointer input.
fn frame(ctx: &egui::Context, window: &mut HistoryWindow, theme: &Theme, actions: &mut Vec<HistoryAction>) {
    let work = Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1920.0, 1040.0));
    let _ = ctx.run(egui::RawInput::default(), |ctx| {
        actions.extend(window.show(ctx, theme, work));
    });
}

#[test]
fn empty_history_draws_without_actions() {
    let ctx = egui::Context::default();
    shotfairy_app::theme::install_fonts(&ctx);
    let theme = Theme::new("dark", "blue");
    let mut window = HistoryWindow::new();
    let mut actions = Vec::new();
    for _ in 0..3 {
        frame(&ctx, &mut window, &theme, &mut actions);
    }
    assert!(actions.is_empty(), "drawing alone never asks for anything");
}

#[test]
fn list_with_open_series_and_dialogs_draws() {
    let ctx = egui::Context::default();
    shotfairy_app::theme::install_fonts(&ctx);
    let theme = Theme::new("dawn", "blue");
    let mut window = HistoryWindow::new();

    let current = Uuid::new_v4();
    let archived = Uuid::new_v4();
    let damaged = Uuid::new_v4();
    let entries = vec![
        summary(current, "", 2),
        summary(archived, "Release shots", 1),
        SeriesEntry::Damaged { id: damaged, reason: "broken json".into() },
    ];
    window.state.apply(HistoryEvent::List { entries, current });

    let stored = session();
    let captures: Vec<Capture> = stored
        .captures
        .iter()
        .map(|core| Capture::from_core(core, Arc::new(RgbaImage::filled(40, 30, [90, 120, 200, 255]))))
        .collect();
    let mut opened = stored.clone();
    opened.id = archived;
    window.state.apply(HistoryEvent::Series { session: opened.clone(), captures: captures.clone() });
    window.state.selected = Some(archived);

    let mut actions = Vec::new();
    for _ in 0..3 {
        frame(&ctx, &mut window, &theme, &mut actions);
    }
    assert!(actions.is_empty());

    window.state.error = Some("disk full".into());
    window.state.confirm = Some(Confirm::DeleteSeries(archived));
    frame(&ctx, &mut window, &theme, &mut actions);
    window.state.confirm = Some(Confirm::DeleteCapture { series: archived, capture: opened.captures[0].id, last: false });
    frame(&ctx, &mut window, &theme, &mut actions);
    window.state.confirm = Some(Confirm::DeleteCapture { series: archived, capture: opened.captures[0].id, last: true });
    frame(&ctx, &mut window, &theme, &mut actions);
    assert!(actions.is_empty());

    window.set_hidden(true);
    window.focus(&ctx);
    window.set_hidden(false);
    let _ = window.take_pending_save();
}

#[test]
fn removing_the_open_series_clears_it_from_the_window() {
    let ctx = egui::Context::default();
    shotfairy_app::theme::install_fonts(&ctx);
    let theme = Theme::new("dark", "blue");
    let mut window = HistoryWindow::new();
    let id = Uuid::new_v4();
    window.state.apply(HistoryEvent::List { entries: vec![summary(id, "Only", 1)], current: Uuid::new_v4() });
    window.state.apply(HistoryEvent::Series { session: ShotFairySession { id, ..session() }, captures: Vec::new() });
    window.state.apply(HistoryEvent::Removed { id });
    assert!(window.state.open.is_none());
    let mut actions = Vec::new();
    frame(&ctx, &mut window, &theme, &mut actions);
    assert!(actions.is_empty());
}
