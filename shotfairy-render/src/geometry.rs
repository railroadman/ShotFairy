//! Plain geometry shared by the canvas and the export: `NoteBadgeGeometry`, `ArrowDrawing` maths,
//! `ResizeGeometry`, `EditorGeometry` and hit-test distances.

use std::ops::{Add, Mul, Sub};

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Pt {
    pub x: f64,
    pub y: f64,
}

impl Pt {
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    pub fn length(self) -> f64 {
        (self.x * self.x + self.y * self.y).sqrt()
    }

    pub fn length_squared(self) -> f64 {
        self.x * self.x + self.y * self.y
    }

    pub fn dot(self, other: Pt) -> f64 {
        self.x * other.x + self.y * other.y
    }

    pub fn normalized(self) -> Pt {
        let length = self.length();
        if length == 0.0 {
            self
        } else {
            Pt::new(self.x / length, self.y / length)
        }
    }

    pub fn to_skia(self) -> tiny_skia::Point {
        tiny_skia::Point::from_xy(self.x as f32, self.y as f32)
    }
}

impl Add for Pt {
    type Output = Pt;
    fn add(self, other: Pt) -> Pt {
        Pt::new(self.x + other.x, self.y + other.y)
    }
}

impl Sub for Pt {
    type Output = Pt;
    fn sub(self, other: Pt) -> Pt {
        Pt::new(self.x - other.x, self.y - other.y)
    }
}

impl Mul<f64> for Pt {
    type Output = Pt;
    fn mul(self, factor: f64) -> Pt {
        Pt::new(self.x * factor, self.y * factor)
    }
}

/// WPF `Rect` (non-negative size; `new(a, b)` normalises two corners).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub const fn xywh(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self { x, y, width, height }
    }

    pub fn from_points(a: Pt, b: Pt) -> Self {
        Self { x: a.x.min(b.x), y: a.y.min(b.y), width: (a.x - b.x).abs(), height: (a.y - b.y).abs() }
    }

    pub fn bounding(points: impl IntoIterator<Item = Pt>) -> Option<Self> {
        let mut iter = points.into_iter();
        let first = iter.next()?;
        let (mut x0, mut y0, mut x1, mut y1) = (first.x, first.y, first.x, first.y);
        for p in iter {
            x0 = x0.min(p.x);
            y0 = y0.min(p.y);
            x1 = x1.max(p.x);
            y1 = y1.max(p.y);
        }
        Some(Self::from_points(Pt::new(x0, y0), Pt::new(x1, y1)))
    }

    pub fn left(&self) -> f64 {
        self.x
    }
    pub fn top(&self) -> f64 {
        self.y
    }
    pub fn right(&self) -> f64 {
        self.x + self.width
    }
    pub fn bottom(&self) -> f64 {
        self.y + self.height
    }
    pub fn top_left(&self) -> Pt {
        Pt::new(self.x, self.y)
    }
    pub fn bottom_right(&self) -> Pt {
        Pt::new(self.right(), self.bottom())
    }
    pub fn center(&self) -> Pt {
        Pt::new(self.x + self.width / 2.0, self.y + self.height / 2.0)
    }

    /// `Rect.Inflate`; a negative amount larger than the size collapses to zero like WPF.
    pub fn inflate(&self, dx: f64, dy: f64) -> Rect {
        let width = self.width + 2.0 * dx;
        let height = self.height + 2.0 * dy;
        if width < 0.0 || height < 0.0 {
            return Rect::xywh(self.center().x, self.center().y, 0.0, 0.0);
        }
        Rect::xywh(self.x - dx, self.y - dy, width, height)
    }

    pub fn contains(&self, p: Pt) -> bool {
        p.x >= self.x && p.x <= self.right() && p.y >= self.y && p.y <= self.bottom()
    }

    pub fn intersects(&self, other: &Rect) -> bool {
        other.x <= self.right() && other.right() >= self.x && other.y <= self.bottom() && other.bottom() >= self.y
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct IntRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl IntRect {
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self { x, y, width, height }
    }

    /// `AnnotationCanvas.ToPixelRect`: floor/ceil to the pixel grid, clamped to the image.
    pub fn from_bounds(bounds: Rect, width: u32, height: u32) -> Self {
        let (w, h) = (width as i32, height as i32);
        let x0 = (bounds.left().floor() as i32).clamp(0, w);
        let y0 = (bounds.top().floor() as i32).clamp(0, h);
        let x1 = (bounds.right().ceil() as i32).clamp(x0, w);
        let y1 = (bounds.bottom().ceil() as i32).clamp(y0, h);
        Self::new(x0, y0, x1 - x0, y1 - y0)
    }
}

/// `NoteBadge`
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NoteBadge {
    pub center: Pt,
    pub radius: f64,
}

impl NoteBadge {
    pub fn contains(&self, point: Pt, slack: f64) -> bool {
        (point - self.center).length() <= self.radius + slack
    }
}

pub const ANCHOR_RADIUS: f64 = 5.0;
const EXPORT_GAP: f64 = 4.0;
const SCREEN_GAP: f64 = 3.0;
const MARGIN_PADDING: f64 = 8.0;

