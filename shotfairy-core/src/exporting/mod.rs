//! ShotFairy.Core.Exporting: labels, prompt text and export manifest records.

mod labels;
mod manifest;
mod prompt;
mod sent;

pub use labels::*;
pub use manifest::*;
pub use prompt::*;
pub use sent::*;

/// `ExportText.HasContent`: not null, empty or whitespace.
pub fn has_content(value: &str) -> bool {
    !value.trim().is_empty()
}
