use chrono::Duration;
use shotfairy_core::editing::{self, crop, NormalizedRect, SessionHistory};
use shotfairy_core::exporting::{
    label_for_index, sent_after_edit, strip_labels, PromptGenerator, PromptWords,
};
use shotfairy_core::json::{parse_timestamp, Timestamp};
use shotfairy_core::models::*;
use shotfairy_core::validation::validate;
use shotfairy_core::CoreError;
use uuid::Uuid;

fn now() -> Timestamp {
    parse_timestamp("2026-10-19T09:20:05.9440402+00:00").unwrap()
}

fn point(x: f64, y: f64) -> NormalizedPoint {
    NormalizedPoint::new(x, y)
}

fn session_with(captures: Vec<CaptureItem>) -> ShotFairySession {
    let mut session = ShotFairySession::create(now());
    session.captures = captures;
    session
}

fn capture() -> CaptureItem {
    CaptureItem::create("source\\a.png", 100, 50)
}

fn noted(kind: AnnotationKind, points: Vec<NormalizedPoint>, note: &str) -> AnnotationItem {
    let mut item = AnnotationItem::create(kind, points);
    item.note = note.to_owned();
    item
}

#[test]
fn real_session_json_round_trips_byte_for_byte() {
    let original = include_str!("fixtures/session.json");
    let session: ShotFairySession = serde_json::from_str(original).unwrap();
    validate(&session).unwrap();
    assert_eq!(session.captures.len(), 2);
    assert_eq!(session.captures[1].annotations[0].kind, AnnotationKind::Arrow);
    let written = serde_json::to_string_pretty(&session).unwrap().replace('\n', "\r\n");
    assert_eq!(written, original.trim_end_matches(['\r', '\n']));
}

