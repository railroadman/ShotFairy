//! `SentCaptureRules`: captures already pasted stay on the strip but leave the package.

use super::label_for_index;
use crate::models::CaptureItem;

pub const MAX_STRIP_CAPTURES: usize = 26;
pub const SOFT_STRIP_WARNING: usize = 20;

pub fn for_package<T: Clone>(captures: &[T], is_sent: impl Fn(&T) -> bool) -> Vec<T> {
    captures.iter().filter(|capture| !is_sent(capture)).cloned().collect()
}

/// A sent capture stays sent only when the edit changed nothing but the flag.
pub fn sent_after_edit(before: &CaptureItem, after: &CaptureItem) -> bool {
    before.sent && same_content(before, after)
}

fn same_content(first: &CaptureItem, second: &CaptureItem) -> bool {
    let mut first = first.clone();
    let mut second = second.clone();
    first.sent = false;
    second.sent = false;
    serde_json::to_string(&first).ok() == serde_json::to_string(&second).ok()
}

/// Sent captures have no label; the others are lettered consecutively.
pub fn strip_labels(sent: &[bool]) -> Vec<Option<String>> {
    let mut next = 0;
    sent.iter()
        .map(|&is_sent| {
            if is_sent {
                None
            } else {
                next += 1;
                Some(label_for_index(next - 1))
            }
        })
        .collect()
}
