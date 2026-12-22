//! Stamp the build facts the updater compares: lane, commit, commit time, target.
//!
//! `{ENV_PREFIX}_LANE` (see the `brand` crate) is set by the release workflows; a plain `cargo build`
//! is a `local-build`, which never updates itself.

use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|s| !s.is_empty())
}

fn main() {
    let lane = std::env::var(brand::env("LANE")).unwrap_or_else(|_| "local-build".into());
    let commit = std::env::var(brand::env("COMMIT"))
        .ok()
        .or_else(|| git(&["rev-parse", "HEAD"]))
        .unwrap_or_else(|| "unknown".into());
    let time = std::env::var(brand::env("COMMIT_TIME"))
        .ok()
        .or_else(|| git(&["show", "-s", "--format=%ct", "HEAD"]))
        .unwrap_or_else(|| "0".into());
    let target = std::env::var("TARGET").unwrap_or_default();

    println!("cargo:rustc-env=BUILD_LANE={lane}");
    println!("cargo:rustc-env=BUILD_COMMIT={commit}");
    println!("cargo:rustc-env=BUILD_COMMIT_TIME={time}");
    println!("cargo:rustc-env=BUILD_TARGET={target}");
    for var in ["LANE", "COMMIT", "COMMIT_TIME"].map(brand::env) {
        println!("cargo:rerun-if-env-changed={var}");
    }
    // GPUI lays out and paints recursively on the main thread; unoptimized
    // builds use large frames, and the default 1 MiB Windows main stack
    // overflowed on the first full render. 16 MiB, like a Linux main thread
    // can grow to.
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "windows" && target_env == "msvc" {
        println!("cargo:rustc-link-arg-bins=/STACK:16777216");
    }

    // Re-stamp when HEAD moves.
    if let Some(git_dir) = git(&["rev-parse", "--absolute-git-dir"]) {
        println!("cargo:rerun-if-changed={git_dir}/HEAD");
        println!("cargo:rerun-if-changed={git_dir}/logs/HEAD");
    }
}
