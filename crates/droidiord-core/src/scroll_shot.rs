//! Vertical scrolling screenshot overlap stitcher with static header/footer removal.
//!
//! Operates on pure RGBA8 frames so `droidiord-core` needs no extra image crate;
//! PNG decoding and encoding stay in `apps/droidiord`.

use crate::error::{Error, Result};

/// Maximum stitched output height in pixels to guard memory on infinite-scroll feeds.
pub const MAX_OUTPUT_HEIGHT: u32 = 24_000;
const STICKY_ROW_MAD: f32 = 4.0;
const OVERLAP_MAX_MAD: f32 = 14.0;
const MIN_SCROLL_ADVANCE: u32 = 16;

#[derive(Debug, Clone)]
pub struct RgbaFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct StitchResult {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub frames_used: usize,
    pub stop_reason: &'static str,
}

fn validate_frame(frame: &RgbaFrame) -> Result<()> {
    let expected = (frame.width as usize)
        .checked_mul(frame.height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| Error::other("frame dimensions overflow"))?;
    if frame.width == 0 || frame.height == 0 || frame.rgba.len() != expected {
        return Err(Error::other("invalid RGBA frame dimensions or buffer length"));
    }
    Ok(())
}

fn row_mad(a: &RgbaFrame, ay: u32, b: &RgbaFrame, by: u32, stride_px: usize) -> f32 {
    let w = a.width as usize;
    let ra = ay as usize * w * 4;
    let rb = by as usize * w * 4;
    let mut sum = 0u64;
    let mut samples = 0u64;
    let mut x = 0usize;
    while x < w {
        let oa = ra + x * 4;
        let ob = rb + x * 4;
        sum += a.rgba[oa].abs_diff(b.rgba[ob]) as u64;
        sum += a.rgba[oa + 1].abs_diff(b.rgba[ob + 1]) as u64;
        sum += a.rgba[oa + 2].abs_diff(b.rgba[ob + 2]) as u64;
        samples += 3;
        x += stride_px;
    }
    if samples == 0 { 0.0 } else { sum as f32 / samples as f32 }
}

/// True when two frames have nearly identical RGB content (used to detect end of scroll).
pub fn frames_nearly_equal(a: &RgbaFrame, b: &RgbaFrame) -> bool {
    if a.width != b.width || a.height != b.height || a.width == 0 || a.height == 0 {
        return false;
    }
    let Some(expected) = (a.width as usize).checked_mul(a.height as usize).and_then(|px| px.checked_mul(4)) else {
        return false;
    };
    if a.rgba.len() != expected || b.rgba.len() != expected {
        return false;
    }
    let sx = (a.width as usize / 48).max(1);
    let sy = (a.height as usize / 48).max(1);
    let mut total = 0.0_f32;
    let mut rows = 0u32;
    let mut y = 0u32;
    while y < a.height {
        total += row_mad(a, y, b, y, sx);
        rows += 1;
        y += sy as u32;
    }
    rows > 0 && (total / rows as f32) <= 2.5
}

fn detect_sticky_top(prev: &RgbaFrame, next: &RgbaFrame, stride_px: usize) -> u32 {
    let limit = (prev.height.min(next.height) / 3).max(1);
    let mut top = 0u32;
    while top < limit && row_mad(prev, top, next, top, stride_px) <= STICKY_ROW_MAD {
        top += 1;
    }
    top
}

fn detect_sticky_bottom(prev: &RgbaFrame, next: &RgbaFrame, stride_px: usize) -> u32 {
    let limit = (prev.height.min(next.height) / 3).max(1);
    let mut bot = 0u32;
    while bot < limit && row_mad(prev, prev.height - 1 - bot, next, next.height - 1 - bot, stride_px) <= STICKY_ROW_MAD
    {
        bot += 1;
    }
    bot
}

/// Finds the `prev` row `y` (within `[top, prev_end - strip_h]`) that best matches
/// `next`'s rows `[next_top, next_top + strip_h)`. Returns `(best_y, mad)`.
fn find_overlap_y(prev: &RgbaFrame, next: &RgbaFrame, top: u32, bottom: u32, stride_px: usize) -> Option<(u32, f32)> {
    let h = prev.height.min(next.height);
    if top + bottom >= h.saturating_sub(24) {
        return None;
    }
    let band_h = h - top - bottom;
    let strip_h = 48u32.min((band_h / 3).max(8));
    let search_start = top.saturating_add(MIN_SCROLL_ADVANCE);
    let search_end = (h - bottom).saturating_sub(strip_h);
    if search_end < search_start {
        return None;
    }
    // Check a vertical band using coarse row sampling (every 2 rows) for speed.
    let row_step = if strip_h >= 24 { 2u32 } else { 1u32 };
    let mut best_y = None;
    let mut best_mad = f32::MAX;
    for y in search_start..=search_end {
        let mut sum = 0.0_f32;
        let mut count = 0u32;
        let mut sy = 0u32;
        while sy < strip_h {
            sum += row_mad(prev, y + sy, next, top + sy, stride_px);
            count += 1;
            sy += row_step;
            if sum / count as f32 > best_mad && count >= 4 {
                break;
            }
        }
        let mad = if count == 0 { f32::MAX } else { sum / count as f32 };
        if mad < best_mad {
            best_mad = mad;
            best_y = Some(y);
        }
    }
    best_y.map(|y| (y, best_mad))
}

