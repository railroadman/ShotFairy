//! `DesktopFrame` / `FrameCopy`: an opaque BGRA copy of the virtual desktop and pixel helpers.

use crate::{WinError, WinResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PixelRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl PixelRect {
    pub fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self { x, y, width, height }
    }

    pub fn right(&self) -> i32 {
        self.x + self.width
    }

    pub fn bottom(&self) -> i32 {
        self.y + self.height
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.right() && y < self.bottom()
    }
}

/// Top-down BGRA8 image; `left`/`top` place it in virtual-screen coordinates.
#[derive(Clone, PartialEq, Eq)]
pub struct DesktopFrame {
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

impl std::fmt::Debug for DesktopFrame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DesktopFrame").field("left", &self.left).field("top", &self.top).field("width", &self.width).field("height", &self.height).finish()
    }
}

impl DesktopFrame {
    pub fn new(width: u32, height: u32, bgra: Vec<u8>) -> Self {
        assert_eq!(bgra.len(), width as usize * height as usize * 4, "BGRA buffer size");
        Self { left: 0, top: 0, width, height, bgra }
    }

    /// (B, G, R, A) at frame pixel coordinates.
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let offset = (y as usize * self.width as usize + x as usize) * 4;
        Some([self.bgra[offset], self.bgra[offset + 1], self.bgra[offset + 2], self.bgra[offset + 3]])
    }

    /// `FrameCopy.Crop`; the rectangle is clamped to the frame.
    pub fn crop(&self, rect: PixelRect) -> DesktopFrame {
        let x0 = rect.x.clamp(0, self.width as i32) as usize;
        let y0 = rect.y.clamp(0, self.height as i32) as usize;
        let x1 = rect.right().clamp(0, self.width as i32) as usize;
        let y1 = rect.bottom().clamp(0, self.height as i32) as usize;
        let (width, height) = (x1.saturating_sub(x0), y1.saturating_sub(y0));
        let stride = self.width as usize * 4;
        let mut bgra = Vec::with_capacity(width * height * 4);
        for row in y0..y0 + height {
            bgra.extend_from_slice(&self.bgra[row * stride + x0 * 4..row * stride + (x0 + width) * 4]);
        }
        DesktopFrame { left: self.left + x0 as i32, top: self.top + y0 as i32, width: width as u32, height: height as u32, bgra }
    }

    pub fn to_rgba(&self) -> Vec<u8> {
        self.bgra.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0], p[3]]).collect()
    }

    pub fn from_rgba(width: u32, height: u32, rgba: &[u8]) -> Self {
        Self::new(width, height, rgba.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0], p[3]]).collect())
    }

    /// Encodes as 32-bit RGBA PNG.
    pub fn encode_png(&self) -> WinResult<Vec<u8>> {
        let mut bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut bytes, self.width, self.height);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().map_err(|error| WinError::Image(error.to_string()))?;
            writer.write_image_data(&self.to_rgba()).map_err(|error| WinError::Image(error.to_string()))?;
        }
        Ok(bytes)
    }

    pub fn decode_png(bytes: &[u8]) -> WinResult<Self> {
        let mut decoder = png::Decoder::new(bytes);
        decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = decoder.read_info().map_err(|error| WinError::Image(error.to_string()))?;
        let mut buffer = vec![0; reader.output_buffer_size()];
        let info = reader.next_frame(&mut buffer).map_err(|error| WinError::Image(error.to_string()))?;
        let pixels = &buffer[..info.buffer_size()];
        let mut bgra = Vec::with_capacity(info.width as usize * info.height as usize * 4);
        match info.color_type {
            png::ColorType::Rgba => pixels.chunks_exact(4).for_each(|p| bgra.extend_from_slice(&[p[2], p[1], p[0], p[3]])),
            png::ColorType::Rgb => pixels.chunks_exact(3).for_each(|p| bgra.extend_from_slice(&[p[2], p[1], p[0], 255])),
            png::ColorType::GrayscaleAlpha => pixels.chunks_exact(2).for_each(|p| bgra.extend_from_slice(&[p[0], p[0], p[0], p[1]])),
            png::ColorType::Grayscale => pixels.iter().for_each(|&g| bgra.extend_from_slice(&[g, g, g, 255])),
            png::ColorType::Indexed => return Err(WinError::Image("Indexed PNG was not expanded.".into())),
        }
        Ok(Self::new(info.width, info.height, bgra))
    }
}

/// `ScreenColorPicker.Loupe`: 16×16 source pixels around the pointer, shown 8× (128 px).
pub const LOUPE_SOURCE_PIXELS: u32 = 16;
pub const LOUPE_MAGNIFICATION: f32 = 8.0;
pub const LOUPE_SIDE: f32 = 128.0;

/// Source rectangle of the loupe for a pointer at frame pixel (`x`, `y`).
pub fn loupe_source(frame_width: u32, frame_height: u32, x: f64, y: f64) -> PixelRect {
    let half = (LOUPE_SOURCE_PIXELS / 2) as f64;
    let left = (x - half).clamp(0.0, frame_width.saturating_sub(LOUPE_SOURCE_PIXELS) as f64) as i32;
    let top = (y - half).clamp(0.0, frame_height.saturating_sub(LOUPE_SOURCE_PIXELS) as f64) as i32;
    PixelRect::new(left, top, frame_width.min(LOUPE_SOURCE_PIXELS) as i32, frame_height.min(LOUPE_SOURCE_PIXELS) as i32)
}

/// Top-left of the loupe capsule: 20 px from the pointer, flipped to stay inside `work_area`.
pub fn loupe_position(pointer: (f32, f32), size: (f32, f32), work_area: (f32, f32, f32, f32)) -> (f32, f32) {
    let (left, top, right, bottom) = work_area;
    let x = if pointer.0 + 20.0 + size.0 > right { pointer.0 - 20.0 - size.0 } else { pointer.0 + 20.0 };
    let y = if pointer.1 + 20.0 + size.1 > bottom { pointer.1 - 20.0 - size.1 } else { pointer.1 + 20.0 };
    (x.max(left), y.max(top))
}

pub fn hex_color(r: u8, g: u8, b: u8) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crop_clamps_and_png_round_trips() {
        let bgra: Vec<u8> = (0..4 * 3 * 4).map(|v| v as u8).collect();
        let frame = DesktopFrame::new(4, 3, bgra);
        let crop = frame.crop(PixelRect::new(2, 1, 10, 10));
        assert_eq!((crop.width, crop.height, crop.left, crop.top), (2, 2, 2, 1));
        assert_eq!(crop.pixel(0, 0), frame.pixel(2, 1));
        let decoded = DesktopFrame::decode_png(&crop.encode_png().unwrap()).unwrap();
        assert_eq!(decoded.bgra, crop.bgra);
    }

    #[test]
    fn loupe_stays_inside() {
        assert_eq!(loupe_source(100, 100, 3.0, 99.0), PixelRect::new(0, 84, 16, 16));
        assert_eq!(loupe_position((990.0, 10.0), (140.0, 150.0), (0.0, 0.0, 1000.0, 800.0)), (830.0, 30.0));
        assert_eq!(hex_color(13, 11, 12), "#0D0B0C");
    }
}
