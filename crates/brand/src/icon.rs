//! The product's icon, drawn in code: the tray shows its pixels and the Windows build embeds it as
//! the executable's icon (`apps/droidiord/build.rs`), so a new look is made in this one place.

const ACCENT: [u8; 3] = [0x38, 0xbd, 0xf8];
const BODY: [u8; 3] = [0xff, 0xff, 0xff];
const SCREEN: [u8; 3] = [0x0f, 0x17, 0x2a];
/// Samples per pixel along each axis: edges stay smooth down to 16 px.
const SAMPLES: u32 = 4;

/// The colour at a point of the unit square, `None` outside the badge.
fn paint(x: f32, y: f32) -> Option<[u8; 3]> {
    let in_box = |l: f32, t: f32, r: f32, b: f32| x >= l && x <= r && y >= t && y <= b;
    if in_box(0.40, 0.27, 0.60, 0.70) {
        Some(SCREEN)
    } else if in_box(0.34, 0.18, 0.66, 0.82) {
        Some(BODY)
    } else if (x - 0.5).powi(2) + (y - 0.5).powi(2) <= 0.25 {
        Some(ACCENT)
    } else {
        None
    }
}

/// The icon's pixels, RGBA, `size` by `size`: a phone on a round badge in the accent colour.
pub fn icon_rgba(size: u32) -> Vec<u8> {
    let scale = (size * SAMPLES) as f32;
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let (mut sum, mut hits) = ([0u32; 3], 0u32);
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let fx = ((x * SAMPLES + sx) as f32 + 0.5) / scale;
                    let fy = ((y * SAMPLES + sy) as f32 + 0.5) / scale;
                    if let Some(colour) = paint(fx, fy) {
                        sum.iter_mut().zip(colour).for_each(|(s, c)| *s += u32::from(c));
                        hits += 1;
                    }
                }
            }
            let channel = |s: u32| (s + hits / 2).checked_div(hits).unwrap_or(0) as u8;
            let alpha = (hits * 255 / (SAMPLES * SAMPLES)) as u8;
            out.extend_from_slice(&[channel(sum[0]), channel(sum[1]), channel(sum[2]), alpha]);
        }
    }
    out
}

/// A Windows `.ico` file holding the icon at each of `sizes` (1 to 256 px), as 32-bit images.
pub fn icon_ico(sizes: &[u32]) -> Vec<u8> {
    let valid: Vec<u32> = sizes.iter().copied().filter(|&s| s > 0).collect();
    let images: Vec<Vec<u8>> = valid.iter().map(|&size| ico_image(size)).collect();
    let mut out = vec![0, 0, 1, 0];
    out.extend_from_slice(&(valid.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * valid.len();
    for (&size, image) in valid.iter().zip(&images) {
        // The directory says 0 for 256.
        let side = if size >= 256 { 0 } else { size as u8 };
        out.extend_from_slice(&[side, side, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&(image.len() as u32).to_le_bytes());
        out.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += image.len();
    }
    images.into_iter().for_each(|image| out.extend(image));
    out
}

/// One image of an `.ico`: a BITMAPINFOHEADER (height doubled, as icons count the mask), the
/// pixels bottom-up in BGRA, then an all-clear AND mask, since the alpha channel already says
/// what is transparent.
fn ico_image(size: u32) -> Vec<u8> {
    let rgba = icon_rgba(size);
    let mut out = Vec::with_capacity(40 + rgba.len());
    for value in [40, size, size * 2] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    // Compression, image size, resolution and palette: all zero for plain 32-bit pixels.
    out.extend_from_slice(&[0; 24]);
    for row in rgba.chunks_exact(size as usize * 4).rev() {
        for &[r, g, b, a] in row.as_chunks::<4>().0 {
            out.extend_from_slice(&[b, g, r, a]);
        }
    }
    let mask_row = size.div_ceil(32) * 4;
    out.resize(out.len() + (mask_row * size) as usize, 0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_is_a_badge_with_clear_corners() {
        let rgba = icon_rgba(32);
        assert_eq!(rgba.len(), 32 * 32 * 4);
        let at = |x: usize, y: usize| &rgba[(y * 32 + x) * 4..(y * 32 + x) * 4 + 4];
        assert_eq!(at(0, 0)[3], 0, "corners stay transparent");
        assert_eq!(at(16, 2), [0x38, 0xbd, 0xf8, 0xff], "badge in the accent colour");
        assert_eq!(at(16, 16), [0x0f, 0x17, 0x2a, 0xff], "the phone's screen in the middle");
        assert!(
            rgba.as_chunks::<4>().0.iter().any(|p| p[3] > 0 && p[3] < 255),
            "the badge's edge is smoothed, not stepped"
        );
    }

    #[test]
    fn ico_directory_points_at_each_image() {
        let sizes = [16, 32, 256];
        let ico = icon_ico(&sizes);
        let u16_at = |i: usize| u16::from_le_bytes([ico[i], ico[i + 1]]) as usize;
        let u32_at = |i: usize| u32::from_le_bytes([ico[i], ico[i + 1], ico[i + 2], ico[i + 3]]) as usize;
        assert_eq!((u16_at(0), u16_at(2), u16_at(4)), (0, 1, 3));
        let mut end = 6 + 16 * sizes.len();
        for (n, &size) in sizes.iter().enumerate() {
            let entry = 6 + 16 * n;
            assert_eq!(ico[entry] as u32, size % 256);
            assert_eq!(u16_at(entry + 6), 32);
            let (len, offset) = (u32_at(entry + 8), u32_at(entry + 12));
            assert_eq!(offset, end, "images follow each other");
            assert_eq!(u32_at(offset), 40);
            assert_eq!(u32_at(offset + 4), size as usize);
            assert_eq!(u32_at(offset + 8), 2 * size as usize);
            assert_eq!(len, 40 + (size * size * 4 + size.div_ceil(32) * 4 * size) as usize);
            end += len;
        }
        assert_eq!(end, ico.len());
    }
}
