//! `SessionValidation` and the path rule shared with `CaptureCropper`.

use std::collections::HashSet;

use crate::error::{CoreError, CoreResult};
use crate::models::{NormalizedPoint, ShotFairySession, CURRENT_SCHEMA_VERSION};

/// `Path.IsPathRooted` on Windows: leading separator or a drive letter.
pub fn is_path_rooted(path: &str) -> bool {
    let bytes = path.as_bytes();
    matches!(bytes.first(), Some(b'\\' | b'/'))
        || (bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic())
}

/// Relative and never contains a `..` segment.
pub fn is_safe_relative_path(path: &str) -> bool {
    !is_path_rooted(path) && !path.split(['\\', '/']).any(|segment| segment == "..")
}

fn outside_unit(point: &NormalizedPoint) -> bool {
    !point.x.is_finite()
        || !point.y.is_finite()
        || !(0.0..=1.0).contains(&point.x)
        || !(0.0..=1.0).contains(&point.y)
}

pub fn validate(session: &ShotFairySession) -> CoreResult<()> {
    if session.id.is_nil() {
        return Err(CoreError::invalid_data("Session ID cannot be empty."));
    }
    if session.schema_version != CURRENT_SCHEMA_VERSION {
        return Err(CoreError::invalid_data(format!(
            "Unsupported session schema version: {}.",
            session.schema_version
        )));
    }
    if session.revision < 0 {
        return Err(CoreError::invalid_data("Session revision cannot be negative."));
    }
    let mut capture_ids = HashSet::new();
    let mut annotation_ids = HashSet::new();
    for capture in &session.captures {
        if capture.id.is_nil() || !capture_ids.insert(capture.id) {
            return Err(CoreError::invalid_data("Capture IDs must be non-empty and unique."));
        }
        if !is_safe_relative_path(&capture.source_image_path) {
            return Err(CoreError::invalid_data(
                "Capture image paths must be relative and cannot escape the session directory.",
            ));
        }
        if capture.pixel_width <= 0 || capture.pixel_height <= 0 || capture.dpi_x <= 0.0 || capture.dpi_y <= 0.0 {
            return Err(CoreError::invalid_data("Capture dimensions and DPI must be positive."));
        }
        for annotation in &capture.annotations {
            if annotation.id.is_nil() || !annotation_ids.insert(annotation.id) {
                return Err(CoreError::invalid_data(
                    "Annotation IDs must be non-empty and unique within a session.",
                ));
            }
            if annotation.thickness <= 0.0 || annotation.points.is_empty() {
                return Err(CoreError::invalid_data("Annotations require positive thickness and geometry."));
            }
            if annotation.points.iter().any(outside_unit) {
                return Err(CoreError::invalid_data(
                    "Annotation coordinates must be normalized to the [0, 1] image space.",
                ));
            }
            if let Some(offset) = annotation.note_offset {
                if !offset.x.is_finite() || !offset.y.is_finite() {
                    return Err(CoreError::invalid_data("The note offset of an annotation must be a finite shift."));
                }
            }
            if !annotation.path_segments.is_empty() {
                if !annotation.kind.is_path() || annotation.path_segments.iter().any(|segment| segment.len() < 2) {
                    return Err(CoreError::invalid_data(
                        "Only freehand and highlight annotations may contain multi-segment paths, and every segment requires at least two points.",
                    ));
                }
                if annotation.path_segments.iter().flatten().any(outside_unit) {
                    return Err(CoreError::invalid_data(
                        "Annotation path-segment coordinates must be normalized to the [0, 1] image space.",
                    ));
                }
            }
        }
    }
    Ok(())
}
