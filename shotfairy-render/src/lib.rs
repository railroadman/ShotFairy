//! Annotation rendering for ShotFairy: the export PNG (`WpfExportImageRenderer`), the editor canvas
//! (`AnnotationCanvas` drawing and `RenderForFile`) and the imaging helpers they share.

pub mod blur;
pub mod canvas;
pub mod color;
pub mod export;
pub mod geometry;
pub mod image;
pub mod mark;
pub mod paint;
pub mod surface;
pub mod text;

pub use color::{Accent, Color};
pub use image::RgbaImage;
