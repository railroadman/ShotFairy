//! `AnnotationCanvas` drawing: marks mapped into a target rectangle (editor view or file render),
//! selection chrome, note badges and the blur cache. `render_annotated` is `RenderForFile`.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use shotfairy_core::models::AnnotationLineStyle;
use tiny_skia::{Pixmap, PixmapPaint, StrokeDash, Transform};
use uuid::Uuid;

use crate::blur;
use crate::color::{Accent, Color};
use crate::export::in_paint_order;
use crate::geometry::{self, resize, ExportMargin, IntRect, NoteBadge, Pt, Rect};
use crate::image::RgbaImage;
use crate::mark::{EditorTool, Mark};
use crate::paint::{self, Pen};
use crate::text::{self, Face};

/// How the image maps into the pixmap and which editor chrome to draw.
#[derive(Debug, Clone)]
pub struct CanvasView {
    pub image_width: u32,
    pub image_height: u32,
    /// Image rectangle in pixmap coordinates.
    pub target: Rect,
    pub accent: Accent,
    pub include_selection: bool,
    pub editing_text_id: Option<Uuid>,
    pub anchor_hover: Option<Uuid>,
}

impl CanvasView {
    pub fn scale(&self) -> f64 {
        self.target.width / self.image_width as f64
    }

    /// `ToDisplay`
    pub fn map(&self, p: Pt) -> Pt {
        Pt::new(
            self.target.x + p.x * self.target.width / self.image_width as f64,
            self.target.y + p.y * self.target.height / self.image_height as f64,
        )
    }

    /// `ToImage`
    pub fn unmap(&self, p: Pt) -> Pt {
        if self.target.width <= 0.0 || self.target.height <= 0.0 {
            return Pt::default();
        }
        Pt::new(
            (p.x - self.target.x) * self.image_width as f64 / self.target.width,
            (p.y - self.target.y) * self.image_height as f64 / self.target.height,
        )
    }

    /// `GetDisplayBounds`
    pub fn display_bounds(&self, mark: &Mark) -> Option<Rect> {
        mark.bounds().map(|b| Rect::from_points(self.map(b.top_left()), self.map(b.bottom_right())))
    }
}

/// `AnnotationCanvas.BadgeOf`
pub fn badge_of(mark: &Mark, view: &CanvasView) -> NoteBadge {
    let anchor = view.map(mark.points[0]);
    if mark.kind == EditorTool::Comment && mark.label.is_empty() {
        return NoteBadge { center: anchor, radius: 13.0 };
    }
    let offset = mark
        .note_offset
        .map(|o| Pt::new(o.x * view.target.width / view.image_width as f64, o.y * view.target.height / view.image_height as f64))
        .unwrap_or_default();
    geometry::screen_badge(anchor, &mark.label, offset)
}

/// `AnnotationCanvas.FieldMarginOf`
pub fn field_margin_of(marks: &[Mark], width: f64, height: f64) -> ExportMargin {
    if width <= 0.0 || height <= 0.0 {
        return ExportMargin::default();
    }
    geometry::pixel_margins(
        marks.iter().filter(|m| !m.label.is_empty() && !m.points.is_empty()).map(|m| (m.points[0], m.note_offset, m.label.as_str())),
        width,
        height,
    )
}

fn dash(thickness: f64) -> Option<StrokeDash> {
    // `DashStyles.Dash` = {2, 2} × thickness.
    StrokeDash::new(vec![2.0 * thickness as f32, 2.0 * thickness as f32], 0.0)
}

