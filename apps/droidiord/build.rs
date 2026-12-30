//! Stamp the build facts the updater compares: lane, commit, commit time, target, and the version.
//!
//! `{ENV_PREFIX}_LANE` (see the `brand` crate) is set by the release workflows; a plain `cargo build`
//! is a `local-build`, which never updates itself.
//!
//! The version is `0.0.N`, N the number of the commit built (git's count up to HEAD), as
//! NodeVibeCode's Noodle numbers its builds; `{ENV_PREFIX}_COMMIT_NUMBER` names N where the clone
//! has no full history. On Windows the executable also gets its icon and version resource.

use std::path::PathBuf;
use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|s| !s.is_empty())
}

fn main() {
    let lane = brand::env_var("LANE").unwrap_or_else(|| "local-build".into());
    let commit = brand::env_var("COMMIT").or_else(|| git(&["rev-parse", "HEAD"])).unwrap_or_else(|| "unknown".into());
    let time = brand::env_var("COMMIT_TIME")
        .or_else(|| git(&["show", "-s", "--format=%ct", "HEAD"]))
        .unwrap_or_else(|| "0".into());
    let number: u64 = brand::env_var("COMMIT_NUMBER")
        .and_then(|n| n.trim().parse().ok())
        .or_else(|| git(&["rev-list", "--count", "HEAD"]).and_then(|n| n.parse().ok()))
        .unwrap_or(0);
    let target = std::env::var("TARGET").unwrap_or_default();

    println!("cargo:rustc-env=BUILD_LANE={lane}");
    println!("cargo:rustc-env=BUILD_COMMIT={commit}");
    println!("cargo:rustc-env=BUILD_COMMIT_TIME={time}");
    println!("cargo:rustc-env=BUILD_TARGET={target}");
    println!("cargo:rustc-env=BUILD_VERSION=0.0.{number}");
    for var in ["LANE", "COMMIT", "COMMIT_TIME", "COMMIT_NUMBER"].map(brand::env) {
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
    } else if target_os == "windows" && target_env == "gnu" {
        println!("cargo:rustc-link-arg-bins=-Wl,--stack,16777216");
    }
    if target_os == "windows" {
        embed_windows_resources(number);
    }

    // Re-stamp when HEAD moves.
    if let Some(git_dir) = git(&["rev-parse", "--absolute-git-dir"]) {
        let dir = PathBuf::from(&git_dir);
        let head = dir.join("HEAD");
        if head.exists() {
            println!("cargo:rerun-if-changed={}", head.display());
            if let Ok(content) = std::fs::read_to_string(&head)
                && let Some(ref_path) = content.trim().strip_prefix("ref: ")
            {
                let target_ref = dir.join(ref_path.trim());
                if target_ref.exists() {
                    println!("cargo:rerun-if-changed={}", target_ref.display());
                }
            }
        }
        for name in ["packed-refs", "logs/HEAD"] {
            let path = dir.join(name);
            if path.exists() {
                println!("cargo:rerun-if-changed={}", path.display());
            }
        }
    }
}

/// The executable's icon, as resource 1 (Explorer and shortcuts show it, and GPUI loads it for
/// its windows and the taskbar), and its version resource (Properties, the Task Manager).
fn embed_windows_resources(number: u64) {
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("cargo sets OUT_DIR"));
    let icon = out.join("app.ico");
    std::fs::write(&icon, brand::icon_ico(&[16, 24, 32, 48, 64, 256])).expect("OUT_DIR is writable");
    // A version resource field holds 16 bits.
    let field = number.min(u64::from(u16::MAX));
    let version = format!("0.0.{number}");
    let (name, slug, publisher) = (brand::NAME, brand::SLUG, brand::PUBLISHER);
    let license = std::env::var("CARGO_PKG_LICENSE").unwrap_or_default();
    // A resource script takes forward slashes in a path, with no escaping.
    let icon = icon.display().to_string().replace('\\', "/");
    let script = format!(
        r#"#pragma code_page(65001)
1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION 0,0,{field},0
PRODUCTVERSION 0,0,{field},0
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "{publisher}"
      VALUE "ProductName", "{name}"
      VALUE "FileDescription", "{name}"
      VALUE "FileVersion", "{version}"
      VALUE "ProductVersion", "{version}"
      VALUE "InternalName", "{slug}"
      VALUE "OriginalFilename", "{slug}.exe"
      VALUE "LegalCopyright", "{license}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
    );
    let rc = out.join("app.rc");
    std::fs::write(&rc, script).expect("OUT_DIR is writable");
    // Without a resource compiler (no Windows SDK) the build goes on without the icon, and says so.
    if let Err(e) = embed_resource::compile(&rc, embed_resource::NONE).manifest_optional() {
        println!("cargo:warning=no icon or version resource: {e}");
    }
}
