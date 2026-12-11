//! `RegionBlur` (3-pass box blur inside a region, shaped by `ShapeMask`) and `ShapeMask`.

use shotfairy_core::models::AnnotationShape;

use crate::geometry::IntRect;
use crate::image::RgbaImage;

const PASS_COUNT: usize = 3;
const MAXIMUM_RADIUS: i32 = 512;
pub const MAXIMUM_CORNER_RADIUS: f64 = 14.0;

/// `RegionBlur.RadiusFor`
pub fn radius_for(width: f64, height: f64) -> i32 {
    (width.min(height) / 12.0).clamp(6.0, 36.0).round() as i32
}

/// `ShapeMask.CornerRadius`
pub fn corner_radius(width: f64, height: f64) -> f64 {
    MAXIMUM_CORNER_RADIUS.min(width.min(height) / 4.0)
}

/// `ShapeMask.Coverage`: 0..1 coverage of pixel (`x`, `y`) of a `width`×`height` box.
pub fn coverage(shape: AnnotationShape, width: f64, height: f64, x: f64, y: f64) -> f64 {
    if width <= 0.0 || height <= 0.0 {
        return 0.0;
    }
    if shape == AnnotationShape::Rectangle {
        return 1.0;
    }
    let cx = x + 0.5 - width / 2.0;
    let cy = y + 0.5 - height / 2.0;
    let distance = if shape == AnnotationShape::Ellipse {
        ellipse_distance(cx, cy, width / 2.0, height / 2.0)
    } else {
        rounded_distance(cx, cy, width / 2.0, height / 2.0, corner_radius(width, height))
    };
    (0.5 - distance).clamp(0.0, 1.0)
}

fn ellipse_distance(x: f64, y: f64, rx: f64, ry: f64) -> f64 {
    if rx <= 0.0 || ry <= 0.0 {
        return f64::INFINITY;
    }
    let value = x * x / (rx * rx) + y * y / (ry * ry);
    let gradient = 2.0 * (x * x / (rx * rx * rx * rx) + y * y / (ry * ry * ry * ry)).sqrt();
    if gradient <= f64::EPSILON {
        -rx.min(ry)
    } else {
        (value - 1.0) / gradient
    }
}

fn rounded_distance(x: f64, y: f64, half_width: f64, half_height: f64, radius: f64) -> f64 {
    let qx = x.abs() - (half_width - radius);
    let qy = y.abs() - (half_height - radius);
    (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - radius
}

fn clip(region: IntRect, width: u32, height: u32) -> Option<IntRect> {
    if region.width <= 0 || region.height <= 0 {
        return None;
    }
    let x0 = (region.x as i64).clamp(0, width as i64);
    let y0 = (region.y as i64).clamp(0, height as i64);
    let x1 = (region.x as i64 + region.width as i64).clamp(0, width as i64);
    let y1 = (region.y as i64 + region.height as i64).clamp(0, height as i64);
    (x1 > x0 && y1 > y0).then(|| IntRect::new(x0 as i32, y0 as i32, (x1 - x0) as i32, (y1 - y0) as i32))
}

/// `RegionBlur.Apply` in place.
pub fn apply(image: &mut RgbaImage, pixel_region: IntRect, radius: i32, shape: AnnotationShape) {
    assert!((1..=MAXIMUM_RADIUS).contains(&radius), "Blur radius must be between 1 and 512 pixels.");
    let Some(region) = clip(pixel_region, image.width, image.height) else { return };
    let full_stride = image.width as usize * 4;
    let stride = region.width as usize * 4;
    let rows = region.height as usize;
    let mut work = vec![0u8; stride * rows];
    for row in 0..rows {
        let src = (region.y as usize + row) * full_stride + region.x as usize * 4;
        work[row * stride..(row + 1) * stride].copy_from_slice(&image.data[src..src + stride]);
    }
    let untouched = (shape != AnnotationShape::Rectangle).then(|| work.clone());
    let mut temp = vec![0u8; work.len()];
    for _ in 0..PASS_COUNT {
        blur_horizontal(&work, &mut temp, region.width as usize, rows, stride, radius);
        blur_vertical(&temp, &mut work, region.width as usize, rows, stride, radius);
    }
    if let Some(untouched) = untouched {
        for i in 0..rows {
            for j in 0..region.width as usize {
                let c = coverage(
                    shape,
                    pixel_region.width as f64,
                    pixel_region.height as f64,
                    (region.x - pixel_region.x) as f64 + j as f64,
                    (region.y - pixel_region.y) as f64 + i as f64,
                );
                if c >= 1.0 {
                    continue;
                }
                let offset = i * stride + j * 4;
                for k in 0..4 {
                    work[offset + k] = (untouched[offset + k] as f64 * (1.0 - c) + work[offset + k] as f64 * c).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    }
    for row in 0..rows {
        let dst = (region.y as usize + row) * full_stride + region.x as usize * 4;
        image.data[dst..dst + stride].copy_from_slice(&work[row * stride..(row + 1) * stride]);
    }
}

fn add(pixels: &[u8], offset: usize, sums: &mut [i32; 4], sign: i32) {
    for i in 0..4 {
        sums[i] += sign * pixels[offset + i] as i32;
    }
}

fn write_average(pixels: &mut [u8], offset: usize, sums: &[i32; 4], divisor: i32) {
    for i in 0..4 {
        pixels[offset + i] = ((sums[i] + divisor / 2) / divisor) as u8;
    }
}

fn blur_horizontal(source: &[u8], destination: &mut [u8], width: usize, height: usize, stride: usize, radius: i32) {
    let divisor = radius * 2 + 1;
    let last = width as i32 - 1;
    for i in 0..height {
        let mut sums = [0i32; 4];
        for j in -radius..=radius {
            add(source, i * stride + j.clamp(0, last) as usize * 4, &mut sums, 1);
        }
        for k in 0..width as i32 {
            write_average(destination, i * stride + k as usize * 4, &sums, divisor);
            add(source, i * stride + (k - radius).clamp(0, last) as usize * 4, &mut sums, -1);
            add(source, i * stride + (k + radius + 1).clamp(0, last) as usize * 4, &mut sums, 1);
        }
    }
}

fn blur_vertical(source: &[u8], destination: &mut [u8], width: usize, height: usize, stride: usize, radius: i32) {
    let divisor = radius * 2 + 1;
    let last = height as i32 - 1;
    for i in 0..width {
        let mut sums = [0i32; 4];
        for j in -radius..=radius {
            add(source, j.clamp(0, last) as usize * stride + i * 4, &mut sums, 1);
        }
        for k in 0..height as i32 {
            write_average(destination, k as usize * stride + i * 4, &sums, divisor);
            add(source, (k - radius).clamp(0, last) as usize * stride + i * 4, &mut sums, -1);
            add(source, (k + radius + 1).clamp(0, last) as usize * stride + i * 4, &mut sums, 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blur_only_touches_region_and_averages() {
        let mut image = RgbaImage::filled(20, 20, [0, 0, 0, 255]);
        let center = (10 * 20 + 10) * 4;
        image.data[center] = 255;
        apply(&mut image, IntRect::new(5, 5, 10, 10), 6, AnnotationShape::Rectangle);
        assert!(image.data[center] < 255 && image.data[center] > 0);
        assert_eq!(image.data[0], 0);
        assert_eq!(radius_for(120.0, 1000.0), 10);
        assert_eq!(coverage(AnnotationShape::Ellipse, 10.0, 10.0, 0.0, 0.0), 0.0);
        assert_eq!(coverage(AnnotationShape::Ellipse, 10.0, 10.0, 5.0, 5.0), 1.0);
    }
}