#[test]
fn legacy_has_outline_is_read_and_omitted_when_absent() {
    let mut item = AnnotationItem::create(AnnotationKind::Rectangle, [point(0.1, 0.1), point(0.2, 0.2)]);
    assert!(!serde_json::to_string(&item).unwrap().contains("hasOutline"));
    item.legacy_has_outline = Some(true);
    assert!(serde_json::to_string(&item).unwrap().contains("\"hasOutline\":true"));
    let minimal: AnnotationItem = serde_json::from_str(r#"{"id":"17380f93-da9d-4f82-9293-521c40d8539a","kind":"text"}"#).unwrap();
    assert_eq!(minimal.arrow_style, "straight");
    assert_eq!(minimal.font_size, 20.0);
}

#[test]
fn monitor_count_is_clamped_on_read() {
    let json = r#"{"id":"128de93a-d4d3-43a1-b020-7c5d3573e05b","sourceImagePath":"a.png","pixelWidth":1,"pixelHeight":1,"dpiX":96,"dpiY":96,"monitorCount":-3}"#;
    let item: CaptureItem = serde_json::from_str(json).unwrap();
    assert_eq!(item.monitor_count, 0);
}

#[test]
fn validation_rejects_escaping_paths_and_bad_points() {
    let mut bad_path = capture();
    bad_path.source_image_path = "..\\x.png".into();
    let err = validate(&session_with(vec![bad_path])).unwrap_err();
    assert_eq!(err, CoreError::invalid_data("Capture image paths must be relative and cannot escape the session directory."));

    let mut rooted = capture();
    rooted.source_image_path = "C:\\x.png".into();
    assert!(validate(&session_with(vec![rooted])).is_err());

    let mut out_of_range = capture();
    out_of_range.annotations.push(AnnotationItem::create(AnnotationKind::Arrow, [point(0.0, 0.0), point(1.2, 0.5)]));
    let err = validate(&session_with(vec![out_of_range])).unwrap_err();
    assert_eq!(err, CoreError::invalid_data("Annotation coordinates must be normalized to the [0, 1] image space."));

    let mut segments_on_arrow = capture();
    let mut arrow = AnnotationItem::create(AnnotationKind::Arrow, [point(0.0, 0.0), point(0.5, 0.5)]);
    arrow.path_segments = vec![vec![point(0.0, 0.0), point(0.1, 0.1)]];
    segments_on_arrow.annotations.push(arrow);
    assert!(validate(&session_with(vec![segments_on_arrow])).is_err());

    let mut session = session_with(vec![]);
    session.schema_version = 2;
    assert_eq!(validate(&session).unwrap_err(), CoreError::invalid_data("Unsupported session schema version: 2."));
}

#[test]
fn operations_bump_revision_and_skip_no_ops() {
    let session = session_with(vec![]);
    let later = now() + Duration::seconds(5);
    let first = capture();
    let second = capture();
    let added = editing::add_capture(&session, first.clone(), later).unwrap();
    assert_eq!(added.revision, 1);
    assert_eq!(added.modified_at_utc, later);
    let added = editing::add_capture(&added, second.clone(), later).unwrap();
    let moved = editing::move_capture(&added, second.id, 0, later).unwrap();
    assert_eq!(moved.captures[0].id, second.id);
    assert_eq!(moved.revision, 3);
    assert_eq!(editing::move_capture(&moved, second.id, 0, later).unwrap().revision, 3);
    assert_eq!(editing::update_global_note(&moved, "", later).unwrap().revision, 3);
    assert!(matches!(editing::move_capture(&moved, second.id, 2, later), Err(CoreError::ArgumentOutOfRange { .. })));
    let missing = Uuid::new_v4();
    assert_eq!(
        editing::remove_capture(&moved, missing, later).unwrap_err(),
        CoreError::KeyNotFound(format!("Capture {missing} does not exist in this session."))
    );
}

#[test]
fn history_undo_redo_restores_as_new_revision() {
    let start = session_with(vec![]);
    let mut history = SessionHistory::with_clock(start.clone(), Box::new(|| now() + Duration::seconds(60)));
    history.apply(|s| editing::add_capture(s, capture(), now())).unwrap();
    assert_eq!(history.current().revision, 1);
    history.apply(|s| editing::update_global_note(s, "", now())).unwrap();
    assert!(!history.can_redo());
    assert!(history.undo());
    assert_eq!(history.current().captures.len(), 0);
    assert_eq!(history.current().revision, 2);
    assert!(history.redo());
    assert_eq!(history.current().captures.len(), 1);
    assert_eq!(history.current().revision, 3);
    assert!(!history.redo());
}

#[test]
fn crop_clips_and_removes_annotations() {
    let mut source = capture();
    let arrow = AnnotationItem::create(AnnotationKind::Arrow, [point(0.0, 0.5), point(1.0, 0.5)]);
    let outside = AnnotationItem::create(AnnotationKind::Rectangle, [point(0.0, 0.0), point(0.1, 0.1)]);
    let mut child = noted(AnnotationKind::Comment, vec![point(0.4, 0.4), point(0.6, 0.6)], "n");
    child.parent_annotation_id = Some(outside.id);
    child.note_offset = Some(point(0.1, 0.2));
    let mut freehand = AnnotationItem::create(
        AnnotationKind::Freehand,
        [point(0.3, 0.3), point(0.7, 0.3), point(0.9, 0.9), point(0.3, 0.7)],
    );
    freehand.path_segments = Vec::new();
    source.annotations = vec![arrow.clone(), outside.clone(), child.clone(), freehand.clone()];

    let result = crop(&source, NormalizedRect::new(0.25, 0.25, 0.5, 0.5), "source\\c.png", 50, 25).unwrap();
    assert_eq!(result.removed_annotation_ids, vec![outside.id]);
    let cropped = &result.cropped_capture;
    assert_eq!(cropped.pixel_width, 50);
    assert_eq!(cropped.annotations[0].points, vec![point(0.0, 0.5), point(1.0, 0.5)]);
    assert_eq!(cropped.annotations[1].parent_annotation_id, None);
    assert_eq!(cropped.annotations[1].note_offset, Some(point(0.2, 0.4)));
    let path = &cropped.annotations[2];
    let first = path.points[0];
    assert!((first.x - 0.1).abs() < 1e-9 && (first.y - 0.1).abs() < 1e-9);
    assert!(!path.path_segments.is_empty(), "freehand leaving and re-entering splits into runs");

    assert!(matches!(
        crop(&source, NormalizedRect::new(0.5, 0.5, 0.6, 0.1), "c.png", 1, 1),
        Err(CoreError::ArgumentOutOfRange { .. })
    ));
    assert!(matches!(crop(&source, NormalizedRect::new(0.0, 0.0, 0.5, 0.5), "..\\c.png", 1, 1), Err(CoreError::Argument { .. })));
}

#[test]
fn labels_are_bijective_base_26() {
    assert_eq!(label_for_index(0), "A");
    assert_eq!(label_for_index(25), "Z");
    assert_eq!(label_for_index(26), "AA");
    assert_eq!(label_for_index(701), "ZZ");
    assert_eq!(label_for_index(702), "AAA");
    assert_eq!(strip_labels(&[false, true, false]), vec![Some("A".into()), None, Some("B".into())]);
}

#[test]
fn prompt_matches_original_format() {
    let mut first = capture();
    first.title = "Login".into();
    first.note = "fix it".into();
    let region = noted(AnnotationKind::Rectangle, vec![point(0.1, 0.1), point(0.2, 0.2)], "button");
    let mut child = noted(AnnotationKind::Arrow, vec![point(0.1, 0.1), point(0.2, 0.2)], "too small");
    child.parent_annotation_id = Some(region.id);
    first.annotations = vec![region, AnnotationItem::create(AnnotationKind::Arrow, [point(0.0, 0.0), point(0.1, 0.1)]), child];
    let mut second = capture();
    second.kind = CaptureKind::Fullscreen;
    let third = capture();
    let mut session = session_with(vec![first, second, third]);
    session.global_note = "Overall".into();

    let ru = PromptGenerator::new(None, None).generate(&session).unwrap();
    assert_eq!(
        ru,
        "Общее пожелание:\nOverall\n\nСнимок A — Login.\nКомментарий к снимку:\nfix it\nA1: button\nA2: too small (к области A1)\n\nСнимок B — весь экран."
    );
    let en = PromptGenerator::new(None, Some(PromptWords::for_language(Some("en")))).generate(&session).unwrap();
    assert!(en.starts_with("General note:\nOverall\n\nCapture A — Login.\nCapture comment:"));
    assert!(en.ends_with("Capture B — whole screen."));

    let mut single = session_with(vec![capture()]);
    single.captures[0].note = "x".into();
    assert_eq!(PromptGenerator::new(Some("1"), None).generate(&single).unwrap(), "Снимок 1.\nКомментарий к снимку:\nx");
}

#[test]
fn sent_survives_only_flag_free_edits() {
    let mut before = capture();
    before.sent = true;
    let mut after = before.clone();
    after.sent = false;
    assert!(sent_after_edit(&before, &after));
    after.note = "changed".into();
    assert!(!sent_after_edit(&before, &after));
    before.sent = false;
    assert!(!sent_after_edit(&before, &before.clone()));
}