fn label_len(label: &str) -> f64 {
    label.encode_utf16().count() as f64
}

pub fn screen_diameter(label: &str) -> f64 {
    26f64.max(label_len(label) * 7.0 + 12.0)
}

pub fn export_diameter(label: &str) -> f64 {
    34f64.max(label_len(label) * 9.0 + 16.0)
}

fn create_badge(anchor: Pt, diameter: f64, offset: Pt, gap: f64, top_margin: f64) -> NoteBadge {
    NoteBadge {
        center: Pt::new(anchor.x + offset.x, (top_margin + diameter / 2.0).max(anchor.y + offset.y - diameter / 2.0 - gap)),
        radius: diameter / 2.0,
    }
}

/// `NoteBadgeGeometry.Screen`
pub fn screen_badge(anchor: Pt, label: &str, offset: Pt) -> NoteBadge {
    create_badge(anchor, screen_diameter(label), offset, SCREEN_GAP, f64::NEG_INFINITY)
}

/// `NoteBadgeGeometry.Export`
pub fn export_badge(anchor: Pt, label: &str, offset: Pt, top_margin: f64) -> NoteBadge {
    create_badge(anchor, export_diameter(label), offset, EXPORT_GAP, top_margin)
}

pub fn export_scale(label: &str) -> f64 {
    1f64.max(export_diameter(label) / screen_diameter(label))
}

pub fn export_leader_thickness(label: &str) -> f64 {
    export_scale(label)
}

/// `ExportMargin`: extra field around the capture so badges never get clipped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ExportMargin {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl ExportMargin {
    pub fn is_empty(&self) -> bool {
        self.left == 0 && self.top == 0 && self.right == 0 && self.bottom == 0
    }
}

fn ceiling(value: f64) -> i32 {
    if value <= 0.0 {
        0
    } else {
        value.ceil() as i32
    }
}

/// `NoteBadgeGeometry.PixelMargins` (anchor and offset in pixels). `ExportMargins` maps to this.
pub fn pixel_margins<'a>(badges: impl IntoIterator<Item = (Pt, Option<Pt>, &'a str)>, width: f64, height: f64) -> ExportMargin {
    let (mut left, mut top, mut right, mut bottom) = (0f64, 0f64, 0f64, 0f64);
    for (anchor, offset, label) in badges {
        if label.is_empty() {
            continue;
        }
        let offset = offset.unwrap_or_default();
        let diameter = export_diameter(label);
        let reach = diameter / 2.0 + MARGIN_PADDING;
        let x = anchor.x + offset.x;
        let y = anchor.y + offset.y - diameter / 2.0 - EXPORT_GAP;
        left = left.max(reach - x);
        top = top.max(reach - y);
        right = right.max(x + reach - width);
        bottom = bottom.max(y + reach - height);
    }
    ExportMargin { left: ceiling(left), top: ceiling(top), right: ceiling(right), bottom: ceiling(bottom) }
}

/// `NoteBadgeGeometry.TryLeader`: line from the mark's bounds to the badge edge.
pub fn try_leader(bounds: Rect, badge: NoteBadge, from_radius: f64) -> Option<(Pt, Pt)> {
    let mut from = Pt::new(badge.center.x.clamp(bounds.left(), bounds.right()), badge.center.y.clamp(bounds.top(), bounds.bottom()));
    let vector = badge.center - from;
    let length = vector.length();
    if length <= badge.radius + from_radius + 1.0 {
        return None;
    }
    let unit = vector * (1.0 / length);
    from = from + unit * from_radius;
    Some((from, badge.center - unit * badge.radius))
}

/// `ArrowDrawing.ControlPoint`
pub fn arrow_control_point(start: Pt, end: Pt) -> Pt {
    let v = end - start;
    Pt::new((start.x + end.x) / 2.0 - v.y * 0.25, (start.y + end.y) / 2.0 + v.x * 0.25)
}

/// `ArrowDrawing.Shaft`: the polyline used for hit-testing.
pub fn arrow_shaft(start: Pt, end: Pt, style: &str) -> Vec<Pt> {
    if style != "curved" {
        return vec![start, end];
    }
    let control = arrow_control_point(start, end);
    (0..17)
        .map(|i| {
            let t = i as f64 / 16.0;
            let u = 1.0 - t;
            Pt::new(
                u * u * start.x + 2.0 * u * t * control.x + t * t * end.x,
                u * u * start.y + 2.0 * u * t * control.y + t * t * end.y,
            )
        })
        .collect()
}

pub fn distance_to_segment(start: Pt, end: Pt, target: Pt) -> f64 {
    let v = end - start;
    let length_squared = v.length_squared();
    if length_squared <= f64::EPSILON {
        return (target - start).length();
    }
    let t = ((target - start).dot(v) / length_squared).clamp(0.0, 1.0);
    (target - (start + v * t)).length()
}

pub fn distance_to_polyline(points: &[Pt], target: Pt) -> f64 {
    match points.len() {
        0 => f64::INFINITY,
        1 => (target - points[0]).length(),
        _ => points.windows(2).map(|pair| distance_to_segment(pair[0], pair[1], target)).fold(f64::INFINITY, f64::min),
    }
}

