//! Editor-side annotation (`ShotFairy.App.AnnotationItem`): pixel coordinates and `EditorTool` kinds,
//! converted to and from the normalised core model.

use shotfairy_core::models::{AnnotationFill, AnnotationItem, AnnotationKind, AnnotationLineStyle, AnnotationShape, NormalizedPoint};
use uuid::Uuid;

use crate::color::Color;
use crate::geometry::{Pt, Rect};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum EditorTool {
    #[default]
    Select,
    Arrow,
    Line,
    Rectangle,
    Pen,
    Highlight,
    Text,
    Conceal,
    Blur,
    Crop,
    Comment,
    Eraser,
}

impl EditorTool {
    pub fn is_path(self) -> bool {
        matches!(self, EditorTool::Pen | EditorTool::Highlight)
    }

    /// `StrokePattern.Participates(EditorTool)`: Arrow, Line, Rectangle, Pen.
    pub fn takes_line_style(self) -> bool {
        matches!(self, EditorTool::Arrow | EditorTool::Line | EditorTool::Rectangle | EditorTool::Pen)
    }
}

pub const LINE_ARROW_STYLE: &str = "line";

#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    pub id: Uuid,
    pub kind: EditorTool,
    pub points: Vec<Pt>,
    pub additional_path_segments: Vec<Vec<Pt>>,
    pub color: Color,
    pub thickness: f64,
    pub label: String,
    pub parent_annotation_id: Option<Uuid>,
    pub arrow_style: String,
    pub note_offset: Option<Pt>,
    pub shape: AnnotationShape,
    pub fill: AnnotationFill,
    pub line_style: AnnotationLineStyle,
    pub fill_color: Option<Color>,
    pub font_size: f64,
    pub note: String,
    pub text: String,
    pub is_selected: bool,
}

impl Default for Mark {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4(),
            kind: EditorTool::Select,
            points: Vec::new(),
            additional_path_segments: Vec::new(),
            color: Color::DEFAULT_STROKE,
            thickness: 4.0,
            label: String::new(),
            parent_annotation_id: None,
            arrow_style: "straight".into(),
            note_offset: None,
            shape: AnnotationShape::Rectangle,
            fill: AnnotationFill::None,
            line_style: AnnotationLineStyle::Solid,
            fill_color: None,
            font_size: 20.0,
            note: String::new(),
            text: String::new(),
            is_selected: false,
        }
    }
}

fn normalize(p: Pt, width: f64, height: f64) -> NormalizedPoint {
    NormalizedPoint { x: (p.x / width).clamp(0.0, 1.0), y: (p.y / height).clamp(0.0, 1.0) }
}

impl Mark {
    pub fn new(kind: EditorTool) -> Self {
        Self { kind, ..Self::default() }
    }

    /// `DrawnArrowStyle`
    pub fn drawn_arrow_style(&self) -> &str {
        if self.kind == EditorTool::Line {
            LINE_ARROW_STYLE
        } else {
            &self.arrow_style
        }
    }

    /// `Points` followed by `AdditionalPathSegments`.
    pub fn path_segments(&self) -> impl Iterator<Item = &[Pt]> {
        std::iter::once(self.points.as_slice()).chain(self.additional_path_segments.iter().map(Vec::as_slice))
    }

    /// `AnnotationCanvas.BoundsOf`
    pub fn bounds(&self) -> Option<Rect> {
        if self.points.is_empty() {
            return None;
        }
        Rect::bounding(self.points.iter().copied().chain(self.additional_path_segments.iter().flatten().copied()))
    }

    /// `AnnotationCanvas.IsBlurred`
    pub fn is_blurred(&self) -> bool {
        self.kind == EditorTool::Blur || (self.kind == EditorTool::Rectangle && self.fill == AnnotationFill::Blur)
    }

