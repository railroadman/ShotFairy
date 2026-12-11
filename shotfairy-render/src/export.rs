//! `WpfExportImageRenderer`: the annotated PNG written into an export package.

use std::collections::HashMap;
use std::io::Write;

use shotfairy_core::exporting::{labels_for_noted_annotations, ExportImageContext};
use shotfairy_core::models::{AnnotationFill, AnnotationItem, AnnotationKind, CaptureItem, NormalizedPoint};
use shotfairy_infra::export::ExportImageRenderer;
use shotfairy_infra::{InfraError, InfraResult};
use tiny_skia::Pixmap;
use uuid::Uuid;

use crate::blur;
use crate::color::{Accent, Color};
use crate::geometry::{self, ExportMargin, IntRect, Pt, Rect};
use crate::image::RgbaImage;
use crate::paint::{self, Pen};
use crate::text::{self, Face};

pub struct ExportRenderer {
    pub accent: Accent,
}

impl ExportRenderer {
    pub fn new(accent: Accent) -> Self {
        Self { accent }
    }
}

impl ExportImageRenderer for ExportRenderer {
    fn render(&self, capture: &CaptureItem, context: &ExportImageContext, destination: &mut dyn Write) -> InfraResult<()> {
        let bytes = std::fs::read(&context.source_image_path)?;
        let source = RgbaImage::decode_png(&bytes).map_err(|error| InfraError::Render(error.to_string()))?;
        let pixmap = render_capture(capture, &context.display_label, &source, &self.accent);
        let png = pixmap.encode_png().map_err(|error| InfraError::Render(error.to_string()))?;
        destination.write_all(&png)?;
        Ok(())
    }
}

/// `WpfExportImageRenderer.MarginsOf`
pub fn margins_of(capture: &CaptureItem, display_label: &str, width: u32, height: u32) -> ExportMargin {
    let labeled = labels_for_noted_annotations(display_label, capture);
    let badges = labeled.iter().filter(|noted| !noted.annotation.points.is_empty()).map(|noted| {
        let anchor = noted.annotation.points[0];
        (
            Pt::new(anchor.x * width as f64, anchor.y * height as f64),
            noted.annotation.note_offset.map(|o| Pt::new(o.x * width as f64, o.y * height as f64)),
            noted.display_label.as_str(),
        )
    });
    geometry::pixel_margins(badges, width as f64, height as f64)
}

fn is_blurred(item: &AnnotationItem) -> bool {
    item.kind == AnnotationKind::Blur || (item.kind == AnnotationKind::Rectangle && item.fill == AnnotationFill::Blur)
}

/// `AnnotationRules.InPaintOrder`: comments last.
pub fn in_paint_order<T>(marks: &[T], is_comment: impl Fn(&T) -> bool) -> Vec<&T> {
    marks.iter().filter(|mark| !is_comment(mark)).chain(marks.iter().filter(|mark| is_comment(mark))).collect()
}

/// `WpfExportImageRenderer.ApplyBlurAnnotations`
pub fn apply_blur_annotations(source: &RgbaImage, capture: &CaptureItem) -> RgbaImage {
    let mut image = source.clone();
    let (w, h) = (source.width as f64, source.height as f64);
    for item in capture.annotations.iter().filter(|a| is_blurred(a) && a.points.len() > 1) {
        let (p0, p1) = (item.points[0], item.points[1]);
        let x0 = ((p0.x.min(p1.x) * w).floor() as i32).clamp(0, source.width as i32);
        let y0 = ((p0.y.min(p1.y) * h).floor() as i32).clamp(0, source.height as i32);
        let x1 = ((p0.x.max(p1.x) * w).ceil() as i32).clamp(x0, source.width as i32);
        let y1 = ((p0.y.max(p1.y) * h).ceil() as i32).clamp(y0, source.height as i32);
        let region = IntRect::new(x0, y0, x1 - x0, y1 - y0);
        blur::apply(&mut image, region, blur::radius_for(region.width as f64, region.height as f64), item.shape);
    }
    image
}

/// Renders the capture with field margins, blur, marks and note badges.
pub fn render_capture(capture: &CaptureItem, display_label: &str, source: &RgbaImage, accent: &Accent) -> Pixmap {
    let (width, height) = (source.width, source.height);
    let margin = margins_of(capture, display_label, width, height);
    let origin = Pt::new(margin.left as f64, margin.top as f64);
    let total_w = (margin.left + width as i32 + margin.right).max(1) as u32;
    let total_h = (margin.top + height as i32 + margin.bottom).max(1) as u32;
    let mut pixmap = Pixmap::new(total_w, total_h).expect("export size");
    pixmap.fill(Color::FIELD.to_skia());
    let blurred = apply_blur_annotations(source, capture).to_pixmap();
    pixmap.draw_pixmap(
        margin.left,
        margin.top,
        blurred.as_ref(),
        &tiny_skia::PixmapPaint::default(),
        tiny_skia::Transform::identity(),
        None,
    );
    let labels: HashMap<Uuid, String> =
        labels_for_noted_annotations(display_label, capture).into_iter().map(|noted| (noted.annotation.id, noted.display_label)).collect();
    let ordered = in_paint_order(&capture.annotations, |mark| mark.kind == AnnotationKind::Comment);
    let map = |p: NormalizedPoint| Pt::new(origin.x + p.x * width as f64, origin.y + p.y * height as f64);
    for item in &ordered {
        draw_annotation(&mut pixmap, item, &map, item.kind != AnnotationKind::Blur);
    }
    for item in &ordered {
        if let Some(label) = labels.get(&item.id) {
            draw_note_badge(&mut pixmap, item, width, height, label, origin, accent);
        }
    }
    pixmap
}

