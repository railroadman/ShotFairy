//! Drawing primitives with WPF pen semantics on tiny-skia: stroke patterns (`StrokePattern`),
//! box shapes (`DrawBoxShape`), arrows (`ArrowDrawing.Draw`) and highlight strokes.

use shotfairy_core::models::{AnnotationFill, AnnotationLineStyle, AnnotationShape};
use tiny_skia::{FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Shader, Stroke, StrokeDash, Transform};

use crate::color::{Accent, Color};
use crate::geometry::{arrow_control_point, Pt, Rect};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cap {
    Flat,
    Round,
    Square,
}

/// WPF `Pen`: brush, thickness, caps, join and dash pattern (in multiples of thickness).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pen {
    pub color: Color,
    pub thickness: f64,
    pub cap: Cap,
    pub join: LineJoin,
    pub line_style: AnnotationLineStyle,
}

impl Pen {
    pub fn new(color: Color, thickness: f64) -> Self {
        Self { color, thickness, cap: Cap::Flat, join: LineJoin::Miter, line_style: AnnotationLineStyle::Solid }
    }

    /// Round caps and joins, as the annotation pens use.
    pub fn round(color: Color, thickness: f64, line_style: AnnotationLineStyle) -> Self {
        Self { color, thickness, cap: Cap::Round, join: LineJoin::Round, line_style }
    }

    fn stroke(&self) -> Stroke {
        let width = self.thickness as f32;
        let (cap, dash) = match self.line_style {
            AnnotationLineStyle::Solid => (self.cap, None),
            // Dashes use flat dash caps; dots are zero-length dashes with round caps.
            AnnotationLineStyle::Dashed => (Cap::Flat, StrokeDash::new(vec![3.0 * width, 2.0 * width], 0.0)),
            AnnotationLineStyle::Dotted => (Cap::Round, StrokeDash::new(vec![0.0001, 2.0 * width], 0.0)),
        };
        Stroke {
            width,
            line_cap: match cap {
                Cap::Flat => LineCap::Butt,
                Cap::Round => LineCap::Round,
                Cap::Square => LineCap::Square,
            },
            line_join: self.join,
            dash,
            ..Stroke::default()
        }
    }
}

thread_local! {
    static DEVICE_SCALE: std::cell::Cell<f32> = const { std::cell::Cell::new(1.0) };
}

/// Pixels per drawing unit while `with_device_scale` runs (1 otherwise).
pub fn device_scale() -> f32 {
    DEVICE_SCALE.with(std::cell::Cell::get)
}

pub fn device_transform() -> Transform {
    let scale = device_scale();
    Transform::from_scale(scale, scale)
}

/// Draws in units of `scale` pixels: lets the editor lay out in DIPs and rasterise at device pixels.
pub fn with_device_scale<R>(scale: f32, draw: impl FnOnce() -> R) -> R {
    let previous = DEVICE_SCALE.with(|cell| cell.replace(scale));
    let result = draw();
    DEVICE_SCALE.with(|cell| cell.set(previous));
    result
}

/// `StrokePattern.Participates(AnnotationKind)`: only arrows, rectangles and pens can be dashed.
pub fn pattern_for(participates: bool, style: AnnotationLineStyle) -> AnnotationLineStyle {
    if participates {
        style
    } else {
        AnnotationLineStyle::Solid
    }
}

fn paint(color: Color) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color(color.to_skia());
    paint.anti_alias = true;
    paint
}

