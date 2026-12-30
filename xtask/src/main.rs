//! `cargo xtask <command>`: the repository's tooling.
//!
//! ```text
//! cargo xtask setup                 auto-install: toolchain check, scrcpy + adb, git hook
//! cargo xtask gate [--hook]         rules, fmt --check, clippy -D warnings, tests
//! cargo xtask release --lane L      build, zip, SHA-256, sign (if a key is set), <lane>.json; version 0.0.N
//! cargo xtask release-keygen DIR    new Ed25519 release key (secret in DIR, public into the app)
//! cargo xtask release-sign FILE --lane L --commit C --time T
//! cargo xtask install-dev           release build installed for this user (local lane)
//! cargo xtask repos [--dry-run]     fetch + fast-forward ../repos (the reference projects)
//! cargo xtask deps [--strict]       maintainer check: pinned SAR & local scrcpy vs upstream
//! cargo xtask bump                  cargo update to the newest compatible versions
//! cargo xtask helper                rebuild the phone helper jar (needs a JDK and the Android SDK)
//! cargo xtask companion             rebuild the optional companion APK (same needs; JAVA_HOME for keytool)
//! ```

mod rules;

use anyhow::{Context as _, Result, anyhow, bail};
use droidiord_update::{Asset, Manifest, verify};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask lives in the workspace").to_path_buf()
}

/// Remove package-scoped CARGO_* variables injected by `cargo run` so nested cargo calls
/// keep global settings (`CARGO_HOME`, `CARGO_TARGET_DIR`, `CARGO_BUILD_JOBS`, etc.) intact.
fn clean_cargo_env(command: &mut Command) {
    for (key, _) in std::env::vars() {
        if key.starts_with("CARGO_PKG_")
            || key.starts_with("CARGO_MANIFEST_")
            || matches!(key.as_str(), "CARGO_CRATE_NAME" | "CARGO_BIN_NAME" | "CARGO_PRIMARY_PACKAGE")
        {
            command.env_remove(key);
        }
    }
}

/// Run a command from the workspace root; fail on a non-zero exit.
fn run(program: &str, args: &[&str], envs: &[(&str, &str)]) -> Result<()> {
    println!("$ {program} {}", args.join(" "));
    let mut command = Command::new(program);
    command.args(args).current_dir(root());
    clean_cargo_env(&mut command);
    command.envs(envs.iter().copied());
    let status = command.status().with_context(|| format!("could not start {program}"))?;
    if !status.success() {
        bail!("{program} {} failed ({status})", args.join(" "));
    }
    Ok(())
}

fn output(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).current_dir(root()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rest = args.get(1..).unwrap_or_default();
    match args.first().map(String::as_str) {
        Some("setup") => setup(),
        Some("gate") => gate(rest.iter().any(|a| a == "--hook")),
        Some("release") => release(rest),
        Some("release-keygen") => release_keygen(rest),
        Some("release-sign") => release_sign(rest),
        Some("install-dev") => install_dev(),
        Some("repos") => repos(rest.iter().any(|a| a == "--dry-run")),
        Some("deps") => deps(rest.iter().any(|a| a == "--strict")),
        Some("bump") => bump(),
        Some("helper") => helper(),
        Some("companion") => companion(),
        Some("help" | "--help" | "-h") | None => {
            println!(
                "{}",
                include_str!("main.rs")
                    .lines()
                    .take_while(|l| l.starts_with("//!"))
                    .map(|l| l.trim_start_matches("//!").trim_start_matches(' '))
                    .collect::<Vec<_>>()
                    .join("\n")
            );
            Ok(())
        }
        Some(other) => bail!("unknown xtask command '{other}'; run `cargo xtask help` for available commands"),
    }
}

/// Extracts numeric version runs so `android-100` sorts after `android-37.0`.
fn version_key(path: &Path) -> Vec<u64> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    name.split(|c: char| !c.is_ascii_digit()).filter_map(|part| part.parse::<u64>().ok()).collect()
}

/// The newest entry of an SDK folder such as `platforms` or `build-tools`.
fn newest(dir: &Path) -> Result<PathBuf> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .with_context(|| format!("{} not found", dir.display()))?
        .flatten()
        .map(|e| e.path())
        .collect();
    entries.sort_by(|a, b| version_key(a).cmp(&version_key(b)).then_with(|| a.file_name().cmp(&b.file_name())));
    entries.pop().ok_or_else(|| anyhow!("{} is empty", dir.display()))
}

