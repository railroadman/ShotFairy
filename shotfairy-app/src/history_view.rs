//! Pure logic of the History window: series title, window state and thumbnails.

use shotfairy_core::models::ShotFairySession;
use shotfairy_infra::history::{SeriesEntry, SeriesSummary};
use shotfairy_render::{Accent, RgbaImage};
use uuid::Uuid;

use crate::capture::Capture;
use crate::engine::HistoryEvent;

pub const TITLE_NOTE_CHARS: usize = 40;
pub const THUMB_WIDTH: u32 = 240;

/// Own title, else "dd.MM.yyyy HH:mm — <first 40 chars of first_note>", else just the date.
pub fn display_title<Tz: chrono::TimeZone>(summary: &SeriesSummary, local: &Tz) -> String
where
    Tz::Offset: std::fmt::Display,
{
    if !summary.title.is_empty() {
        return summary.title.clone();
    }
    let date = summary.created_at_utc.with_timezone(local).format("%d.%m.%Y %H:%M").to_string();
    let note = summary
        .first_note
        .as_deref()
        .map(|note| note.replace(['\r', '\n'], " ").chars().take(TITLE_NOTE_CHARS).collect::<String>())
        .unwrap_or_default();
    let note = note.trim();
    if note.is_empty() {
        date
    } else {
        format!("{date} \u{2014} {note}")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Confirm {
    DeleteSeries(Uuid),
    DeleteCapture { series: Uuid, capture: Uuid, last: bool },
}

impl Confirm {
    pub fn series(&self) -> Uuid {
        match self {
            Confirm::DeleteSeries(id) | Confirm::DeleteCapture { series: id, .. } => *id,
        }
    }
}

#[derive(Default)]
pub struct HistoryState {
    pub entries: Vec<SeriesEntry>,
    pub current: Uuid,
    pub selected: Option<Uuid>,
    pub open: Option<(ShotFairySession, Vec<Capture>)>,
    pub error: Option<String>,
    pub confirm: Option<Confirm>,
}

fn entry_id(entry: &SeriesEntry) -> Uuid {
    match entry {
        SeriesEntry::Ok(summary) => summary.id,
        SeriesEntry::Damaged { id, .. } => *id,
    }
}

impl HistoryState {
    pub fn apply(&mut self, event: HistoryEvent) {
        match event {
            HistoryEvent::List { entries, current } => {
                self.entries = entries;
                self.current = current;
                if let Some(selected) = self.selected {
                    if !self.entries.iter().any(|entry| entry_id(entry) == selected) {
                        self.selected = None;
                    }
                }
                if let Some((session, _)) = &self.open {
                    let id = session.id;
                    if !self.entries.iter().any(|entry| entry_id(entry) == id) {
                        self.open = None;
                    }
                }
                if let Some(series) = self.confirm.as_ref().map(Confirm::series) {
                    if !self.entries.iter().any(|entry| entry_id(entry) == series) {
                        self.confirm = None;
                    }
                }
            }
            HistoryEvent::Series { session, captures } => {
                // A reload of a series the user has already left (e.g. after saving its text) is stale.
                if self.selected.is_some_and(|selected| selected != session.id) {
                    return;
                }
                self.open = Some((session, captures));
                self.error = None;
            }
            HistoryEvent::Removed { id } => {
                if self.selected == Some(id) {
                    self.selected = None;
                }
                if self.confirm.as_ref().is_some_and(|confirm| confirm.series() == id) {
                    self.confirm = None;
                }
                if self.open.as_ref().is_some_and(|(session, _)| session.id == id) {
                    self.open = None;
                }
            }
            HistoryEvent::Error(message) => self.error = Some(message),
        }
    }

    pub fn is_current(&self, id: Uuid) -> bool {
        self.current == id
    }

    /// The series holds one stored capture (missing originals included), so deleting it deletes the series.
    pub fn is_last_capture(&self, series: Uuid) -> bool {
        self.entries.iter().any(|entry| matches!(entry, SeriesEntry::Ok(summary) if summary.id == series && summary.capture_count <= 1))
    }

    /// A series is open and it is not the current one.
    pub fn can_edit(&self) -> bool {
        self.open.as_ref().is_some_and(|(session, _)| !self.is_current(session.id))
    }
}

/// Thumbnail cache key; a new revision invalidates the old thumbnail.
#[derive(Hash, PartialEq, Eq, Clone, Copy)]
pub struct ThumbKey {
    pub series: Uuid,
    pub capture: Uuid,
    pub revision: i32,
}

/// Annotated capture scaled to `THUMB_WIDTH`, aspect ratio preserved.
pub fn render_thumb(capture: &Capture, accent: Accent) -> RgbaImage {
    let full = if capture.marks.is_empty() {
        (*capture.image).clone()
    } else {
        RgbaImage::from_pixmap(&shotfairy_render::canvas::render_annotated(&capture.image, &capture.marks, accent))
    };
    let height = ((full.height as f64 * THUMB_WIDTH as f64 / full.width.max(1) as f64).round() as u32).max(1);
    let source = ::image::RgbaImage::from_raw(full.width, full.height, full.data).expect("RGBA buffer size");
    let scaled = ::image::imageops::resize(&source, THUMB_WIDTH, height, ::image::imageops::FilterType::Triangle);
    RgbaImage::new(THUMB_WIDTH, height, scaled.into_raw())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use chrono::{TimeZone, Utc};

    use super::*;

    fn summary(title: &str, first_note: Option<&str>) -> SeriesSummary {
        let created = Utc.with_ymd_and_hms(2026, 12, 10, 9, 5, 0).unwrap().fixed_offset();
        SeriesSummary {
            id: Uuid::new_v4(),
            title: title.into(),
            global_note: String::new(),
            created_at_utc: created,
            modified_at_utc: created,
            revision: 0,
            capture_count: 1,
            note_count: 0,
            first_note: first_note.map(str::to_string),
            cover: None,
        }
    }

    fn session(id: Uuid) -> ShotFairySession {
        let mut session = ShotFairySession::create(Utc::now().fixed_offset());
        session.id = id;
        session
    }

    fn ok_entry(id: Uuid) -> SeriesEntry {
        let mut s = summary("", None);
        s.id = id;
        SeriesEntry::Ok(s)
    }

    #[test]
    fn own_title_wins() {
        assert_eq!(display_title(&summary("Bug", Some("note")), &Utc), "Bug");
    }

    #[test]
    fn empty_title_uses_date_and_note() {
        let s = summary("", Some("B\u{fc}tton does not respond after login and much more text"));
        assert_eq!(display_title(&s, &Utc), "10.12.2026 09:05 \u{2014} B\u{fc}tton does not respond after login and");
    }

    #[test]
    fn note_newlines_become_spaces_and_cut_at_char_boundary() {
        let s = summary("", Some("\u{e9}\n".repeat(60).as_str()));
        let title = display_title(&s, &Utc);
        let note = title.strip_prefix("10.12.2026 09:05 \u{2014} ").unwrap();
        assert_eq!(note.chars().count(), TITLE_NOTE_CHARS - 1);
        assert!(note.starts_with("\u{e9} \u{e9}"));
    }

    #[test]
    fn empty_title_without_note_is_date() {
        assert_eq!(display_title(&summary("", None), &Utc), "10.12.2026 09:05");
    }

    #[test]
    fn removed_event_clears_selection() {
        let x = Uuid::new_v4();
        let mut state = HistoryState { selected: Some(x), open: Some((session(x), vec![])), ..Default::default() };
        state.apply(HistoryEvent::Removed { id: x });
        assert_eq!(state.selected, None);
        assert!(state.open.is_none());
    }

    #[test]
    fn current_series_is_not_editable() {
        let x = Uuid::new_v4();
        let mut state = HistoryState { current: x, open: Some((session(x), vec![])), ..Default::default() };
        assert!(!state.can_edit());
        state.current = Uuid::new_v4();
        assert!(state.can_edit());
    }

    #[test]
    fn list_event_keeps_selection_if_present() {
        let x = Uuid::new_v4();
        let mut state = HistoryState { selected: Some(x), ..Default::default() };
        state.apply(HistoryEvent::List { entries: vec![ok_entry(x)], current: Uuid::nil() });
        assert_eq!(state.selected, Some(x));
        state.apply(HistoryEvent::List { entries: vec![ok_entry(Uuid::new_v4())], current: Uuid::nil() });
        assert_eq!(state.selected, None);
    }

    #[test]
    fn series_event_opens_and_clears_error() {
        let x = Uuid::new_v4();
        let mut state = HistoryState::default();
        state.apply(HistoryEvent::Error("boom".into()));
        assert_eq!(state.error.as_deref(), Some("boom"));
        state.apply(HistoryEvent::Series { session: session(x), captures: vec![] });
        assert!(state.error.is_none());
        assert_eq!(state.open.as_ref().map(|(s, _)| s.id), Some(x));
    }

    #[test]
    fn vanished_series_clears_pending_confirm() {
        let (x, y) = (Uuid::new_v4(), Uuid::new_v4());
        let mut state = HistoryState { confirm: Some(Confirm::DeleteSeries(x)), ..Default::default() };
        state.apply(HistoryEvent::Removed { id: y });
        assert_eq!(state.confirm, Some(Confirm::DeleteSeries(x)));
        state.apply(HistoryEvent::Removed { id: x });
        assert_eq!(state.confirm, None);

        state.confirm = Some(Confirm::DeleteCapture { series: x, capture: Uuid::new_v4(), last: false });
        state.apply(HistoryEvent::List { entries: vec![ok_entry(x), ok_entry(y)], current: Uuid::nil() });
        assert!(state.confirm.is_some());
        state.apply(HistoryEvent::List { entries: vec![ok_entry(y)], current: Uuid::nil() });
        assert_eq!(state.confirm, None);
    }

    #[test]
    fn last_capture_uses_the_stored_count_of_that_series() {
        let (x, y) = (Uuid::new_v4(), Uuid::new_v4());
        let mut two = summary("", None);
        two.id = y;
        two.capture_count = 2;
        let state = HistoryState { entries: vec![ok_entry(x), SeriesEntry::Ok(two)], ..Default::default() };
        assert!(state.is_last_capture(x));
        assert!(!state.is_last_capture(y));
        assert!(!state.is_last_capture(Uuid::new_v4()));
    }

    #[test]
    fn series_event_of_another_selection_is_ignored() {
        let (x, y) = (Uuid::new_v4(), Uuid::new_v4());
        let mut state = HistoryState { selected: Some(y), ..Default::default() };
        state.apply(HistoryEvent::Series { session: session(x), captures: vec![] });
        assert!(state.open.is_none());
        state.apply(HistoryEvent::Series { session: session(y), captures: vec![] });
        assert_eq!(state.open.as_ref().map(|(s, _)| s.id), Some(y));
    }

    #[test]
    fn thumb_keeps_aspect() {
        let capture = Capture::new(Uuid::new_v4(), Arc::new(RgbaImage::filled(1200, 600, [10, 20, 30, 255])), String::new());
        let thumb = render_thumb(&capture, Accent::FALLBACK);
        assert_eq!((thumb.width, thumb.height), (240, 120));
    }
}