pub fn shader_paint(shader: Shader<'static>) -> Paint<'static> {
    Paint { shader, anti_alias: true, ..Paint::default() }
}

pub fn stroke_path(pixmap: &mut Pixmap, path: &Path, pen: &Pen) {
    if pen.thickness <= 0.0 || pen.color.a == 0 {
        return;
    }
    pixmap.stroke_path(path, &paint(pen.color), &pen.stroke(), device_transform(), None);
}

pub fn stroke_path_with_opacity(pixmap: &mut Pixmap, path: &Path, pen: &Pen, opacity: f64) {
    let color = pen.color.with_alpha((pen.color.a as f64 * opacity).round() as u8);
    stroke_path(pixmap, path, &Pen { color, ..*pen });
}

pub fn fill_path(pixmap: &mut Pixmap, path: &Path, paint: &Paint) {
    pixmap.fill_path(path, paint, FillRule::Winding, device_transform(), None);
}

pub fn line(from: Pt, to: Pt) -> Option<Path> {
    let mut builder = PathBuilder::new();
    builder.move_to(from.x as f32, from.y as f32);
    builder.line_to(to.x as f32, to.y as f32);
    builder.finish()
}

/// `AnnotationCanvas.StrokeGeometry`: one open figure per segment with ≥ 2 points.
pub fn polylines<'a>(segments: impl IntoIterator<Item = &'a [Pt]>) -> Option<Path> {
    let mut builder = PathBuilder::new();
    for segment in segments.into_iter().filter(|points| points.len() > 1) {
        builder.move_to(segment[0].x as f32, segment[0].y as f32);
        for point in &segment[1..] {
            builder.line_to(point.x as f32, point.y as f32);
        }
    }
    builder.finish()
}

pub fn rect_path(rect: Rect) -> Option<Path> {
    let r = tiny_skia::Rect::from_xywh(rect.x as f32, rect.y as f32, rect.width.max(0.0) as f32, rect.height.max(0.0) as f32)?;
    Some(PathBuilder::from_rect(r))
}

pub fn ellipse_path(center: Pt, rx: f64, ry: f64) -> Option<Path> {
    let r = tiny_skia::Rect::from_xywh((center.x - rx) as f32, (center.y - ry) as f32, (rx * 2.0) as f32, (ry * 2.0) as f32)?;
    PathBuilder::from_oval(r)
}

pub fn rounded_rect_path(rect: Rect, radius: f64) -> Option<Path> {
    let r = radius.min(rect.width / 2.0).min(rect.height / 2.0).max(0.0);
    if r <= 0.0 {
        return rect_path(rect);
    }
    const K: f64 = 0.552_284_749_8;
    let (l, t, rt, b) = (rect.left(), rect.top(), rect.right(), rect.bottom());
    let mut p = PathBuilder::new();
    let f = |v: f64| v as f32;
    p.move_to(f(l + r), f(t));
    p.line_to(f(rt - r), f(t));
    p.cubic_to(f(rt - r + r * K), f(t), f(rt), f(t + r - r * K), f(rt), f(t + r));
    p.line_to(f(rt), f(b - r));
    p.cubic_to(f(rt), f(b - r + r * K), f(rt - r + r * K), f(b), f(rt - r), f(b));
    p.line_to(f(l + r), f(b));
    p.cubic_to(f(l + r - r * K), f(b), f(l), f(b - r + r * K), f(l), f(b - r));
    p.line_to(f(l), f(t + r));
    p.cubic_to(f(l), f(t + r - r * K), f(l + r - r * K), f(t), f(l + r), f(t));
    p.close();
    p.finish()
}

/// Path of a box shape; `scale` shrinks the rounded corner radius with the view.
pub fn box_shape_path(shape: AnnotationShape, rect: Rect, scale: f64) -> Option<Path> {
    match shape {
        AnnotationShape::Ellipse => ellipse_path(rect.center(), rect.width / 2.0, rect.height / 2.0),
        AnnotationShape::Rounded => {
            let radius = (14.0 * scale).min(rect.width.min(rect.height) / 4.0);
            rounded_rect_path(rect, radius)
        }
        AnnotationShape::Rectangle => rect_path(rect),
    }
}

/// `AnnotationCanvas.DrawBoxShape(dc, fill, pen, shape, rect, scale)`
pub fn draw_box_shape(pixmap: &mut Pixmap, fill: Option<Color>, pen: Option<&Pen>, shape: AnnotationShape, rect: Rect, scale: f64) {
    let Some(path) = box_shape_path(shape, rect, scale) else { return };
    if let Some(fill) = fill {
        fill_path(pixmap, &path, &paint(fill));
    }
    if let Some(pen) = pen {
        stroke_path(pixmap, &path, pen);
    }
}

/// `AnnotationCanvas.ShapeFillBrush`
pub fn shape_fill(color: Color, fill: AnnotationFill) -> Option<Color> {
    match fill {
        AnnotationFill::Solid => Some(color),
        AnnotationFill::Translucent => Some(color.with_alpha(64)),
        _ => None,
    }
}