/// `AnnotationCanvas.DrawAnnotation`
pub fn draw_mark(pixmap: &mut Pixmap, mark: &Mark, view: &CanvasView, draw_shape: bool, draw_label: bool) {
    if mark.points.is_empty() {
        return;
    }
    let scale = view.scale();
    let thickness = 1.5f64.max(mark.thickness * scale);
    let style = paint::pattern_for(mark.kind.takes_line_style(), mark.line_style);
    let pen = Pen::round(mark.color, thickness, style);
    if draw_shape && mark.kind.is_path() {
        let segments: Vec<Vec<Pt>> = mark.path_segments().map(|segment| segment.iter().map(|&p| view.map(p)).collect()).collect();
        if let Some(path) = paint::polylines(segments.iter().map(Vec::as_slice)) {
            if view.include_selection && mark.is_selected {
                let halo = Pen::round(Color::argb(140, 255, 255, 255), thickness + 6.0, AnnotationLineStyle::Solid);
                paint::stroke_path(pixmap, &path, &halo);
            }
            if mark.kind == EditorTool::Highlight {
                paint::draw_highlight(pixmap, &path, mark.color, thickness);
            } else {
                paint::stroke_path(pixmap, &path, &pen);
            }
        }
    } else if draw_shape && mark.points.len() > 1 {
        let (a, b) = (view.map(mark.points[0]), view.map(mark.points[1]));
        let rect = Rect::from_points(a, b);
        match mark.kind {
            EditorTool::Rectangle => {
                let outline = paint::outline_color(mark.fill, mark.color).map(|color| Pen { color, ..pen });
                let fill = paint::shape_fill(mark.fill_color.unwrap_or(mark.color), mark.fill);
                paint::draw_box_shape(pixmap, fill, outline.as_ref(), mark.shape, rect, scale);
            }
            EditorTool::Blur => {
                paint::draw_box_shape(pixmap, Some(Color::argb(54, 255, 255, 255)), None, mark.shape, rect, scale);
                if let Some(path) = paint::box_shape_path(mark.shape, rect, scale) {
                    paint::stroke_accent_path(pixmap, &view.accent, &path, 1.5, None);
                }
            }
            EditorTool::Crop => {
                if let Some(path) = paint::rect_path(rect) {
                    paint::fill_color_path(pixmap, &path, view.accent.start.with_alpha(24));
                    paint::stroke_accent_path(pixmap, &view.accent, &path, 1.5, dash(1.5));
                }
            }
            EditorTool::Text => {
                if view.editing_text_id != Some(mark.id) {
                    text::draw(pixmap, &mark.text, text::marks::clamp(mark.font_size) * scale, Face::VariableText, mark.color, a.x, a.y);
                }
            }
            EditorTool::Arrow | EditorTool::Line => paint::draw_arrow(pixmap, a, b, mark.color, thickness, mark.drawn_arrow_style(), style),
            _ => {}
        }
    }
    if draw_label {
        draw_note_badge(pixmap, mark, view);
    }
    if view.include_selection && mark.is_selected && has_resize_handles(mark) {
        if let Some(bounds) = view.display_bounds(mark) {
            if let Some(path) = paint::rect_path(bounds) {
                paint::stroke_accent_path(pixmap, &view.accent, &path, 1.0, dash(1.0));
            }
            for corner in resize::corners(bounds) {
                let handle = Rect::xywh(corner.x - 4.0, corner.y - 4.0, 8.0, 8.0);
                if let Some(path) = paint::rect_path(handle) {
                    paint::fill_color_path(pixmap, &path, Color::WHITE);
                    paint::stroke_accent_path(pixmap, &view.accent, &path, 1.5, None);
                }
            }
        }
    }
}

/// `AnnotationCanvas.HasResizeHandles`: not for pen, highlight, text or comment.
pub fn has_resize_handles(mark: &Mark) -> bool {
    !matches!(mark.kind, EditorTool::Pen | EditorTool::Highlight | EditorTool::Text | EditorTool::Comment)
}

/// `AnnotationCanvas.DrawNoteBadge`
pub fn draw_note_badge(pixmap: &mut Pixmap, mark: &Mark, view: &CanvasView) {
    if mark.points.is_empty() || mark.label.is_empty() {
        return;
    }
    let badge = badge_of(mark, view);
    if mark.note_offset.is_some() {
        let is_comment = mark.kind == EditorTool::Comment;
        let anchor = view.map(mark.points[0]);
        let bounds = if is_comment { Rect::from_points(anchor, anchor) } else { view.display_bounds(mark).unwrap_or_default() };
        if let Some((from, to)) = geometry::try_leader(bounds, badge, if is_comment { 5.0 } else { 0.0 }) {
            paint::stroke_accent_line(pixmap, &view.accent, from, to, 1.0);
        }
    }
    paint::fill_accent_ellipse(pixmap, &view.accent, badge.center, badge.radius);
    if mark.kind == EditorTool::Comment && mark.note_offset.is_some() {
        let center = view.map(mark.points[0]);
        let radius = if view.include_selection && view.anchor_hover == Some(mark.id) { 7.0 } else { 5.0 };
        paint::fill_accent_ellipse(pixmap, &view.accent, center, radius);
        if let Some(path) = paint::ellipse_path(center, radius, radius) {
            paint::stroke_path(pixmap, &path, &Pen::new(Color::WHITE, 1.5));
        }
    }
    let size = text::measure(&mark.label, 11.0, Face::VariableTextSemiBold);
    text::draw(pixmap, &mark.label, 11.0, Face::VariableTextSemiBold, Color::WHITE, badge.center.x - size.width / 2.0, badge.center.y - size.height / 2.0);
}