    pub fn to_core(&self, image_width: u32, image_height: u32) -> AnnotationItem {
        let (w, h) = (image_width as f64, image_height as f64);
        let kind = match self.kind {
            EditorTool::Comment => AnnotationKind::Comment,
            EditorTool::Arrow | EditorTool::Line => AnnotationKind::Arrow,
            EditorTool::Rectangle => AnnotationKind::Rectangle,
            EditorTool::Pen => AnnotationKind::Freehand,
            EditorTool::Highlight => AnnotationKind::Highlight,
            EditorTool::Text => AnnotationKind::Text,
            EditorTool::Blur => AnnotationKind::Blur,
            _ => AnnotationKind::Rectangle,
        };
        AnnotationItem {
            id: self.id,
            kind,
            points: self.points.iter().map(|&p| normalize(p, w, h)).collect(),
            stroke_color: self.color.to_argb_hex(),
            thickness: self.thickness,
            text: self.text.clone(),
            note: self.note.clone(),
            parent_annotation_id: self.parent_annotation_id,
            arrow_style: self.drawn_arrow_style().to_owned(),
            note_offset: self.note_offset.map(|o| NormalizedPoint { x: o.x / w, y: o.y / h }),
            shape: self.shape,
            fill: self.fill,
            line_style: self.line_style,
            fill_color: self.fill_color.map(Color::to_argb_hex),
            legacy_has_outline: None,
            font_size: self.font_size,
            path_segments: if self.additional_path_segments.is_empty() {
                Vec::new()
            } else {
                self.path_segments().map(|segment| segment.iter().map(|&p| normalize(p, w, h)).collect()).collect()
            },
        }
    }

    pub fn from_core(item: &AnnotationItem, image_width: u32, image_height: u32) -> Self {
        let (w, h) = (image_width as f64, image_height as f64);
        let to_px = |p: &NormalizedPoint| Pt::new(p.x * w, p.y * h);
        let segments: Vec<Vec<Pt>> = item.get_path_segments().iter().map(|segment| segment.iter().map(to_px).collect()).collect();
        let is_redaction = item.kind == AnnotationKind::Redaction;
        let no_outline = item.kind == AnnotationKind::Rectangle && item.legacy_has_outline == Some(false);
        let color = Color::parse(&item.stroke_color).unwrap_or(Color::BLACK);
        let parsed_fill = item.fill_color.as_deref().filter(|v| !v.trim().is_empty()).and_then(Color::parse);
        Mark {
            id: item.id,
            kind: match item.kind {
                AnnotationKind::Comment => EditorTool::Comment,
                AnnotationKind::Arrow if item.arrow_style == LINE_ARROW_STYLE => EditorTool::Line,
                AnnotationKind::Arrow => EditorTool::Arrow,
                AnnotationKind::Rectangle => EditorTool::Rectangle,
                AnnotationKind::Freehand => EditorTool::Pen,
                AnnotationKind::Highlight => EditorTool::Highlight,
                AnnotationKind::Text => EditorTool::Text,
                AnnotationKind::Blur => EditorTool::Blur,
                _ => EditorTool::Rectangle,
            },
            points: segments.first().cloned().unwrap_or_else(|| item.points.iter().map(to_px).collect()),
            additional_path_segments: segments.into_iter().skip(1).collect(),
            color,
            thickness: item.thickness,
            label: String::new(),
            parent_annotation_id: item.parent_annotation_id,
            arrow_style: item.arrow_style.clone(),
            note_offset: item.note_offset.map(|o| Pt::new(o.x * w, o.y * h)),
            shape: item.shape,
            fill: if is_redaction || no_outline { AnnotationFill::Solid } else { item.fill },
            line_style: item.line_style,
            fill_color: if is_redaction { Some(Color::BLACK) } else { parsed_fill.or(no_outline.then_some(color)) },
            font_size: item.font_size,
            note: item.note.clone(),
            text: item.text.clone(),
            is_selected: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_round_trip() {
        let mut mark = Mark::new(EditorTool::Line);
        mark.points = vec![Pt::new(10.0, 20.0), Pt::new(50.0, 40.0)];
        mark.note = "n".into();
        let core = mark.to_core(100, 80);
        assert_eq!(core.kind, AnnotationKind::Arrow);
        assert_eq!(core.arrow_style, "line");
        assert_eq!(core.stroke_color, "#FF315CF5");
        let back = Mark::from_core(&core, 100, 80);
        assert_eq!(back.kind, EditorTool::Line);
        assert_eq!(back.points, mark.points);
    }
}