/// The Android SDK's newest `android.jar` and build-tools folder.
fn android_sdk() -> Result<(PathBuf, PathBuf)> {
    let sdk = ["ANDROID_HOME", "ANDROID_SDK_ROOT"]
        .iter()
        .find_map(|k| std::env::var_os(k).map(PathBuf::from))
        .or_else(|| std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Android").join("Sdk")))
        .ok_or_else(|| anyhow!("set ANDROID_HOME to the Android SDK"))?;
    Ok((newest(&sdk.join("platforms"))?.join("android.jar"), newest(&sdk.join("build-tools"))?))
}

/// A build-tools program (`.bat` wrappers on Windows for the Java ones).
fn sdk_tool(tools: &Path, name: &str, java: bool) -> String {
    let file = match (cfg!(windows), java) {
        (true, true) => format!("{name}.bat"),
        (true, false) => format!("{name}.exe"),
        _ => name.to_string(),
    };
    tools.join(file).display().to_string()
}

fn files_under(dir: PathBuf, ext: &str) -> Vec<String> {
    let (mut files, mut dirs) = (Vec::new(), vec![dir]);
    while let Some(dir) = dirs.pop() {
        for path in std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()) {
            if path.is_dir() {
                dirs.push(path)
            } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext)) {
                files.push(path.display().to_string())
            }
        }
    }
    files.sort();
    files
}

/// javac + d8: the Java sources under `android/<name>/src` to dex in `output` (a `.jar`, or a folder that
/// gets `classes.dex`).
fn dex(name: &str, min_api: &str, output: &Path) -> Result<()> {
    let (android_jar, tools) = android_sdk()?;
    let classes = root().join("target").join(format!("{name}-classes"));
    let _ = std::fs::remove_dir_all(&classes);
    std::fs::create_dir_all(&classes)?;
    let sources = files_under(root().join("android").join(name).join("src"), "java");
    let (lib, out) = (android_jar.display().to_string(), classes.display().to_string());
    let mut javac = vec!["--release", "11", "-cp", &lib, "-d", &out];
    javac.extend(sources.iter().map(String::as_str));
    run("javac", &javac, &[])?;

    let class_files = files_under(classes.clone(), "class");
    let output = output.display().to_string();
    let mut d8_args = vec!["--release", "--min-api", min_api, "--lib", &lib, "--output", &output];
    d8_args.extend(class_files.iter().map(String::as_str));
    run(&sdk_tool(&tools, "d8", true), &d8_args, &[])
}

fn assets_dir() -> PathBuf {
    root().join("crates").join("droidiord-core").join("assets")
}

/// Builds `android/helper` into `crates/droidiord-core/assets/helper.jar` (a dex jar run with `app_process`).
/// The jar is committed, so building the app needs no Android SDK.
fn helper() -> Result<()> {
    let jar = assets_dir().join("helper.jar");
    std::fs::create_dir_all(assets_dir())?;
    dex("helper", "21", &jar)?;
    println!("wrote {} ({} bytes)", jar.display(), std::fs::metadata(&jar)?.len());
    Ok(())
}

