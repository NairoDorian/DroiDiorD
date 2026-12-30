//! In-process frame OCR (Windows WinRT `OcrEngine`) and scroll-stitching merge.
//!
//! Uses `SoftwareBitmap::CreateCopyFromBuffer(..., BitmapPixelFormat::Bgra8)` so
//! `droidiord-mirror` BGRA frames feed directly into OCR without channel swaps,
//! and deduplicates overlapping lines across scrolled captures (pattern learned
//! from `zenvyzenshiro/zenlink`).

use crate::error::{Error, Result};

/// Recognizes text from a tightly packed BGRA8 image buffer (`width * height * 4`).
pub fn recognize_bgra(bgra: &[u8], width: u32, height: u32) -> Result<String> {
    if width == 0 || height == 0 {
        return Err(Error::other("OCR image dimensions must be non-zero"));
    }
    let expected = (width as usize).checked_mul(height as usize).and_then(|px| px.checked_mul(4));
    if expected != Some(bgra.len()) {
        return Err(Error::other("OCR image buffer size does not match width × height × 4"));
    }
    recognize_bgra_platform(bgra, width, height)
}

#[cfg(windows)]
fn recognize_bgra_platform(bgra: &[u8], width: u32, height: u32) -> Result<String> {
    use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Security::Cryptography::CryptographicBuffer;
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

    // Safe to call repeatedly per worker thread; ignore RPC_E_CHANGED_MODE if already STA.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let buf = CryptographicBuffer::CreateFromByteArray(bgra).map_err(|e| Error::other(format!("OCR buffer: {e}")))?;
    let bmp = SoftwareBitmap::CreateCopyFromBuffer(&buf, BitmapPixelFormat::Bgra8, width as i32, height as i32)
        .map_err(|e| Error::other(format!("OCR bitmap: {e}")))?;
    let engine = OcrEngine::TryCreateFromUserProfileLanguages()
        .map_err(|e| Error::other(format!("OCR engine unavailable: {e}")))?;
    let result = engine
        .RecognizeAsync(&bmp)
        .map_err(|e| Error::other(format!("OCR start failed: {e}")))?
        .join()
        .map_err(|e| Error::other(format!("OCR failed: {e}")))?;
    if let Ok(lines) = result.Lines() {
        let mut out = Vec::with_capacity(lines.Size().unwrap_or(0) as usize);
        for i in 0..lines.Size().unwrap_or(0) {
            if let Ok(line) = lines.GetAt(i)
                && let Ok(text) = line.Text()
            {
                let s = text.to_string_lossy();
                if !s.trim().is_empty() {
                    out.push(s);
                }
            }
        }
        if !out.is_empty() {
            return Ok(out.join("\n"));
        }
    }
    result.Text().map(|t| t.to_string_lossy()).map_err(|e| Error::other(format!("OCR text: {e}")))
}

#[cfg(not(windows))]
fn recognize_bgra_platform(_bgra: &[u8], _width: u32, _height: u32) -> Result<String> {
    Err(Error::other("in-process OCR is currently available on Windows only"))
}

fn normalize_line(line: &str) -> String {
    line.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// Stitches two consecutive OCR captures taken while scrolling by dropping the
/// longest normalized suffix of `existing` that matches a prefix of `next`.
pub fn merge_scroll_ocr(existing: &str, next: &str) -> String {
    let a: Vec<&str> = existing.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let b: Vec<&str> = next.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    if a.is_empty() {
        return b.join("\n");
    }
    if b.is_empty() {
        return a.join("\n");
    }
    let an: Vec<String> = a.iter().map(|l| normalize_line(l)).collect();
    let bn: Vec<String> = b.iter().map(|l| normalize_line(l)).collect();
    let max_overlap = an.len().min(bn.len());
    let overlap = (1..=max_overlap).rev().find(|&k| an[an.len() - k..] == bn[..k]).unwrap_or(0);
    let mut merged: Vec<&str> = Vec::with_capacity(a.len() + b.len() - overlap);
    merged.extend_from_slice(&a);
    merged.extend_from_slice(&b[overlap..]);
    merged.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_scroll_ocr_deduplicates_overlapping_lines() {
        let first = "Header\nLine one\nLine two\nLine three";
        let second = "line  two\nLine three\nLine four\nLine five";
        assert_eq!(merge_scroll_ocr(first, second), "Header\nLine one\nLine two\nLine three\nLine four\nLine five");
    }

    #[test]
    fn merge_scroll_ocr_handles_disjoint_and_duplicate_captures() {
        let a = "Alpha\nBeta";
        assert_eq!(merge_scroll_ocr(a, "Alpha\nBeta"), "Alpha\nBeta");
        assert_eq!(merge_scroll_ocr(a, "Gamma\nDelta"), "Alpha\nBeta\nGamma\nDelta");
        assert_eq!(merge_scroll_ocr("", "Only"), "Only");
        assert_eq!(merge_scroll_ocr("Only", ""), "Only");
    }

    #[test]
    fn rejects_invalid_bgra_dimensions() {
        assert!(recognize_bgra(&[], 0, 10).is_err());
        assert!(recognize_bgra(&[0u8; 10], 2, 2).is_err());
    }
}