/// `ResizeGeometry`
pub mod resize {
    use super::*;

    pub fn corners(bounds: Rect) -> [Pt; 4] {
        [bounds.top_left(), Pt::new(bounds.right(), bounds.top()), bounds.bottom_right(), Pt::new(bounds.left(), bounds.bottom())]
    }

    pub fn hit_corner(bounds: Rect, point: Pt, radius: f64) -> Option<usize> {
        corners(bounds).iter().position(|corner| (*corner - point).length() <= radius)
    }

    pub fn resize(original: Rect, corner: usize, point: Pt, limit: Rect, minimum: f64) -> Rect {
        let min_w = minimum.min(original.width);
        let min_h = minimum.min(original.height);
        let (mut left, mut top, mut right, mut bottom) = (original.left(), original.top(), original.right(), original.bottom());
        if corner == 0 || corner == 3 {
            left = point.x.clamp(limit.left(), (right - min_w).max(limit.left()));
        } else {
            right = point.x.clamp((left + min_w).min(limit.right()), limit.right());
        }
        if corner <= 1 {
            top = point.y.clamp(limit.top(), (bottom - min_h).max(limit.top()));
        } else {
            bottom = point.y.clamp((top + min_h).min(limit.bottom()), limit.bottom());
        }
        Rect::from_points(Pt::new(left, top), Pt::new(right, bottom))
    }

    pub fn map(point: Pt, original: Rect, resized: Rect) -> Pt {
        Pt::new(
            resized.left() + (point.x - original.left()) * resized.width / original.width.max(1.0),
            resized.top() + (point.y - original.top()) * resized.height / original.height.max(1.0),
        )
    }
}

/// `EditorGeometry`
pub mod editor {
    use super::*;

    pub fn fit(image_width: f64, image_height: f64, box_width: f64, box_height: f64) -> f64 {
        if image_width <= 0.0 || image_height <= 0.0 || box_width <= 0.0 || box_height <= 0.0 {
            return 1.0;
        }
        (box_width / image_width).min(box_height / image_height).min(1.0)
    }

    pub fn place_capture(image: (f64, f64), work: Rect, panel: (f64, f64), gap: f64, margin: f64) -> Rect {
        let available_w = (work.width - margin * 2.0).max(1.0);
        let available_h = (work.height - margin * 2.0 - panel.1 - gap).max(1.0);
        let scale = if image.0 <= available_w && image.1 <= available_h { 1.0 } else { fit(image.0, image.1, available_w, available_h) };
        let (w, h) = (image.0 * scale, image.1 * scale);
        Rect::xywh(work.left() + (work.width - w) / 2.0, (work.top() + margin).max(work.top() + (work.height - panel.1 - gap - h) / 2.0), w, h)
    }

    fn axis(picture: f64, viewport: f64, offset: f64) -> f64 {
        if picture <= viewport {
            -(viewport - picture) / 2.0
        } else {
            offset.clamp(0.0, picture - viewport)
        }
    }

    pub fn clamp_offset(image: (f64, f64), scale: f64, viewport: (f64, f64), offset: Pt) -> Pt {
        Pt::new(axis(image.0 * scale, viewport.0, offset.x), axis(image.1 * scale, viewport.1, offset.y))
    }

    pub fn zoom_around(cursor: Pt, offset: Pt, from_scale: f64, to_scale: f64) -> Pt {
        if from_scale <= 0.0 {
            return offset;
        }
        let image = Pt::new((cursor.x + offset.x) / from_scale, (cursor.y + offset.y) / from_scale);
        Pt::new(image.x * to_scale - cursor.x, image.y * to_scale - cursor.y)
    }

    /// `AnnotationCanvas.FitRect`
    pub fn fit_rect(image_width: f64, image_height: f64, width: f64, height: f64, padding: f64) -> Rect {
        let scale = ((width - padding * 2.0).max(1.0) / image_width).min((height - padding * 2.0).max(1.0) / image_height);
        let (w, h) = (image_width * scale, image_height * scale);
        Rect::xywh((width - w) / 2.0, (height - h) / 2.0, w, h)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn badges_and_margins() {
        let badge = export_badge(Pt::new(10.0, 10.0), "A1", Pt::default(), f64::NEG_INFINITY);
        assert_eq!(badge.radius, 17.0);
        assert_eq!(badge.center, Pt::new(10.0, -11.0));
        let margin = pixel_margins([(Pt::new(10.0, 10.0), None, "A1")], 100.0, 100.0);
        assert_eq!(margin, ExportMargin { left: 15, top: 36, right: 0, bottom: 0 });
        assert!(try_leader(Rect::xywh(0.0, 0.0, 10.0, 10.0), NoteBadge { center: Pt::new(50.0, 5.0), radius: 13.0 }, 0.0).is_some());
        assert_eq!(arrow_shaft(Pt::new(0.0, 0.0), Pt::new(10.0, 0.0), "curved").len(), 17);
    }
}