/// Builds `android/companion` into `crates/droidiord-core/assets/companion.apk` without Gradle: aapt2 for the
/// manifest, javac + d8 for the code, zipalign, apksigner. Committed like the helper jar.
fn companion() -> Result<()> {
    let (android_jar, tools) = android_sdk()?;
    let work = root().join("target").join("companion");
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(work.join("dex"))?;
    let path = |p: &Path| p.display().to_string();

    let manifest = work.join("AndroidManifest.xml");
    let template = std::fs::read_to_string(root().join("android").join("companion").join("AndroidManifest.xml"))?;
    std::fs::write(&manifest, template.replace("@LABEL@", &format!("{} companion", brand::NAME)))?;
    let unsigned = work.join("unsigned.apk");
    let version = droidiord_core::companion::VERSION.to_string();
    run(
        &sdk_tool(&tools, "aapt2", false),
        &[
            "link",
            "--manifest",
            &path(&manifest),
            "-I",
            &path(&android_jar),
            "--min-sdk-version",
            "24",
            "--target-sdk-version",
            "35",
            "--version-code",
            &version,
            "--version-name",
            &version,
            "-o",
            &path(&unsigned),
        ],
        &[],
    )?;

    dex("companion", "24", &work.join("dex"))?;
    let file = std::fs::OpenOptions::new().read(true).write(true).open(&unsigned)?;
    let mut zip = zip::ZipWriter::new_append(file)?;
    zip.start_file("classes.dex", zip::write::SimpleFileOptions::default())?;
    zip.write_all(&std::fs::read(work.join("dex").join("classes.dex"))?)?;
    zip.finish()?;

    let aligned = work.join("aligned.apk");
    run(&sdk_tool(&tools, "zipalign", false), &["-f", "-p", "4", &path(&unsigned), &path(&aligned)], &[])?;
    let keystore = companion_keystore()?;
    let apk = assets_dir().join("companion.apk");
    run(
        &sdk_tool(&tools, "apksigner", true),
        &["sign", "--ks", &path(&keystore), "--ks-pass", "pass:android", "--out", &path(&apk), &path(&aligned)],
        &[],
    )?;
    let _ = std::fs::remove_file(apk.with_extension("apk.idsig"));
    println!("wrote {} ({} bytes)", apk.display(), std::fs::metadata(&apk)?.len());
    Ok(())
}

/// The key the companion APK is signed with, made on first use outside the repository.
// shortcut: a per-machine dev key, so a build from another machine cannot update an installed companion
// (the app reinstalls it then); sign with a shared release key once releases ship the companion.
fn companion_keystore() -> Result<PathBuf> {
    let keystore = droidiord_core::paths::data_dir().join("companion-dev.jks");
    if keystore.exists() {
        return Ok(keystore);
    }
    let keytool = std::env::var_os("JAVA_HOME")
        .map(|home| PathBuf::from(home).join("bin").join("keytool").display().to_string())
        .unwrap_or_else(|| "keytool".into());
    let path = keystore.display().to_string();
    run(
        &keytool,
        &[
            "-genkeypair",
            "-keystore",
            &path,
            "-storepass",
            "android",
            "-keypass",
            "android",
            "-alias",
            "companion",
            "-keyalg",
            "RSA",
            "-keysize",
            "3072",
            "-validity",
            "10000",
            "-dname",
            "CN=companion",
        ],
        &[],
    )?;
    Ok(keystore)
}

/// Everything a fresh clone needs, installed or checked.
fn setup() -> Result<()> {
    println!("1/3 Rust toolchain (rust-toolchain.toml installs itself on the first cargo call)");
    match output("rustup", &["show", "active-toolchain"]) {
        Some(active) => println!("    active: {active}"),
        None => bail!("rustup is missing: install it from https://rustup.rs and run this again"),
    }

    println!("2/3 scrcpy + adb into the per-user data folder");
    let (core, _events) = droidiord_core::Core::new()?;
    let worker = core.clone();
    let handle = core.spawn(async move { droidiord_core::binaries::install_latest(&worker).await });
    let installed = block_on(handle)?.map_err(|e| anyhow!("{e}"))?;
    println!("    installed in {}", installed.display());

    println!("3/3 git pre-commit hook");
    let repo_top =
        output("git", &["rev-parse", "--show-toplevel"]).ok_or_else(|| anyhow!("not inside a git repository"))?;
    let hooks = root().join(".githooks");
    let resolved_hooks = resolve_path(&hooks).unwrap_or_else(|_| hooks.clone());
    let resolved_top = resolve_path(Path::new(&repo_top)).unwrap_or_else(|_| PathBuf::from(&repo_top));
    let relative = if cfg!(windows) {
        let h_parts: Vec<String> =
            resolved_hooks.components().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).collect();
        let t_parts: Vec<String> =
            resolved_top.components().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).collect();
        if h_parts.starts_with(&t_parts) {
            resolved_hooks
                .components()
                .skip(t_parts.len())
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/")
        } else {
            hooks.display().to_string()
        }
    } else {
        resolved_hooks
            .strip_prefix(&resolved_top)
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|_| hooks.display().to_string())
    };
    match output("git", &["config", "core.hooksPath"]) {
        Some(existing) if !existing.is_empty() && existing != relative => {
            println!("    core.hooksPath is already {existing}; left unchanged (ours is {relative})");
        }
        _ => {
            run("git", &["config", "core.hooksPath", &relative], &[])?;
        }
    }
    println!("Done. Run the app with: cargo run");
    Ok(())
}

