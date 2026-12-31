//! The black hooded cat who guards a file that can't be shown.

use super::{Picture, Trouble};

/// The picture for a trouble with its longer side `side` pixels; `None` when there is no room for it
/// to be recognised.
pub fn scaled(trouble: Trouble, side: f64) -> Option<Picture> {
    if !side.is_finite() || side < 48.0 {
        return None;
    }
    let png: &[u8] = match trouble {
        Trouble::Password => include_bytes!("../../art/locked.png"),
        Trouble::Damaged | Trouble::TooLarge => include_bytes!("../../art/not-shown.png"),
    };
    let mut reader = png::Decoder::new(std::io::Cursor::new(png)).read_info().ok()?;
    let mut bytes = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut bytes).ok()?;
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    shrink(&bytes, info.width as usize, info.height as usize, side)
}

/// Averages whole areas, weighted by how much they cover, so thin outlines stay smooth.
fn shrink(rgba: &[u8], width: usize, height: usize, side: f64) -> Option<Picture> {
    let factor = side / width.max(height) as f64;
    let size = |v: usize| ((v as f64 * factor).round() as usize).max(1);
    let (w, h) = (size(width), size(height));
    let span = |i: usize, to: usize, from: usize| {
        let start = i * from / to;
        start..((i + 1) * from).div_ceil(to).clamp(start + 1, from)
    };
    let mut pixels = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let (mut sum, mut alpha, mut count) = ([0u64; 3], 0u64, 0u64);
            for sy in span(y, h, height) {
                for sx in span(x, w, width) {
                    let at = (sy * width + sx) * 4;
                    let &[r, g, b, a] = rgba.get(at..at + 4)?.first_chunk::<4>()?;
                    for (s, c) in sum.iter_mut().zip([r, g, b]) {
                        *s += u64::from(c) * u64::from(a);
                    }
                    alpha += u64::from(a);
                    count += 1;
                }
            }
            let [r, g, b] = sum.map(|s| s.checked_div(alpha).unwrap_or(0) as u32);
            pixels.push(((alpha / count.max(1)) as u32) << 24 | r << 16 | g << 8 | b);
        }
    }
    Some(Picture { width: w, height: h, pixels })
}
