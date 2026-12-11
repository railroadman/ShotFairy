//! WPF colours: `ColorConverter` parsing, `#AARRGGBB` formatting, HSV (`ColorConversion`) and the
//! accent brush (solid or diagonal gradient).

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const BLACK: Color = Color::rgb(0, 0, 0);
    pub const WHITE: Color = Color::rgb(255, 255, 255);
    pub const TRANSPARENT: Color = Color::argb(0, 255, 255, 255);
    /// `AnnotationItem.Color` default.
    pub const DEFAULT_STROKE: Color = Color::rgb(49, 92, 245);
    /// `NoteBadgeGeometry.FieldColor`
    pub const FIELD: Color = Color::rgb(42, 49, 64);

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    pub const fn argb(a: u8, r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a }
    }

    pub fn with_alpha(self, a: u8) -> Self {
        Self { a, ..self }
    }

    /// `ColorConverter.ConvertFromString` for `#RGB`, `#ARGB`, `#RRGGBB`, `#AARRGGBB` and common names.
    pub fn parse(value: &str) -> Option<Color> {
        let value = value.trim();
        if let Some(hex) = value.strip_prefix('#') {
            let digits: Option<Vec<u8>> = hex.chars().map(|c| c.to_digit(16).map(|d| d as u8)).collect();
            let d = digits?;
            return match d.len() {
                3 => Some(Color::rgb(d[0] * 17, d[1] * 17, d[2] * 17)),
                4 => Some(Color::argb(d[0] * 17, d[1] * 17, d[2] * 17, d[3] * 17)),
                6 => Some(Color::rgb(d[0] * 16 + d[1], d[2] * 16 + d[3], d[4] * 16 + d[5])),
                8 => Some(Color::argb(d[0] * 16 + d[1], d[2] * 16 + d[3], d[4] * 16 + d[5], d[6] * 16 + d[7])),
                _ => None,
            };
        }
        let named = match value.to_ascii_lowercase().as_str() {
            "black" => Color::BLACK,
            "white" => Color::WHITE,
            "transparent" => Color::TRANSPARENT,
            "red" => Color::rgb(255, 0, 0),
            "green" => Color::rgb(0, 128, 0),
            "lime" => Color::rgb(0, 255, 0),
            "blue" => Color::rgb(0, 0, 255),
            "yellow" => Color::rgb(255, 255, 0),
            "orange" => Color::rgb(255, 165, 0),
            "gray" | "grey" => Color::rgb(128, 128, 128),
            "purple" => Color::rgb(128, 0, 128),
            "cyan" | "aqua" => Color::rgb(0, 255, 255),
            "magenta" | "fuchsia" => Color::rgb(255, 0, 255),
            _ => return None,
        };
        Some(named)
    }

    /// `$"#{A:X2}{R:X2}{G:X2}{B:X2}"` as stored in sessions.
    pub fn to_argb_hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}{:02X}", self.a, self.r, self.g, self.b)
    }

    pub fn to_rgb_hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }

    pub fn to_skia(self) -> tiny_skia::Color {
        tiny_skia::Color::from_rgba8(self.r, self.g, self.b, self.a)
    }

    /// Premultiplied RGBA as f32 0..1.
    pub fn premultiplied(self) -> [f32; 4] {
        let a = self.a as f32 / 255.0;
        [self.r as f32 / 255.0 * a, self.g as f32 / 255.0 * a, self.b as f32 / 255.0 * a, a]
    }
}

/// `ColorConversion.HsvToRgb`
pub fn hsv_to_rgb(hue: f64, saturation: f64, value: f64) -> Color {
    let s = saturation.clamp(0.0, 1.0);
    let v = value.clamp(0.0, 1.0);
    let h = if hue.is_nan() { 0.0 } else { (hue % 360.0 + 360.0) % 360.0 };
    let sector = ((h / 60.0).floor() as i64).rem_euclid(6);
    let f = h / 60.0 - (h / 60.0).floor();
    let p = v * (1.0 - s);
    let q = v * (1.0 - s * f);
    let t = v * (1.0 - s * (1.0 - f));
    let (r, g, b) = match sector {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    let channel = |x: f64| (x * 255.0).round().clamp(0.0, 255.0) as u8;
    Color::rgb(channel(r), channel(g), channel(b))
}

/// `ColorConversion.RgbToHsv`
pub fn rgb_to_hsv(color: Color) -> (f64, f64, f64) {
    let r = color.r as f64 / 255.0;
    let g = color.g as f64 / 255.0;
    let b = color.b as f64 / 255.0;
    let max = r.max(g.max(b));
    let min = r.min(g.min(b));
    let delta = max - min;
    let hue = if delta == 0.0 {
        0.0
    } else if max == r {
        60.0 * (((g - b) / delta + 6.0) % 6.0)
    } else if max == g {
        60.0 * ((b - r) / delta + 2.0)
    } else {
        60.0 * ((r - g) / delta + 4.0)
    };
    (hue, if max == 0.0 { 0.0 } else { delta / max }, max)
}

/// `AccentBrush`: solid, or a gradient from (0,0) to (1,1) of the shape's bounding box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Accent {
    pub start: Color,
    pub end: Option<Color>,
}

impl Accent {
    /// `AccentPalette.Fallback`
    pub const FALLBACK: Accent = Accent { start: Color::rgb(47, 140, 255), end: None };

    pub const fn solid(color: Color) -> Self {
        Self { start: color, end: None }
    }

    pub fn shader(&self, left: f32, top: f32, right: f32, bottom: f32) -> tiny_skia::Shader<'static> {
        match self.end {
            Some(end) if (right - left) > 0.0 || (bottom - top) > 0.0 => tiny_skia::LinearGradient::new(
                tiny_skia::Point::from_xy(left, top),
                tiny_skia::Point::from_xy(right, bottom),
                vec![tiny_skia::GradientStop::new(0.0, self.start.to_skia()), tiny_skia::GradientStop::new(1.0, end.to_skia())],
                tiny_skia::SpreadMode::Pad,
                tiny_skia::Transform::identity(),
            )
            .unwrap_or(tiny_skia::Shader::SolidColor(self.start.to_skia())),
            _ => tiny_skia::Shader::SolidColor(self.start.to_skia()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_formats_wpf_colors() {
        assert_eq!(Color::parse("#FF315CF5"), Some(Color::rgb(49, 92, 245)));
        assert_eq!(Color::parse("#315CF5").unwrap().to_argb_hex(), "#FF315CF5");
        assert_eq!(Color::parse("#8000"), Some(Color::argb(0x88, 0, 0, 0)));
        assert_eq!(Color::parse("Black"), Some(Color::BLACK));
        assert_eq!(Color::parse("#12"), None);
    }

    #[test]
    fn hsv_round_trip() {
        let color = Color::rgb(47, 140, 255);
        let (h, s, v) = rgb_to_hsv(color);
        assert_eq!(hsv_to_rgb(h, s, v), color);
        assert_eq!(hsv_to_rgb(-60.0, 1.0, 1.0), Color::rgb(255, 0, 255));
    }
}
