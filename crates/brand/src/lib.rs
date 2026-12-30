//! The product's name and every identity derived from it, in one place.
//!
//! "DroiDiorD" is a working title. To rename the product, edit the constants
//! below and follow `docs/RENAME.md`. Code never spells the name itself: it
//! uses these constants, so on-disk paths, the install, the update channel and
//! environment variables all follow.

mod icon;
pub use icon::{icon_ico, icon_rgba};

/// Display name: window titles, messages, shortcuts, folder names.
pub const NAME: &str = "DroiDiorD";
/// Lower-case identifier: executable stem, file names, release assets.
pub const SLUG: &str = "droidiord";
/// Prefix of every environment variable the app and its tooling read.
pub const ENV_PREFIX: &str = "DROIDIORD";
/// GitHub repository that hosts the release lanes (`owner/name`).
pub const REPO: &str = "NairoDorian/DroiDiorD";
/// Shown as the publisher in Windows "Installed apps".
pub const PUBLISHER: &str = "DroiDiorD contributors";

/// Earlier display names, newest first. After a rename, add the old [`NAME`]
/// here so the data folder of an existing install is moved, not orphaned.
pub const PREVIOUS_NAMES: &[&str] = &[];

/// `{ENV_PREFIX}_{suffix}`, e.g. `env("BIN_DIR")` gives `DROIDIORD_BIN_DIR`.
pub fn env(suffix: &str) -> String {
    format!("{ENV_PREFIX}_{suffix}")
}

/// The value of [`env()`]`(suffix)`, if set and not empty.
pub fn env_var(suffix: &str) -> Option<String> {
    std::env::var(env(suffix)).ok().filter(|v| !v.trim().is_empty())
}

/// HTTP user agent: `NAME/version`.
pub fn user_agent() -> String {
    format!("{NAME}/{}", env!("CARGO_PKG_VERSION"))
}

/// The main executable's file name on this platform.
pub fn exe_file() -> String {
    if cfg!(windows) { format!("{SLUG}.exe") } else { SLUG.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identities_stay_consistent() {
        assert_eq!(SLUG, SLUG.to_ascii_lowercase());
        assert!(SLUG.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'));
        assert_eq!(ENV_PREFIX, ENV_PREFIX.to_ascii_uppercase());
        assert_eq!(env("BIN_DIR"), format!("{ENV_PREFIX}_BIN_DIR"));
        assert_eq!(REPO.split('/').count(), 2);
        assert!(!PREVIOUS_NAMES.contains(&NAME));
    }
}