/// Wait for a backend task from this synchronous program.
fn block_on<T: Send + 'static>(handle: tokio::task::JoinHandle<T>) -> Result<T> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    Ok(runtime.block_on(handle)?)
}

fn run_async<F: std::future::Future>(fut: F) -> Result<F::Output> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    Ok(runtime.block_on(fut))
}

fn stage_pinned_sar_msi() -> Result<PathBuf> {
    let cache_dir = root().join("target").join("sar-cache");
    run_async(droidiord_core::mic::sar_installer::ensure_pinned_sar_msi(&cache_dir, |_, _| {}))?
        .map_err(|e| anyhow!("{e}"))
}

/// Fewer passing tests than this means tests were lost (filtered, cfg'd out,
/// a module unlinked). Raise it as tests are added; never lower it silently.
const MIN_TESTS: usize = 220;

/// The checks every change passes. `--hook` never fails the commit: it reports.
fn gate(hook: bool) -> Result<()> {
    let steps: [(&str, fn() -> Result<()>); 4] = [
        ("rules", gate_rules),
        ("format", || run("cargo", &["fmt", "--all", "--check"], &[])),
        ("clippy", || {
            run("cargo", &["clippy", "--workspace", "--all-targets", "--locked", "--", "-D", "warnings"], &[])
        }),
        ("tests", gate_tests),
    ];
    for (name, step) in steps {
        println!("== gate: {name}");
        if let Err(e) = step() {
            if hook {
                eprintln!("gate red at {name}: {e}. The commit goes ahead; fix it before release.");
                return Ok(());
            }
            return Err(e.context(format!("gate red at {name}")));
        }
    }
    println!("gate green");
    Ok(())
}

/// AGENTS.md rules 3 (layering) and 11 (no product-name literals).
fn gate_rules() -> Result<()> {
    let found: Vec<String> =
        rules::layering_violations(&root()).into_iter().chain(rules::name_literal_violations(&root())).collect();
    if found.is_empty() {
        return Ok(());
    }
    for line in &found {
        eprintln!("  {line}");
    }
    bail!(
        "{} rule violation(s): UI-free crates must not name GPUI; use brand::NAME / brand::env(..) instead of literals",
        found.len()
    )
}

/// All tests, without stopping at the first failing crate, plus the count floor.
fn gate_tests() -> Result<()> {
    let args = ["test", "--workspace", "--locked", "--no-fail-fast"];
    println!("$ cargo {}", args.join(" "));
    let mut command = Command::new("cargo");
    command.args(args).current_dir(root()).stderr(std::process::Stdio::inherit());
    clean_cargo_env(&mut command);
    let out = command.output().context("could not start cargo")?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    print!("{stdout}");
    if !out.status.success() {
        bail!("cargo test failed ({})", out.status);
    }
    let passed = rules::passed_tests(&stdout);
    if passed < MIN_TESTS {
        bail!("only {passed} tests passed; the floor is {MIN_TESTS} (tests went missing?)");
    }
    println!("{passed} tests passed (floor {MIN_TESTS})");
    Ok(())
}

fn target_triple() -> String {
    output("rustc", &["-vV"])
        .and_then(|v| v.lines().find_map(|l| l.strip_prefix("host: ").map(str::to_string)))
        .unwrap_or_else(|| "unknown".into())
}