fn draw_annotation(pixmap: &mut Pixmap, item: &AnnotationItem, map: &dyn Fn(NormalizedPoint) -> Pt, draw_shape: bool) {
    if item.points.is_empty() || !draw_shape {
        return;
    }
    let color = Color::parse(&item.stroke_color).unwrap_or(Color::BLACK);
    let participates = matches!(item.kind, AnnotationKind::Arrow | AnnotationKind::Rectangle | AnnotationKind::Freehand);
    let style = paint::pattern_for(participates, item.line_style);
    let pen = Pen::round(color, item.thickness, style);
    if item.kind.is_path() {
        let segments: Vec<Vec<Pt>> = item.get_path_segments().into_iter().map(|segment| segment.into_iter().map(map).collect()).collect();
        let Some(path) = paint::polylines(segments.iter().map(Vec::as_slice)) else { return };
        if item.kind == AnnotationKind::Highlight {
            paint::draw_highlight(pixmap, &path, color, item.thickness);
        } else {
            paint::stroke_path(pixmap, &path, &pen);
        }
        return;
    }
    if item.points.len() <= 1 {
        return;
    }
    let (a, b) = (map(item.points[0]), map(item.points[1]));
    let rect = Rect::from_points(a, b);
    match item.kind {
        AnnotationKind::Rectangle => {
            let fill_color = item.fill_color.as_deref().filter(|v| !v.trim().is_empty()).and_then(Color::parse);
            let outline = paint::outline_color(item.fill, color).map(|outline| Pen { color: outline, ..pen });
            paint::draw_box_shape(pixmap, paint::shape_fill(fill_color.unwrap_or(color), item.fill), outline.as_ref(), item.shape, rect, 1.0);
        }
        AnnotationKind::Redaction => {
            if let Some(path) = paint::rect_path(rect) {
                paint::fill_color_path(pixmap, &path, Color::BLACK);
            }
        }
        AnnotationKind::Text => text::draw(pixmap, &item.text, text::marks::clamp(item.font_size), Face::VariableText, color, a.x, a.y),
        AnnotationKind::Arrow => paint::draw_arrow(pixmap, a, b, color, item.thickness, &item.arrow_style, style),
        _ => {}
    }
}

/// `WpfExportImageRenderer.ExportBadge`
pub fn export_badge(item: &AnnotationItem, label: &str, width: u32, height: u32, origin: Pt) -> geometry::NoteBadge {
    let anchor = Pt::new(origin.x + item.points[0].x * width as f64, origin.y + item.points[0].y * height as f64);
    let offset = item.note_offset.map(|o| Pt::new(o.x * width as f64, o.y * height as f64)).unwrap_or_default();
    geometry::export_badge(anchor, label, offset, f64::NEG_INFINITY)
}

fn draw_note_badge(pixmap: &mut Pixmap, item: &AnnotationItem, width: u32, height: u32, label: &str, origin: Pt, accent: &Accent) {
    if item.points.is_empty() || label.is_empty() {
        return;
    }
    let badge = export_badge(item, label, width, height, origin);
    if item.note_offset.is_some() {
        let is_comment = item.kind == AnnotationKind::Comment;
        let scale = geometry::export_scale(label);
        let anchor = Pt::new(origin.x + item.points[0].x * width as f64, origin.y + item.points[0].y * height as f64);
        let bounds = if is_comment {
            Rect::from_points(anchor, anchor)
        } else {
            let all = item.get_path_segments().into_iter().flatten().chain(item.points.iter().copied());
            let points: Vec<Pt> = all.map(|p| Pt::new(origin.x + p.x * width as f64, origin.y + p.y * height as f64)).collect();
            Rect::bounding(points).unwrap_or_default()
        };
        if let Some((from, to)) = geometry::try_leader(bounds, badge, if is_comment { 5.0 * scale } else { 0.0 }) {
            paint::stroke_accent_line(pixmap, accent, from, to, geometry::export_leader_thickness(label));
        }
        if is_comment {
            paint::fill_accent_ellipse(pixmap, accent, anchor, 5.0 * scale);
            if let Some(path) = paint::ellipse_path(anchor, 5.0 * scale, 5.0 * scale) {
                paint::stroke_path(pixmap, &path, &Pen::new(Color::WHITE, 1.5 * scale));
            }
        }
    }
    paint::fill_accent_ellipse(pixmap, accent, badge.center, badge.radius);
    let size = text::measure(label, 13.0, Face::SegoeBold);
    text::draw(pixmap, label, 13.0, Face::SegoeBold, Color::WHITE, badge.center.x - size.width / 2.0, badge.center.y - size.height / 2.0);
}
