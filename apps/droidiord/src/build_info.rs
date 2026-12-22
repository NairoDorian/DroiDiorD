//! This build's facts, stamped by `build.rs`.

use droidiord_update::BuildFacts;

pub fn facts() -> BuildFacts {
    BuildFacts {
        version: env!("CARGO_PKG_VERSION").to_string(),
        lane: env!("BUILD_LANE").to_string(),
        commit: env!("BUILD_COMMIT").to_string(),
        time: env!("BUILD_COMMIT_TIME").parse().unwrap_or(0),
        target: env!("BUILD_TARGET").to_string(),
    }
}

/// `0.1.0 · Nightly · 1a2b3c4d5`
pub fn describe(facts: &BuildFacts) -> String {
    format!("{} · {} · {}", facts.version, droidiord_update::lane_name(&facts.lane), facts.short_commit())
}

#[cfg(test)]
mod tests {
    /// The executable must carry the product slug: install, update and the
    /// uninstaller look for `brand::exe_file()`.
    #[test]
    fn binary_is_named_after_slug() {
        assert_eq!(env!("CARGO_BIN_NAME"), brand::SLUG);
    }
}