/// Build a lane release into `target/release-out/<lane>/`.
fn release(args: &[String]) -> Result<()> {
    let lane = flag(args, "--lane").unwrap_or_else(|| "dev".into());
    if !droidiord_update::LANES.contains(&lane.as_str()) {
        bail!("unknown lane {lane}; one of {:?}", droidiord_update::LANES);
    }
    let commit = output("git", &["rev-parse", "HEAD"])
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("git rev-parse HEAD failed"))?;
    let time = output("git", &["show", "-s", "--format=%ct", "HEAD"])
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("git commit timestamp lookup failed"))?;
    // The version is 0.0.N, N the commit's number, as the app's build.rs counts it.
    let number = output("git", &["rev-list", "--count", "HEAD"])
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("git rev-list --count HEAD failed"))?;
    let target = target_triple();
    run(
        "cargo",
        &["build", "--release", "--locked", "-p", "droidiord"],
        &[
            (brand::env("LANE").as_str(), &lane),
            (brand::env("COMMIT").as_str(), &commit),
            (brand::env("COMMIT_TIME").as_str(), &time),
            (brand::env("COMMIT_NUMBER").as_str(), &number),
        ],
    )?;

    let out_dir = root().join("target").join("release-out").join(&lane);
    if out_dir.exists() {
        std::fs::remove_dir_all(&out_dir)?;
    }
    std::fs::create_dir_all(&out_dir)?;
    let exe_name = brand::exe_file();
    let exe = root().join("target").join("release").join(&exe_name);
    let zip_name = format!("{}-{target}.zip", brand::SLUG);
    let zip_path = out_dir.join(&zip_name);
    {
        let file = std::fs::File::create(&zip_path)?;
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        let exe_options = options.unix_permissions(0o755);
        zip.start_file(exe_name.as_str(), exe_options)?;
        zip.write_all(&std::fs::read(&exe)?)?;
        for extra in ["README.md", "LICENSE"] {
            let path = root().join(extra);
            if path.exists() {
                zip.start_file(extra, options)?;
                zip.write_all(&std::fs::read(path)?)?;
            }
        }
        if target.contains("x86_64") && target.contains("windows") {
            let msi = stage_pinned_sar_msi()?;
            let rel = droidiord_core::mic::sar_installer::BUNDLED_SAR_REL_PATH;
            zip.start_file(rel, options)?;
            zip.write_all(&std::fs::read(&msi)?)?;
            println!("packed {rel} (SHA-256 verified)");
        }
        zip.finish()?;
    }
    let bytes = std::fs::read(&zip_path)?;
    let time: i64 = time.parse().context("git commit timestamp is not an integer")?;
    let signature_name = format!("{zip_name}.minisig");
    // The release workflow builds without the key and signs in a step of its own (`release-sign`).
    match release_key()? {
        Some(key) => {
            let signature = sign_bytes(&bytes, &key, &verify::trusted_comment(&zip_name, &lane, &commit, time))?;
            std::fs::write(out_dir.join(&signature_name), signature)?;
        }
        None => {
            println!(
                "{} is not set: the release is unsigned until `cargo xtask release-sign` signs it.",
                brand::env("RELEASE_KEY")
            )
        }
    }
    let manifest = Manifest {
        lane: lane.clone(),
        version: format!("0.0.{number}"),
        commit,
        time,
        notes: String::new(),
        assets: vec![Asset {
            target,
            file: zip_name,
            size: bytes.len() as u64,
            sha256: verify::sha256_hex(&bytes),
            signature: signature_name,
        }],
    };
    let manifest_json = serde_json::to_string_pretty(&manifest)?;
    Manifest::parse(&manifest_json).context("generated manifest failed validation")?;
    std::fs::write(out_dir.join(format!("{lane}.json")), manifest_json)?;
    println!("release ready in {}", out_dir.display());
    Ok(())
}

/// The release key from `{ENV_PREFIX}_RELEASE_KEY`: the key itself (a CI secret, which then never
/// touches the disk) or the path of the file `release-keygen` wrote.
fn release_key() -> Result<Option<String>> {
    let Some(value) = brand::env_var("RELEASE_KEY") else { return Ok(None) };
    if value.trim_start().starts_with("untrusted comment:") {
        return Ok(Some(value));
    }
    let text = std::fs::read_to_string(&value)
        .with_context(|| format!("{} names no readable key file", brand::env("RELEASE_KEY")))?;
    Ok(Some(text))
}

fn sign_bytes(bytes: &[u8], key: &str, comment: &str) -> Result<String> {
    let secret = minisign::SecretKeyBox::from_string(key)?.into_unencrypted_secret_key()?;
    let signature = minisign::sign(
        None,
        &secret,
        std::io::Cursor::new(bytes),
        Some(comment),
        Some(&format!("{} release", brand::NAME)),
    )?;
    Ok(signature.to_string())
}

