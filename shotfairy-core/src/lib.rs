//! ShotFairy core: session model, validation, editing operations and export text.
//! Ported from ShotFairy.Core (see analysis/core.md).

pub mod editing;
pub mod error;
pub mod exporting;
pub mod hotkeys;
pub mod json;
pub mod models;
pub mod validation;

pub use error::{CoreError, CoreResult};
