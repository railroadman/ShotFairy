//! ShotFairy.Core.Editing: session operations, undo history and cropping.

mod cropper;
mod history;
mod operations;

pub use cropper::{crop, CropResult, NormalizedRect};
pub use history::SessionHistory;
pub use operations::*;