fn push_rows(dst: &mut Vec<u8>, src: &RgbaFrame, y_start: u32, y_end: u32) {
    if y_end <= y_start {
        return;
    }
    let row_bytes = src.width as usize * 4;
    let start = y_start as usize * row_bytes;
    let end = y_end as usize * row_bytes;
    dst.extend_from_slice(&src.rgba[start..end]);
}

/// Stitches consecutive downward-scrolled RGBA8 frames into one tall image,
/// stripping duplicate static top headers and bottom navigation bars.
pub fn stitch_vertical_rgba(frames: &[RgbaFrame]) -> Result<StitchResult> {
    if frames.is_empty() {
        return Err(Error::other("no screenshots to stitch"));
    }
    for f in frames {
        validate_frame(f)?;
    }
    let width = frames[0].width;
    let height = frames[0].height;
    if frames.iter().any(|f| f.width != width || f.height != height) {
        return Err(Error::other("all frames must have the same dimensions"));
    }
    if frames.len() == 1 {
        return Ok(StitchResult {
            width,
            height,
            rgba: frames[0].rgba.clone(),
            frames_used: 1,
            stop_reason: "single frame",
        });
    }

    let stride_px = (width as usize / 64).max(1);
    let mut out = Vec::with_capacity((width as usize) * (height as usize) * 4 * frames.len().min(3));
    let mut out_height = 0u32;
    let mut frames_used = 1usize;
    let mut stop_reason = "completed";

    // Seed with frame 0 excluding its bottom sticky bar (re-attached from the final frame).
    let first_sticky_bot = detect_sticky_bottom(&frames[0], &frames[1], stride_px);
    let initial_end = height.saturating_sub(first_sticky_bot);
    push_rows(&mut out, &frames[0], 0, initial_end);
    out_height += initial_end;
    let mut last_bottom_bar = first_sticky_bot;

    for pair in frames.windows(2) {
        let (prev, next) = (&pair[0], &pair[1]);
        if frames_nearly_equal(prev, next) {
            stop_reason = "reached end of scroll";
            break;
        }
        let sticky_top = detect_sticky_top(prev, next, stride_px);
        let sticky_bot = detect_sticky_bottom(prev, next, stride_px);
        if sticky_top + sticky_bot >= height.saturating_sub(24) {
            stop_reason = "reached end of scroll";
            break;
        }
        let Some((overlap_y, mad)) = find_overlap_y(prev, next, sticky_top, sticky_bot, stride_px) else {
            stop_reason = "reached end of scroll";
            break;
        };
        if mad > OVERLAP_MAX_MAD {
            stop_reason = "no clean overlap";
            break;
        }
        let dy = overlap_y.saturating_sub(sticky_top);
        if dy < MIN_SCROLL_ADVANCE {
            stop_reason = "reached end of scroll";
            break;
        }
        // `prev` was emitted up to `height - last_bottom_bar`, so even if `sticky_bot` shifts
        // between consecutive frame pairs, continuing from `last_bottom_bar` avoids dropping or
        // duplicating rows.
        let prev_emitted_end = height.saturating_sub(last_bottom_bar);
        let next_dynamic_end = height.saturating_sub(sticky_bot);
        let append_start = prev_emitted_end.saturating_sub(dy).max(sticky_top);
        let append_end = next_dynamic_end;
        let add_h = append_end.saturating_sub(append_start);
        if out_height + add_h + sticky_bot > MAX_OUTPUT_HEIGHT {
            stop_reason = "reached maximum height";
            break;
        }
        push_rows(&mut out, next, append_start, append_end);
        out_height += add_h;
        last_bottom_bar = sticky_bot;
        frames_used += 1;
    }

    if last_bottom_bar > 0 {
        let last_frame = &frames[frames_used - 1];
        push_rows(&mut out, last_frame, height - last_bottom_bar, height);
        out_height += last_bottom_bar;
    }

    Ok(StitchResult { width, height: out_height, rgba: out, frames_used, stop_reason })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_canvas(width: u32, total_h: u32) -> Vec<[u8; 4]> {
        (0..total_h)
            .flat_map(|y| {
                (0..width).map(move |x| {
                    // Distinct non-repeating per-row colors so overlap matching is unambiguous.
                    let r = ((y.wrapping_mul(17) ^ x.wrapping_mul(3)) & 0xff) as u8;
                    let g = ((y.wrapping_mul(41) + x.wrapping_mul(5)) & 0xff) as u8;
                    let b = ((y.wrapping_mul(73) ^ (y / 4).wrapping_mul(29)) & 0xff) as u8;
                    [r, g, b, 255]
                })
            })
            .collect()
    }

    fn capture_window(
        canvas: &[[u8; 4]],
        width: u32,
        win_h: u32,
        top_bar: u32,
        bot_bar: u32,
        scroll_y: u32,
    ) -> RgbaFrame {
        let mut rgba = Vec::with_capacity((width * win_h * 4) as usize);
        for y in 0..win_h {
            for x in 0..width {
                let px = if y < top_bar {
                    [20, 30, 40, 255]
                } else if y >= win_h - bot_bar {
                    [240, 240, 245, 255]
                } else {
                    canvas[((scroll_y + (y - top_bar)) * width + x) as usize]
                };
                rgba.extend_from_slice(&px);
            }
        }
        RgbaFrame { width, height: win_h, rgba }
    }

    #[test]
    fn stitches_four_scrolled_frames_with_sticky_bars() {
        let (w, win_h, top_bar, bot_bar) = (64u32, 240u32, 40u32, 48u32);
        let dyn_h = win_h - top_bar - bot_bar; // 152
        let scroll_step = 80u32;
        let canvas_h = dyn_h + scroll_step * 3; // 392
        let canvas = synthetic_canvas(w, canvas_h);
        let frames: Vec<RgbaFrame> =
            (0..4).map(|i| capture_window(&canvas, w, win_h, top_bar, bot_bar, i * scroll_step)).collect();
        let stitched = stitch_vertical_rgba(&frames).unwrap();
        assert_eq!(stitched.frames_used, 4);
        assert_eq!(stitched.width, w);
        assert_eq!(stitched.height, top_bar + canvas_h + bot_bar);
        // Verify first dynamic row and last dynamic row match ground truth exactly.
        let first_dyn_off = (top_bar * w * 4) as usize;
        assert_eq!(&stitched.rgba[first_dyn_off..first_dyn_off + 4], &canvas[0]);
        let last_dyn_off = ((top_bar + canvas_h - 1) * w * 4) as usize;
        let last_canvas_px = canvas[((canvas_h - 1) * w) as usize];
        assert_eq!(&stitched.rgba[last_dyn_off..last_dyn_off + 4], &last_canvas_px);
    }

    #[test]
    fn stops_early_on_duplicate_trailing_frame() {
        let (w, win_h, top_bar, bot_bar) = (64u32, 200u32, 24u32, 24u32);
        let canvas = synthetic_canvas(w, 300);
        let f0 = capture_window(&canvas, w, win_h, top_bar, bot_bar, 0);
        let f1 = capture_window(&canvas, w, win_h, top_bar, bot_bar, 60);
        let f2 = f1.clone();
        let stitched = stitch_vertical_rgba(&[f0, f1, f2]).unwrap();
        assert_eq!(stitched.frames_used, 2);
        assert_eq!(stitched.stop_reason, "reached end of scroll");
    }

    #[test]
    fn single_frame_passes_through() {
        let f = RgbaFrame { width: 4, height: 4, rgba: vec![10; 64] };
        let res = stitch_vertical_rgba(&[f]).unwrap();
        assert_eq!((res.width, res.height, res.frames_used), (4, 4, 1));
    }

    #[test]
    fn frames_nearly_equal_rejects_short_buffer_without_panicking() {
        let a = RgbaFrame { width: 4, height: 4, rgba: vec![0; 10] };
        let b = RgbaFrame { width: 4, height: 4, rgba: vec![0; 64] };
        assert!(!frames_nearly_equal(&a, &b));
    }

    #[test]
    fn handles_blank_top_band_and_varying_bottom_bar() {
        let (w, win_h, top_bar) = (64u32, 240u32, 32u32);
        let mut canvas = synthetic_canvas(w, 400);
        // First 60 dynamic rows uniform white (blank margin below top header).
        for px in canvas.iter_mut().take((w * 60) as usize) {
            *px = [250, 250, 250, 255];
        }
        let f0 = capture_window(&canvas, w, win_h, top_bar, 40, 0);
        let f1 = capture_window(&canvas, w, win_h, top_bar, 40, 72);
        // Slightly taller bottom sticky bar on the trailing pair (e.g. toast/bar change).
        let f2 = capture_window(&canvas, w, win_h, top_bar, 56, 136);
        let res = stitch_vertical_rgba(&[f0, f1, f2]).unwrap();
        assert_eq!(res.frames_used, 3);
        assert!(res.height > win_h + 100);
    }
}
