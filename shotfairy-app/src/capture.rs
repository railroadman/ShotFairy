//! `ShotFairy.App.CaptureItem`: the strip's view model of one capture.

use std::sync::Arc;

use shotfairy_core::models::{CaptureItem as CoreCapture, CaptureKind};
use shotfairy_render::mark::Mark;
use shotfairy_render::RgbaImage;
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct Capture {
    pub id: Uuid,
    pub image: Arc<RgbaImage>,
    pub source_path: String,
    pub marks: Vec<Mark>,
    pub display_label: String,
    pub note: String,
    pub is_selected: bool,
    pub is_sent: bool,
    pub is_covered_below: bool,
    pub kind: CaptureKind,
    pub monitor_count: i32,
    pub title: String,
}

impl Capture {
    pub fn new(id: Uuid, image: Arc<RgbaImage>, source_path: String) -> Self {
        Self {
            id,
            image,
            source_path,
            marks: Vec::new(),
            display_label: "A".into(),
            note: String::new(),
            is_selected: false,
            is_sent: false,
            is_covered_below: false,
            kind: CaptureKind::Region,
            monitor_count: 0,
            title: String::new(),
        }
    }

    /// `NoteCount`: noted marks plus the capture note.
    pub fn note_count(&self) -> usize {
        self.marks.iter().filter(|m| !m.note.trim().is_empty()).count() + usize::from(!self.note.trim().is_empty())
    }

    pub fn set_monitor_count(&mut self, value: i32) {
        self.monitor_count = value.max(0);
    }

    /// `DeepClone(image)`
    pub fn deep_clone_with(&self, image: Arc<RgbaImage>) -> Self {
        Self { image, ..self.clone() }
    }

    pub fn to_core(&self) -> CoreCapture {
        let (w, h) = (self.image.width, self.image.height);
        CoreCapture {
            id: self.id,
            source_image_path: self.source_path.clone(),
            pixel_width: w as i32,
            pixel_height: h as i32,
            dpi_x: 96.0,
            dpi_y: 96.0,
            title: self.title.clone(),
            note: self.note.clone(),
            annotations: self.marks.iter().map(|m| m.to_core(w, h)).collect(),
            sent: self.is_sent,
            kind: self.kind,
            monitor_count: self.monitor_count,
        }
    }

    pub fn from_core(item: &CoreCapture, image: Arc<RgbaImage>) -> Self {
        let (w, h) = (image.width, image.height);
        Self {
            id: item.id,
            source_path: item.source_image_path.clone(),
            marks: item.annotations.iter().map(|a| Mark::from_core(a, w, h)).collect(),
            note: item.note.clone(),
            is_sent: item.sent,
            kind: item.kind,
            monitor_count: item.monitor_count.max(0),
            title: item.title.clone(),
            ..Self::new(item.id, image, item.source_image_path.clone())
        }
    }
}
