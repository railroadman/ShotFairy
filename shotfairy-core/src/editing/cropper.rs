//! `CaptureCropper`: re-maps annotations into a crop rectangle (Liang–Barsky clipping).

use std::collections::HashSet;

use uuid::Uuid;

use crate::error::{CoreError, CoreResult};
use crate::models::{AnnotationItem, AnnotationKind, CaptureItem, NormalizedPoint};
use crate::validation::is_safe_relative_path;

const EPSILON: f64 = 1e-12;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct NormalizedRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl NormalizedRect {
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self { x, y, width, height }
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
}

#[derive(Debug, Clone, PartialEq)]
pub struct CropResult {
    pub previous_capture: CaptureItem,
    pub cropped_capture: CaptureItem,
    pub removed_annotation_ids: Vec<Uuid>,
}

pub fn crop(
    source: &CaptureItem,
    crop_bounds: NormalizedRect,
    cropped_source_image_path: &str,
    cropped_pixel_width: i32,
    cropped_pixel_height: i32,
) -> CoreResult<CropResult> {
    validate_crop(crop_bounds, cropped_source_image_path, cropped_pixel_width, cropped_pixel_height)?;
    let mut kept: Vec<AnnotationItem> = Vec::new();
    let mut removed: Vec<Uuid> = Vec::new();
    for annotation in &source.annotations {
        if annotation.kind.is_path() {
            let runs = crop_polyline(&annotation.get_path_segments(), crop_bounds);
            if runs.is_empty() {
                removed.push(annotation.id);
                continue;
            }
            let mut item = annotation.clone();
            item.points = runs[0].clone();
            item.path_segments = if runs.len() > 1 { runs } else { Vec::new() };
            kept.push(item);
            continue;
        }
        let points = match annotation.kind {
            AnnotationKind::Arrow => crop_line(&annotation.points, crop_bounds),
            AnnotationKind::Rectangle
            | AnnotationKind::Text
            | AnnotationKind::Redaction
            | AnnotationKind::Blur
            | AnnotationKind::Comment => crop_box(&annotation.points, crop_bounds),
            _ => Vec::new(),
        };
        if points.is_empty() {
            removed.push(annotation.id);
            continue;
        }
        let mut item = annotation.clone();
        item.points = points;
        kept.push(item);
    }
    let kept_ids: HashSet<Uuid> = kept.iter().map(|annotation| annotation.id).collect();
    for item in &mut kept {
        if let Some(parent) = item.parent_annotation_id {
            if !kept_ids.contains(&parent) {
                item.parent_annotation_id = None;
            }
        }
    }
    for item in &mut kept {
        if let Some(offset) = item.note_offset {
            item.note_offset = Some(NormalizedPoint::new(offset.x / crop_bounds.width, offset.y / crop_bounds.height));
        }
    }
    let mut cropped = source.clone();
    cropped.source_image_path = cropped_source_image_path.to_owned();
    cropped.pixel_width = cropped_pixel_width;
    cropped.pixel_height = cropped_pixel_height;
    cropped.annotations = kept;
    Ok(CropResult { previous_capture: source.clone(), cropped_capture: cropped, removed_annotation_ids: removed })
}

fn crop_line(points: &[NormalizedPoint], crop: NormalizedRect) -> Vec<NormalizedPoint> {
    if points.len() < 2 {
        return Vec::new();
    }
    match try_clip_segment(points[0], points[1], crop) {
        Some((start, end)) if distance(start, end) > EPSILON => vec![map_to_crop(start, crop), map_to_crop(end, crop)],
        _ => Vec::new(),
    }
}

fn crop_box(points: &[NormalizedPoint], crop: NormalizedRect) -> Vec<NormalizedPoint> {
    if points.len() < 2 {
        return Vec::new();
    }
    let left = points[0].x.min(points[1].x).max(crop.left());
    let top = points[0].y.min(points[1].y).max(crop.top());
    let right = points[0].x.max(points[1].x).min(crop.right());
    let bottom = points[0].y.max(points[1].y).min(crop.bottom());
    if right - left <= EPSILON || bottom - top <= EPSILON {
        return Vec::new();
    }
    vec![
        map_to_crop(NormalizedPoint::new(left, top), crop),
        map_to_crop(NormalizedPoint::new(right, bottom), crop),
    ]
}