/// `AnnotationRules.OutlineColorOf`
pub fn outline_color(fill: AnnotationFill, color: Color) -> Option<Color> {
    (fill != AnnotationFill::Blur).then_some(color)
}

/// `AnnotationCanvas.DrawHighlightStroke`: square caps, bevel joins, 40 % opacity.
pub fn draw_highlight(pixmap: &mut Pixmap, path: &Path, color: Color, thickness: f64) {
    let pen = Pen { color, thickness, cap: Cap::Square, join: LineJoin::Bevel, line_style: AnnotationLineStyle::Solid };
    stroke_path_with_opacity(pixmap, path, &pen, 0.4);
}

/// `ArrowDrawing.Draw`
pub fn draw_arrow(pixmap: &mut Pixmap, start: Pt, end: Pt, color: Color, thickness: f64, style: &str, line_style: AnnotationLineStyle) {
    let length = (end - start).length();
    if length < 0.01 {
        return;
    }
    let pen = Pen::round(color, thickness * if style == "bold" { 2.0 } else { 1.0 }, line_style);
    let mut direction = start - end;
    if style == "curved" {
        let control = arrow_control_point(start, end);
        let mut builder = PathBuilder::new();
        builder.move_to(start.x as f32, start.y as f32);
        builder.quad_to(control.x as f32, control.y as f32, end.x as f32, end.y as f32);
        if let Some(path) = builder.finish() {
            stroke_path(pixmap, &path, &pen);
        }
        direction = control - end;
    } else if let Some(path) = line(start, end) {
        stroke_path(pixmap, &path, &pen);
    }
    if style == "line" {
        return;
    }
    let v = direction.normalized();
    let normal = Pt::new(-v.y, v.x);
    let head = (length * 0.7).min(10f64.max(pen.thickness * 3.2));
    let half = head * if style == "wide" { 0.85 } else { 0.45 };
    let a = end + v * head + normal * half;
    let b = end + v * head - normal * half;
    let mut builder = PathBuilder::new();
    builder.move_to(end.x as f32, end.y as f32);
    builder.line_to(a.x as f32, a.y as f32);
    builder.line_to(b.x as f32, b.y as f32);
    builder.close();
    if let Some(path) = builder.finish() {
        fill_path(pixmap, &path, &paint(color));
    }
}

/// Fills an ellipse with the accent brush (gradient over its bounds).
pub fn fill_accent_ellipse(pixmap: &mut Pixmap, accent: &Accent, center: Pt, radius: f64) {
    if let Some(path) = ellipse_path(center, radius, radius) {
        let shader = accent.shader((center.x - radius) as f32, (center.y - radius) as f32, (center.x + radius) as f32, (center.y + radius) as f32);
        fill_path(pixmap, &path, &shader_paint(shader));
    }
}

/// Strokes a line with the accent brush (gradient over the line's bounds), flat caps.
pub fn stroke_accent_line(pixmap: &mut Pixmap, accent: &Accent, from: Pt, to: Pt, thickness: f64) {
    let Some(path) = line(from, to) else { return };
    let bounds = Rect::from_points(from, to);
    let shader = accent.shader(bounds.left() as f32, bounds.top() as f32, bounds.right() as f32, bounds.bottom() as f32);
    let stroke = Stroke { width: thickness as f32, ..Stroke::default() };
    pixmap.stroke_path(&path, &shader_paint(shader), &stroke, device_transform(), None);
}

pub fn stroke_accent_path(pixmap: &mut Pixmap, accent: &Accent, path: &Path, thickness: f64, dash: Option<StrokeDash>) {
    let b = path.bounds();
    let shader = accent.shader(b.left(), b.top(), b.right(), b.bottom());
    let stroke = Stroke { width: thickness as f32, dash, ..Stroke::default() };
    pixmap.stroke_path(path, &shader_paint(shader), &stroke, device_transform(), None);
}

pub fn fill_color_path(pixmap: &mut Pixmap, path: &Path, color: Color) {
    fill_path(pixmap, path, &paint(color));
}
