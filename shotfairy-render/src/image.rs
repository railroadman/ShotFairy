//! Straight-alpha RGBA8 image used as the capture source.

use tiny_skia::{IntSize, Pixmap};

#[derive(Clone, PartialEq, Eq)]
pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl std::fmt::Debug for RgbaImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "RgbaImage({}x{})", self.width, self.height)
    }
}

#[derive(Debug)]
pub struct ImageError(pub String);

impl std::fmt::Display for ImageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ImageError {}

impl RgbaImage {
    pub fn new(width: u32, height: u32, data: Vec<u8>) -> Self {
        assert_eq!(data.len(), width as usize * height as usize * 4, "RGBA buffer size");
        Self { width, height, data }
    }

    pub fn filled(width: u32, height: u32, rgba: [u8; 4]) -> Self {
        Self::new(width, height, rgba.repeat(width as usize * height as usize))
    }

    pub fn from_bgra(width: u32, height: u32, bgra: &[u8]) -> Self {
        Self::new(width, height, bgra.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0], p[3]]).collect())
    }

    pub fn to_bgra(&self) -> Vec<u8> {
        self.data.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0], p[3]]).collect()
    }

    pub fn decode_png(bytes: &[u8]) -> Result<Self, ImageError> {
        let mut decoder = png::Decoder::new(bytes);
        decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = decoder.read_info().map_err(|error| ImageError(error.to_string()))?;
        let mut buffer = vec![0; reader.output_buffer_size()];
        let info = reader.next_frame(&mut buffer).map_err(|error| ImageError(error.to_string()))?;
        let pixels = &buffer[..info.buffer_size()];
        let data = match info.color_type {
            png::ColorType::Rgba => pixels.to_vec(),
            png::ColorType::Rgb => pixels.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
            png::ColorType::GrayscaleAlpha => pixels.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
            png::ColorType::Grayscale => pixels.iter().flat_map(|&g| [g, g, g, 255]).collect(),
            png::ColorType::Indexed => return Err(ImageError("Indexed PNG was not expanded.".into())),
        };
        Ok(Self::new(info.width, info.height, data))
    }

    pub fn encode_png(&self) -> Result<Vec<u8>, ImageError> {
        let mut bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut bytes, self.width, self.height);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().map_err(|error| ImageError(error.to_string()))?;
            writer.write_image_data(&self.data).map_err(|error| ImageError(error.to_string()))?;
        }
        Ok(bytes)
    }

    /// Premultiplied copy for drawing.
    pub fn to_pixmap(&self) -> Pixmap {
        let size = IntSize::from_wh(self.width.max(1), self.height.max(1)).expect("non-zero size");
        let mut data = Vec::with_capacity(self.data.len());
        for p in self.data.chunks_exact(4) {
            let a = p[3] as u16;
            let mul = |c: u8| ((c as u16 * a + 127) / 255) as u8;
            data.extend_from_slice(&[mul(p[0]), mul(p[1]), mul(p[2]), p[3]]);
        }
        if self.width == 0 || self.height == 0 {
            return Pixmap::new(1, 1).expect("1x1");
        }
        Pixmap::from_vec(data, size).expect("valid pixmap")
    }

    /// Straight-alpha copy of a premultiplied pixmap.
    pub fn from_pixmap(pixmap: &Pixmap) -> Self {
        let mut data = Vec::with_capacity(pixmap.data().len());
        for p in pixmap.pixels() {
            let c = p.demultiply();
            data.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
        }
        Self::new(pixmap.width(), pixmap.height(), data)
    }
}