fn crop_polyline(paths: &[Vec<NormalizedPoint>], crop: NormalizedRect) -> Vec<Vec<NormalizedPoint>> {
    let mut runs: Vec<Vec<NormalizedPoint>> = Vec::new();
    for path in paths {
        let mut current: Option<Vec<NormalizedPoint>> = None;
        for i in 1..path.len() {
            let clipped = try_clip_segment(path[i - 1], path[i], crop).filter(|(s, e)| distance(*s, *e) > EPSILON);
            let Some((start, end)) = clipped else {
                finish_run(&mut current, &mut runs);
                continue;
            };
            let continues = current
                .as_ref()
                .is_some_and(|run| distance(*run.last().unwrap(), start) <= EPSILON);
            if !continues {
                finish_run(&mut current, &mut runs);
                current = Some(vec![start]);
            }
            let run = current.as_mut().unwrap();
            if distance(*run.last().unwrap(), end) > EPSILON {
                run.push(end);
            }
        }
        finish_run(&mut current, &mut runs);
    }
    runs.into_iter()
        .filter(|run| run.len() >= 2)
        .filter(|run| polyline_length(run) > EPSILON)
        .map(|run| run.into_iter().map(|point| map_to_crop(point, crop)).collect())
        .collect()
}

fn finish_run(current: &mut Option<Vec<NormalizedPoint>>, runs: &mut Vec<Vec<NormalizedPoint>>) {
    if let Some(run) = current.take() {
        if run.len() >= 2 {
            runs.push(run);
        }
    }
}

fn try_clip_segment(
    start: NormalizedPoint,
    end: NormalizedPoint,
    crop: NormalizedRect,
) -> Option<(NormalizedPoint, NormalizedPoint)> {
    let dx = end.x - start.x;
    let dy = end.y - start.y;
    let mut minimum = 0.0;
    let mut maximum = 1.0;
    if !clip_test(-dx, start.x - crop.left(), &mut minimum, &mut maximum)
        || !clip_test(dx, crop.right() - start.x, &mut minimum, &mut maximum)
        || !clip_test(-dy, start.y - crop.top(), &mut minimum, &mut maximum)
        || !clip_test(dy, crop.bottom() - start.y, &mut minimum, &mut maximum)
    {
        return None;
    }
    Some((
        NormalizedPoint::new(start.x + minimum * dx, start.y + minimum * dy),
        NormalizedPoint::new(start.x + maximum * dx, start.y + maximum * dy),
    ))
}

fn clip_test(denominator: f64, numerator: f64, minimum: &mut f64, maximum: &mut f64) -> bool {
    if denominator.abs() <= EPSILON {
        return numerator >= 0.0;
    }
    let ratio = numerator / denominator;
    if denominator < 0.0 {
        if ratio > *maximum {
            return false;
        }
        if ratio > *minimum {
            *minimum = ratio;
        }
    } else {
        if ratio < *minimum {
            return false;
        }
        if ratio < *maximum {
            *maximum = ratio;
        }
    }
    true
}

fn map_to_crop(point: NormalizedPoint, crop: NormalizedRect) -> NormalizedPoint {
    NormalizedPoint::new(
        ((point.x - crop.left()) / crop.width).clamp(0.0, 1.0),
        ((point.y - crop.top()) / crop.height).clamp(0.0, 1.0),
    )
}

fn polyline_length(points: &[NormalizedPoint]) -> f64 {
    points.windows(2).map(|pair| distance(pair[0], pair[1])).sum()
}

fn distance(first: NormalizedPoint, second: NormalizedPoint) -> f64 {
    let dx = second.x - first.x;
    let dy = second.y - first.y;
    (dx * dx + dy * dy).sqrt()
}

fn validate_crop(crop: NormalizedRect, source_path: &str, pixel_width: i32, pixel_height: i32) -> CoreResult<()> {
    let finite = crop.x.is_finite() && crop.y.is_finite() && crop.width.is_finite() && crop.height.is_finite();
    if !finite
        || crop.x < 0.0
        || crop.y < 0.0
        || crop.width <= 0.0
        || crop.height <= 0.0
        || crop.right() > 1.0
        || crop.bottom() > 1.0
    {
        return Err(CoreError::out_of_range_msg(
            "crop",
            "Crop bounds must be a positive rectangle within normalized [0, 1] image space.",
        ));
    }
    if source_path.trim().is_empty() {
        return Err(CoreError::argument("sourcePath", "The value cannot be an empty string or composed entirely of whitespace."));
    }
    if !is_safe_relative_path(source_path) {
        return Err(CoreError::argument(
            "sourcePath",
            "Cropped source image path must remain relative to the session directory.",
        ));
    }
    if pixel_width <= 0 {
        return Err(CoreError::out_of_range("pixelWidth"));
    }
    if pixel_height <= 0 {
        return Err(CoreError::out_of_range("pixelHeight"));
    }
    Ok(())
}