/// `ApplyBlurAnnotations` with the hash-keyed cache of `AnnotationCanvas`.
#[derive(Default)]
pub struct BlurCache {
    key: Option<u64>,
    image: Option<RgbaImage>,
}

impl BlurCache {
    pub fn key(&self) -> Option<u64> {
        self.key
    }

    pub fn image(&self) -> Option<&RgbaImage> {
        self.image.as_ref()
    }

    pub fn invalidate(&mut self) {
        self.key = None;
        self.image = None;
    }

    /// Returns the cached blurred image; while `manipulating` a blurred mark the stale cache is reused.
    pub fn get(&mut self, source: &RgbaImage, source_id: u64, marks: &[Mark], manipulating_blur: bool) -> &RgbaImage {
        if manipulating_blur && self.image.is_some() {
            return self.image.as_ref().unwrap();
        }
        let mut hasher = DefaultHasher::new();
        source_id.hash(&mut hasher);
        for mark in marks.iter().filter(|m| m.is_blurred()) {
            mark.id.hash(&mut hasher);
            (mark.shape as u8).hash(&mut hasher);
            for p in &mark.points {
                p.x.to_bits().hash(&mut hasher);
                p.y.to_bits().hash(&mut hasher);
            }
        }
        let key = hasher.finish();
        if self.key != Some(key) || self.image.is_none() {
            self.image = Some(apply_blur_marks(source, marks));
            self.key = Some(key);
        }
        self.image.as_ref().unwrap()
    }
}

pub fn apply_blur_marks(source: &RgbaImage, marks: &[Mark]) -> RgbaImage {
    let mut image = source.clone();
    for mark in marks.iter().filter(|m| m.is_blurred() && m.points.len() > 1) {
        let region = IntRect::from_bounds(mark.bounds().unwrap_or_default(), source.width, source.height);
        if region.width > 0 && region.height > 0 {
            blur::apply(&mut image, region, blur::radius_for(region.width as f64, region.height as f64), mark.shape);
        }
    }
    image
}

/// Draws the (blurred) image scaled into `view.target`, then marks and badges.
pub fn draw_scene(pixmap: &mut Pixmap, blurred: &Pixmap, marks: &[Mark], view: &CanvasView, draw_blur_boxes: bool) {
    let sx = (view.target.width / view.image_width as f64) as f32;
    let sy = (view.target.height / view.image_height as f64) as f32;
    let device = paint::device_scale();
    let quality = if (sx * device - 1.0).abs() < 0.001 && (sy * device - 1.0).abs() < 0.001 {
        tiny_skia::FilterQuality::Nearest
    } else {
        tiny_skia::FilterQuality::Bilinear
    };
    let paint = PixmapPaint { quality, ..PixmapPaint::default() };
    pixmap.draw_pixmap(0, 0, blurred.as_ref(), &paint, Transform::from_row(sx, 0.0, 0.0, sy, view.target.x as f32, view.target.y as f32).post_scale(device, device), None);
    let ordered = in_paint_order(marks, |m| m.kind == EditorTool::Comment);
    for mark in &ordered {
        draw_mark(pixmap, mark, view, draw_blur_boxes || mark.kind != EditorTool::Blur, false);
    }
    for mark in &ordered {
        draw_note_badge(pixmap, mark, view);
    }
}

/// `AnnotationCanvas.RenderForFile` / `RenderAnnotated`: full resolution with the badge field.
pub fn render_annotated(image: &RgbaImage, marks: &[Mark], accent: Accent) -> Pixmap {
    let margin = field_margin_of(marks, image.width as f64, image.height as f64);
    let width = (margin.left + image.width as i32 + margin.right).max(1) as u32;
    let height = (margin.top + image.height as i32 + margin.bottom).max(1) as u32;
    let mut pixmap = Pixmap::new(width, height).expect("render size");
    if !margin.is_empty() {
        pixmap.fill(Color::FIELD.to_skia());
    }
    let view = CanvasView {
        image_width: image.width,
        image_height: image.height,
        target: Rect::xywh(margin.left as f64, margin.top as f64, image.width as f64, image.height as f64),
        accent,
        include_selection: false,
        editing_text_id: None,
        anchor_hover: None,
    };
    let blurred = apply_blur_marks(image, marks).to_pixmap();
    draw_scene(&mut pixmap, &blurred, marks, &view, false);
    pixmap
}