/// Resolve `path` (canonicalizing its deepest existing ancestor) for safe containment checks.
fn resolve_path(path: &Path) -> Result<PathBuf> {
    let abs = if path.is_absolute() { path.to_path_buf() } else { std::env::current_dir()?.join(path) };
    let mut existing = abs.as_path();
    let mut tail = Vec::new();
    while !existing.exists() {
        if let Some(name) = existing.file_name() {
            tail.push(name.to_os_string());
        }
        match existing.parent() {
            Some(parent) => existing = parent,
            None => break,
        }
    }
    let mut resolved = std::fs::canonicalize(existing).unwrap_or_else(|_| existing.to_path_buf());
    for part in tail.into_iter().rev() {
        resolved.push(part);
    }
    Ok(resolved)
}

fn is_inside_repo(dir: &Path) -> Result<bool> {
    let resolved_dir = resolve_path(dir)?;
    let resolved_root = resolve_path(&root())?;
    if cfg!(windows) {
        let d: Vec<String> =
            resolved_dir.components().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).collect();
        let r: Vec<String> =
            resolved_root.components().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).collect();
        Ok(d.starts_with(&r))
    } else {
        Ok(resolved_dir.starts_with(resolved_root))
    }
}

/// New release key: secret into DIR (never the repo), public key into the app.
fn release_keygen(args: &[String]) -> Result<()> {
    let dir = PathBuf::from(
        args.first().ok_or_else(|| anyhow!("usage: cargo xtask release-keygen <folder outside the repo>"))?,
    );
    if is_inside_repo(&dir)? {
        bail!("keep the secret key outside the repository");
    }
    let secret_path = dir.join(format!("{}-release.key", brand::SLUG));
    if secret_path.exists() {
        bail!("{} exists; refusing to overwrite a release key", secret_path.display());
    }
    std::fs::create_dir_all(&dir)?;
    let pair = minisign::KeyPair::generate_unencrypted_keypair(minisign::KeyAlgorithm::Ed25519)?;
    std::fs::write(&secret_path, pair.sk.to_box(Some(&format!("{} release key", brand::NAME)))?.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&secret_path, std::fs::Permissions::from_mode(0o600))?;
    }
    let public = pair.pk.to_base64();
    let keys_file = root().join("crates").join("droidiord-update").join("release-keys.pub");
    let mut keys = std::fs::read_to_string(&keys_file)?;
    if !keys.ends_with('\n') {
        keys.push('\n');
    }
    keys.push_str(&public);
    keys.push('\n');
    std::fs::write(&keys_file, keys)?;
    println!(
        "secret key: {} (store it as the {} secret; never commit it)",
        secret_path.display(),
        brand::env("RELEASE_KEY")
    );
    println!("public key added to {}: {public}", keys_file.display());
    Ok(())
}

fn release_sign(args: &[String]) -> Result<()> {
    let file = PathBuf::from(
        args.first().ok_or_else(|| anyhow!("usage: cargo xtask release-sign FILE --lane L --commit C --time T"))?,
    );
    let lane = flag(args, "--lane").ok_or_else(|| anyhow!("--lane is required"))?.trim().to_string();
    if !droidiord_update::LANES.contains(&lane.as_str()) {
        bail!("unknown lane {lane}; one of {:?}", droidiord_update::LANES);
    }
    let commit = flag(args, "--commit").ok_or_else(|| anyhow!("--commit is required"))?.trim().to_string();
    if commit.is_empty() {
        bail!("--commit must not be empty");
    }
    let time: i64 = flag(args, "--time").ok_or_else(|| anyhow!("--time is required"))?.trim().parse()?;
    let key =
        release_key()?.ok_or_else(|| anyhow!("set {} to the secret key or its file", brand::env("RELEASE_KEY")))?;
    let name = file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let signature = sign_bytes(&std::fs::read(&file)?, &key, &verify::trusted_comment(&name, &lane, &commit, time))?;
    let out = PathBuf::from(format!("{}.minisig", file.display()));
    std::fs::write(&out, signature)?;
    println!("wrote {}", out.display());
    Ok(())
}

