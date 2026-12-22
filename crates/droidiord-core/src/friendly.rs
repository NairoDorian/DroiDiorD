//! Turn raw scrcpy and adb output into a sentence with a next step.
//!
//! Ported from OMEGUI's `errors.ts` (`classifyScrcpyError`): the last lines of
//! a failed session are matched in order; the first match wins.

/// What the app can do about a classified failure by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Remedy {
    /// Retry the same session with `--audio-codec=aac`.
    RetryWithAac,
    /// Suggest H.264 with encoder constraints ignored.
    TryH264,
    /// The user must accept the RSA prompt on the phone.
    AuthorizeOnPhone,
    /// Restart the adb server.
    RestartAdb,
    /// Nothing automatic; the message says what to change.
    None,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnosis {
    pub title: &'static str,
    pub message: &'static str,
    pub remedy: Remedy,
}

/// How many trailing log lines [`classify`] looks at.
pub const TAIL_LINES: usize = 40;

/// Classify the tail of a failed session's log. `None` when nothing matches.
pub fn classify<S: AsRef<str>>(lines: &[S]) -> Option<Diagnosis> {
    let start = lines.len().saturating_sub(TAIL_LINES);
    let text = lines[start..].iter().map(|l| l.as_ref().to_lowercase()).collect::<Vec<_>>().join("\n");
    let has = |needle: &str| text.contains(needle);

    if has("video encoder '") && has("not found") {
        return Some(Diagnosis {
            title: "Video encoder not found",
            message: "The phone has no video encoder with that name. Pick one from the Encoder list or leave it on Default.",
            remedy: Remedy::TryH264,
        });
    }
    if has("audioencoderexception")
        || (has("c2.android.opus.encoder") && has("error"))
        || (has("audio") && has("encoder") && has("failed"))
    {
        return Some(Diagnosis {
            title: "Audio encoder failed (Opus)",
            message: "The device could not start its Opus audio encoder. Switching --audio-codec to AAC fixes this on affected ROMs.",
            remedy: Remedy::RetryWithAac,
        });
    }
    if has("mediacodec$codecexception")
        || has("mediacodec.codecexception")
        || has("invalidpts")
        || (has("c2.mtk.") && has("error"))
    {
        return Some(Diagnosis {
            title: "Hardware video encoder error",
            message: "The device's video encoder rejected the stream settings (common on MediaTek Dimensity chips or above 4K). Try H.264 with \"Ignore encoder constraints\" on, or a lower max size.",
            remedy: Remedy::TryH264,
        });
    }
    if has("device unauthorized") || has("unauthorized") {
        return Some(Diagnosis {
            title: "USB / wireless debugging not authorized",
            message: "Unlock the phone and tap \"Always allow from this computer\" on the debugging prompt.",
            remedy: Remedy::AuthorizeOnPhone,
        });
    }
    if has("given calling package android does not match") && has("securityexception") {
        return Some(Diagnosis {
            title: "Samsung One UI blocks the IME policy",
            message: "One UI refuses --display-ime-policy=local on non-rooted devices. Clear the IME policy field under App & virtual display.",
            remedy: Remedy::None,
        });
    }
    if has("--window-width and --window-height are disabled when using -x/--flex-display") {
        return Some(Diagnosis {
            title: "Flex display conflicts with the window size",
            message: "scrcpy ignores --window-width and --window-height while --flex-display is on. Clear the window size or turn Flex display off.",
            remedy: Remedy::None,
        });
    }
    if has("address already in use") || has("cannot bind") {
        return Some(Diagnosis {
            title: "adb port or tunnel busy",
            message: "Another adb or scrcpy holds the port. Restart adb from Diagnostics, or turn on Force adb forward.",
            remedy: Remedy::RestartAdb,
        });
    }
    if has("could not find any adb device") || has("no devices/emulators found") {
        return Some(Diagnosis {
            title: "Device not found",
            message: "adb sees no device with that serial. Reconnect the cable or the wireless session, then try again.",
            remedy: Remedy::None,
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opus_failure_asks_for_aac() {
        let lines = ["INFO: Renderer: direct3d", "ERROR: AudioEncoderException: c2.android.opus.encoder"];
        assert_eq!(classify(&lines).map(|d| d.remedy), Some(Remedy::RetryWithAac));
    }

    #[test]
    fn mediatek_encoder_failure_suggests_h264() {
        let lines = ["E: MediaCodec$CodecException: Error 0xfffffff4"];
        assert_eq!(classify(&lines).map(|d| d.remedy), Some(Remedy::TryH264));
    }

    #[test]
    fn missing_encoder_is_a_video_problem() {
        let lines = ["[server] ERROR: Video encoder 'OMX.bogus' for h264 not found", "List of video encoders:"];
        assert_eq!(classify(&lines).map(|d| d.remedy), Some(Remedy::TryH264));
    }

    #[test]
    fn unauthorized_device_points_at_the_phone() {
        let lines = ["adb: device unauthorized."];
        assert_eq!(classify(&lines).map(|d| d.remedy), Some(Remedy::AuthorizeOnPhone));
    }

    #[test]
    fn only_the_tail_is_read() {
        let mut lines = vec!["ERROR: AudioEncoderException".to_string()];
        lines.extend((0..TAIL_LINES).map(|i| format!("INFO: line {i}")));
        assert_eq!(classify(&lines), None);
    }

    #[test]
    fn unrelated_output_is_not_classified() {
        assert_eq!(classify(&["INFO: Device: Pixel 8"]), None);
    }
}
