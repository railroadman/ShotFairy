//! Session model (ShotFairy.Core.Models). JSON shape matches `ShotFairyJson.Options`:
//! camelCase properties, camelCase enum strings, property order as declared in C#.

use serde::{Deserialize, Deserializer, Serialize};
use uuid::Uuid;

use crate::json::{self, Timestamp};

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct NormalizedPoint {
    #[serde(with = "json::number")]
    pub x: f64,
    #[serde(with = "json::number")]
    pub y: f64,
}

impl NormalizedPoint {
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AnnotationKind {
    #[default]
    Arrow,
    Rectangle,
    Highlight,
    Freehand,
    Text,
    Redaction,
    Blur,
    Comment,
}

impl AnnotationKind {
    /// Highlight and Freehand carry polyline paths (`(uint)(kind - 2) <= 1` in C#).
    pub fn is_path(self) -> bool {
        matches!(self, AnnotationKind::Highlight | AnnotationKind::Freehand)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AnnotationShape {
    #[default]
    Rectangle,
    Rounded,
    Ellipse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AnnotationLineStyle {
    #[default]
    Solid,
    Dashed,
    Dotted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AnnotationFill {
    #[default]
    None,
    Solid,
    Translucent,
    Blur,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CaptureKind {
    #[default]
    Region,
    Fullscreen,
    Import,
}

pub const DEFAULT_STROKE_COLOR: &str = "#FF3B30";
pub const DEFAULT_ARROW_STYLE: &str = "straight";
pub const DEFAULT_FONT_SIZE: f64 = 20.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AnnotationItem {
    pub id: Uuid,
    pub kind: AnnotationKind,
    pub points: Vec<NormalizedPoint>,
    pub stroke_color: String,
    #[serde(with = "json::number")]
    pub thickness: f64,
    pub text: String,
    pub note: String,
    pub parent_annotation_id: Option<Uuid>,
    pub arrow_style: String,
    pub note_offset: Option<NormalizedPoint>,
    pub shape: AnnotationShape,
    pub fill: AnnotationFill,
    pub line_style: AnnotationLineStyle,
    pub fill_color: Option<String>,
    #[serde(rename = "hasOutline", skip_serializing_if = "Option::is_none")]
    pub legacy_has_outline: Option<bool>,
    #[serde(with = "json::number")]
    pub font_size: f64,
    pub path_segments: Vec<Vec<NormalizedPoint>>,
}

impl Default for AnnotationItem {
    fn default() -> Self {
        Self {
            id: Uuid::nil(),
            kind: AnnotationKind::Arrow,
            points: Vec::new(),
            stroke_color: String::new(),
            thickness: 0.0,
            text: String::new(),
            note: String::new(),
            parent_annotation_id: None,
            arrow_style: DEFAULT_ARROW_STYLE.to_owned(),
            note_offset: None,
            shape: AnnotationShape::Rectangle,
            fill: AnnotationFill::None,
            line_style: AnnotationLineStyle::Solid,
            fill_color: None,
            legacy_has_outline: None,
            font_size: DEFAULT_FONT_SIZE,
            path_segments: Vec::new(),
        }
    }
}

impl AnnotationItem {
    /// `AnnotationItem.Create` with the C# defaults (`#FF3B30`, thickness 3).
    pub fn create(kind: AnnotationKind, points: impl IntoIterator<Item = NormalizedPoint>) -> Self {
        Self::create_with(kind, points, DEFAULT_STROKE_COLOR, 3.0, None, None)
    }

    pub fn create_with(
        kind: AnnotationKind,
        points: impl IntoIterator<Item = NormalizedPoint>,
        stroke_color: &str,
        thickness: f64,
        text: Option<&str>,
        note: Option<&str>,
    ) -> Self {
        Self {
            id: Uuid::new_v4(),
            kind,
            points: points.into_iter().collect(),
            stroke_color: stroke_color.to_owned(),
            thickness,
            text: text.unwrap_or_default().to_owned(),
            note: note.unwrap_or_default().to_owned(),
            ..Self::default()
        }
    }

    /// Path segments, or the points as a single segment when no segments are stored.
    pub fn get_path_segments(&self) -> Vec<Vec<NormalizedPoint>> {
        if !self.path_segments.is_empty() {
            self.path_segments.clone()
        } else if !self.points.is_empty() {
            vec![self.points.clone()]
        } else {
            Vec::new()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CaptureItem {
    pub id: Uuid,
    pub source_image_path: String,
    pub pixel_width: i32,
    pub pixel_height: i32,
    #[serde(with = "json::number")]
    pub dpi_x: f64,
    #[serde(with = "json::number")]
    pub dpi_y: f64,
    pub title: String,
    pub note: String,
    pub annotations: Vec<AnnotationItem>,
    pub sent: bool,
    pub kind: CaptureKind,
    #[serde(deserialize_with = "non_negative")]
    pub monitor_count: i32,
}

impl Default for CaptureItem {
    fn default() -> Self {
        Self {
            id: Uuid::nil(),
            source_image_path: String::new(),
            pixel_width: 0,
            pixel_height: 0,
            dpi_x: 0.0,
            dpi_y: 0.0,
            title: String::new(),
            note: String::new(),
            annotations: Vec::new(),
            sent: false,
            kind: CaptureKind::Region,
            monitor_count: 0,
        }
    }
}

fn non_negative<'de, D: Deserializer<'de>>(deserializer: D) -> Result<i32, D::Error> {
    Ok(i32::deserialize(deserializer)?.max(0))
}

impl CaptureItem {
    /// `CaptureItem.Create` (DPI defaults to 96).
    pub fn create(source_image_path: &str, pixel_width: i32, pixel_height: i32) -> Self {
        Self::create_with(source_image_path, pixel_width, pixel_height, 96.0, 96.0, None, None)
    }

    pub fn create_with(
        source_image_path: &str,
        pixel_width: i32,
        pixel_height: i32,
        dpi_x: f64,
        dpi_y: f64,
        title: Option<&str>,
        note: Option<&str>,
    ) -> Self {
        Self {
            id: Uuid::new_v4(),
            source_image_path: source_image_path.to_owned(),
            pixel_width,
            pixel_height,
            dpi_x,
            dpi_y,
            title: title.unwrap_or_default().to_owned(),
            note: note.unwrap_or_default().to_owned(),
            ..Self::default()
        }
    }

    /// `MonitorCount` init accessor clamps to zero.
    pub fn with_monitor_count(mut self, count: i32) -> Self {
        self.monitor_count = count.max(0);
        self
    }
}

pub const CURRENT_SCHEMA_VERSION: i32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShotFairySession {
    pub id: Uuid,
    pub schema_version: i32,
    #[serde(with = "json::timestamp")]
    pub created_at_utc: Timestamp,
    #[serde(with = "json::timestamp")]
    pub modified_at_utc: Timestamp,
    pub revision: i32,
    #[serde(default)]
    pub global_note: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(default)]
    pub selected_target_profile_id: Option<String>,
    #[serde(default)]
    pub captures: Vec<CaptureItem>,
}

impl ShotFairySession {
    pub fn create(now_utc: Timestamp) -> Self {
        Self {
            id: Uuid::new_v4(),
            schema_version: CURRENT_SCHEMA_VERSION,
            created_at_utc: now_utc,
            modified_at_utc: now_utc,
            revision: 0,
            global_note: String::new(),
            title: String::new(),
            selected_target_profile_id: None,
            captures: Vec::new(),
        }
    }
}
