//! `CaptureLabels`: A, B, …, Z, AA, … and annotation labels such as `A1`.

use super::has_content;
use crate::models::{AnnotationItem, CaptureItem};

/// Zero-based index to a bijective base-26 label (0 → `A`, 26 → `AA`).
pub fn label_for_index(zero_based_index: usize) -> String {
    let mut number = zero_based_index as u64 + 1;
    let mut text = Vec::new();
    while number > 0 {
        number -= 1;
        text.push(b'A' + (number % 26) as u8);
        number /= 26;
    }
    text.reverse();
    String::from_utf8(text).expect("ASCII label")
}

pub fn label_for_annotation(capture_label: &str, one_based_index: usize) -> String {
    format!("{capture_label}{one_based_index}")
}

#[derive(Debug, Clone, PartialEq)]
pub struct LabeledAnnotation<'a> {
    pub display_label: String,
    pub annotation: &'a AnnotationItem,
}

/// Only annotations with a note get a number.
pub fn labels_for_noted_annotations<'a>(capture_label: &str, capture: &'a CaptureItem) -> Vec<LabeledAnnotation<'a>> {
    capture
        .annotations
        .iter()
        .filter(|annotation| has_content(&annotation.note))
        .enumerate()
        .map(|(index, annotation)| LabeledAnnotation {
            display_label: label_for_annotation(capture_label, index + 1),
            annotation,
        })
        .collect()
}