/// Release build, installed for this user through the app's own installer.
fn install_dev() -> Result<()> {
    run("cargo", &["build", "--release", "-p", "droidiord"], &[])?;
    let release_dir = root().join("target").join("release");
    if cfg!(all(windows, target_arch = "x86_64")) {
        let msi = stage_pinned_sar_msi()?;
        let dst = release_dir.join(droidiord_core::mic::sar_installer::BUNDLED_SAR_REL_PATH);
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(&msi, &dst)?;
        println!("staged {}", droidiord_core::mic::sar_installer::BUNDLED_SAR_REL_PATH);
    }
    let exe = release_dir.join(brand::exe_file());
    let status = Command::new(&exe).arg("--install").status()?;
    if !status.success() {
        bail!("the installer failed ({status})");
    }
    println!("installed into {}", droidiord_update::install::default_install_dir().display());
    Ok(())
}

/// Fetch and fast-forward every reference clone in `../repos`.
fn repos(dry_run: bool) -> Result<()> {
    let dir = root().parent().map(|p| p.join("repos")).ok_or_else(|| anyhow!("no parent folder"))?;
    let mut names: Vec<_> = std::fs::read_dir(&dir)?
        .flatten()
        .filter(|e| e.path().join(".git").exists())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    println!("| Repository | Result |\n|---|---|");
    for name in names {
        let path = dir.join(&name);
        let git = |args: &[&str]| Command::new("git").arg("-C").arg(&path).args(args).output();
        let before = git(&["rev-parse", "--short", "HEAD"])
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default();
        let fetched = git(&["fetch", "--prune", "--quiet"]).is_ok_and(|o| o.status.success());
        if !fetched {
            println!("| {name} | fetch failed |");
            continue;
        }
        let behind = git(&["rev-list", "--count", "HEAD..@{u}"])
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default();
        if behind == "0" || behind.is_empty() {
            println!("| {name} | up to date ({before}) |");
            continue;
        }
        if !dry_run {
            let _ = git(&["merge", "--ff-only", "--quiet", "@{u}"]);
        }
        let after = git(&["rev-parse", "--short", "HEAD"])
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default();
        println!("| {name} | **{behind} new** ({before} → {after}) |");
    }
    Ok(())
}

/// Maintainer check for pinned SAR driver & local scrcpy against upstream releases.
fn deps(strict: bool) -> Result<()> {
    let mut sar_outdated = false;
    match run_async(droidiord_core::mic::sar_installer::check_upstream_sar_release())? {
        Ok(sar) => {
            if sar.update_available {
                sar_outdated = true;
                println!("[!!] SAR pinned v{} -> upstream {} ({})", sar.pinned_version, sar.tag_name, sar.release_url);
                if let Some(name) = &sar.asset_name {
                    println!("     asset: {name}");
                }
                if let Some(url) = &sar.download_url {
                    println!("     url:   {url}");
                }
                if let Some(sha) = &sar.sha256 {
                    println!("     sha256:{sha}");
                }
                println!("     update PINNED_SAR_* in crates/droidiord-core/src/mic/sar_installer.rs");
            } else {
                println!("[ok] SAR pinned v{} is current (upstream {})", sar.pinned_version, sar.tag_name);
            }
        }
        Err(e) => {
            eprintln!("[!!] SAR upstream check failed: {e}");
            if strict {
                bail!("SAR upstream check failed: {e}");
            }
        }
    }

    match run_async(droidiord_core::binaries::check_update())? {
        Ok(scrcpy) => {
            let cur = scrcpy.current.as_deref().unwrap_or("not installed");
            if scrcpy.update_available {
                println!("[!!] scrcpy local {cur} -> upstream v{} ({})", scrcpy.latest, scrcpy.release_url);
            } else {
                println!("[ok] scrcpy local {cur} is current (upstream v{})", scrcpy.latest);
            }
        }
        Err(e) => eprintln!("[!!] scrcpy upstream check failed: {e}"),
    }

    if strict && sar_outdated {
        bail!("pinned SAR version is behind upstream; bump PINNED_SAR_* and test the driver bundle");
    }
    Ok(())
}

/// Newest compatible versions of every dependency (project policy: always latest).
fn bump() -> Result<()> {
    run("cargo", &["update", "--verbose"], &[])?;
    if let Err(e) = deps(false) {
        eprintln!("note: upstream tool check skipped: {e}");
    }
    println!("Now run `cargo xtask gate`; raise major versions in Cargo.toml by hand when the gate is green.");
    Ok(())
}
