//! DroiDiorD self-update and install. No UI code lives here.
//!
//! Design taken from the cousin project NodeVibeCode (its decisions D-78 and
//! D-82), scaled to this app:
//!
//! * **Lanes** are release channels: `dev` (every green commit), `nightly`,
//!   `weekly`, `stable`. A build is stamped with its lane at compile time
//!   (`DROIDIORD_LANE`); a `cargo build` without it is `local-build`, which
//!   reports what is newest but never updates itself.
//! * Each lane publishes one JSON [`Manifest`] on GitHub Releases. The app
//!   compares **commits and build times**, not version numbers, so a lane can
//!   ship several builds of one version.
//! * A download must match the manifest's SHA-256 **and** carry a minisign
//!   Ed25519 signature from a key compiled into the app. The signature's
//!   trusted comment names the file, lane, commit and time, so a valid
//!   signature for another lane or an older build is refused.
//! * The new build is unpacked into a staging folder while the app keeps
//!   running. "Restart to update" starts a helper copy of the app, which waits
//!   for the app to exit, moves the installed files aside (`.previous`),
//!   copies the new ones in, starts the new app and watches it for
//!   [`apply::START_WATCH`]. If it fails to start, the old files come back.
//!   The outcome is written for the next start to report.

pub mod apply;
pub mod install;
pub mod platform;
pub mod stage;
pub mod verify;

use serde::{Deserialize, Serialize};

/// Release lanes, fastest first.
pub const LANES: [&str; 4] = ["dev", "nightly", "weekly", "stable"];
/// The order offered to people: safest first.
pub const LANES_FOR_PEOPLE: [&str; 4] = ["stable", "weekly", "nightly", "dev"];
/// The lane of a build made without `DROIDIORD_LANE`.
pub const LOCAL_BUILD: &str = "local-build";
/// The repository whose GitHub Releases carry the lanes.
pub const DEFAULT_REPO: &str = brand::REPO;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("network: {0}")]
    Http(String),
    #[error("the update manifest is invalid: {0}")]
    Manifest(String),
    #[error("the download is not trusted: {0}")]
    Untrusted(String),
    #[error("the update archive is invalid: {0}")]
    Archive(String),
    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// People's name for a lane.
pub fn lane_name(lane: &str) -> &'static str {
    match lane {
        "dev" => "Dev",
        "nightly" => "Nightly",
        "weekly" => "Weekly",
        "stable" => "Stable",
        _ => "Local build",
    }
}

/// One sentence on what a lane is.
pub fn lane_label(lane: &str) -> &'static str {
    match lane {
        "dev" => "Every commit that passed every gate. Newest, least soaked.",
        "nightly" => "The newest Dev build, once a day.",
        "weekly" => "The newest Dev build, once a week.",
        "stable" => "Releases cut by hand. Recommended.",
        _ => "Built on this computer; never updates itself.",
    }
}

/// The lane to follow: the user's choice if valid, else the build's own lane,
/// else Stable.
pub fn effective_lane(chosen: Option<&str>, build_lane: &str) -> &'static str {
    let known = |lane: &str| LANES.iter().copied().find(|l| *l == lane);
    chosen.and_then(known).or_else(|| known(build_lane)).unwrap_or("stable")
}

/// Facts stamped into a build at compile time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildFacts {
    pub version: String,
    pub lane: String,
    /// Full commit hash, or `unknown`.
    pub commit: String,
    /// Commit time, Unix seconds (0 when unknown).
    pub time: i64,
    /// Rust target triple, e.g. `x86_64-pc-windows-msvc`.
    pub target: String,
}

impl BuildFacts {
    pub fn is_local_build(&self) -> bool {
        self.lane == LOCAL_BUILD || !LANES.contains(&self.lane.as_str())
    }

    pub fn short_commit(&self) -> &str {
        &self.commit[..self.commit.len().min(9)]
    }
}

/// One downloadable build of a lane manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asset {
    pub target: String,
    /// File name next to the manifest (no folders).
    pub file: String,
    pub size: u64,
    pub sha256: String,
    /// File name of the minisign signature (usually `<file>.minisig`).
    pub signature: String,
}

/// `<lane>.json`: what a lane offers now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub lane: String,
    pub version: String,
    pub commit: String,
    /// Commit time, Unix seconds.
    pub time: i64,
    #[serde(default)]
    pub notes: String,
    pub assets: Vec<Asset>,
}

/// Upper bound for a manifest download.
pub const MAX_MANIFEST_BYTES: usize = 1024 * 1024;
/// Upper bound for a release archive.
pub const MAX_ASSET_BYTES: u64 = 512 * 1024 * 1024;

fn is_safe_file_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && !name.contains(['/', '\\', ':'])
        && name != "."
        && name != ".."
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'))
}

impl Manifest {
    /// Parse and check a manifest: known lane, hex commit, safe file names.
    pub fn parse(json: &str) -> Result<Self> {
        if json.len() > MAX_MANIFEST_BYTES {
            return Err(Error::Manifest("larger than 1 MiB".into()));
        }
        let manifest: Manifest = serde_json::from_str(json).map_err(|e| Error::Manifest(e.to_string()))?;
        if !LANES.contains(&manifest.lane.as_str()) {
            return Err(Error::Manifest(format!("unknown lane `{}`", manifest.lane)));
        }
        if manifest.commit.len() < 7 || !manifest.commit.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(Error::Manifest(format!("`{}` is not a commit hash", manifest.commit)));
        }
        for asset in &manifest.assets {
            if !is_safe_file_name(&asset.file) || !is_safe_file_name(&asset.signature) {
                return Err(Error::Manifest(format!("unsafe file name `{}`", asset.file)));
            }
            if asset.sha256.len() != 64 || !asset.sha256.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err(Error::Manifest(format!("`{}` has no valid SHA-256", asset.file)));
            }
            if asset.size > MAX_ASSET_BYTES {
                return Err(Error::Manifest(format!("`{}` is larger than the limit", asset.file)));
            }
        }
        Ok(manifest)
    }

    pub fn asset_for(&self, target: &str) -> Option<&Asset> {
        self.assets.iter().find(|a| a.target == target)
    }

    pub fn short_commit(&self) -> &str {
        &self.commit[..self.commit.len().min(9)]
    }
}

/// How the running build relates to a lane's newest build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateCheck {
    UpToDate,
    /// The lane has a newer build for this target.
    Newer,
    /// The lane's build is older than this one (for example after switching
    /// from Dev to Stable). Offered as a switch, never automatically.
    Older,
    /// This is a local build: it reports, but does not update.
    LocalBuild,
    /// The lane has no build for this computer's target.
    NoAssetForTarget,
}

/// Compare the running build with `manifest`.
pub fn compare(local: &BuildFacts, manifest: &Manifest) -> UpdateCheck {
    if local.is_local_build() {
        return UpdateCheck::LocalBuild;
    }
    if manifest.asset_for(&local.target).is_none() {
        return UpdateCheck::NoAssetForTarget;
    }
    if manifest.commit.eq_ignore_ascii_case(&local.commit) {
        return UpdateCheck::UpToDate;
    }
    if manifest.time < local.time { UpdateCheck::Older } else { UpdateCheck::Newer }
}

/// Where lane files live. `DROIDIORD_UPDATE_URL` (a folder URL holding
/// `<lane>.json` and the assets) overrides GitHub, for a local test server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub base: Option<String>,
    pub repo: String,
}

fn is_loopback_http(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("http://127.0.0.1") else { return false };
    matches!(rest.as_bytes().first(), None | Some(b':' | b'/'))
}

impl Source {
    pub fn from_env(repo: &str) -> Self {
        Self { base: brand::env_var("UPDATE_URL"), repo: repo.to_string() }
    }

    /// The release tag a rolling lane publishes under.
    pub fn lane_tag(lane: &str) -> String {
        format!("lane-{lane}")
    }

    /// URL of a file of `lane` (the manifest or an asset).
    pub fn url(&self, lane: &str, file: &str) -> String {
        if let Some(base) = &self.base {
            return format!("{}/{file}", base.trim_end_matches('/'));
        }
        if lane == "stable" {
            format!("https://github.com/{}/releases/latest/download/{file}", self.repo)
        } else {
            format!("https://github.com/{}/releases/download/{}/{file}", self.repo, Self::lane_tag(lane))
        }
    }

    pub fn manifest_url(&self, lane: &str) -> String {
        self.url(lane, &format!("{lane}.json"))
    }

    /// HTTPS only, unless a local test server was configured.
    pub fn allows(&self, url: &str) -> bool {
        url.starts_with("https://") || (self.base.is_some() && is_loopback_http(url))
    }
}

pub(crate) fn http_for(source: &Source) -> Result<reqwest::Client> {
    let allow_loopback = source.base.is_some();
    let policy = reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= 10 {
            return attempt.error("too many redirects");
        }
        let url = attempt.url();
        let ok = url.scheme() == "https"
            || (allow_loopback && url.scheme() == "http" && url.host_str() == Some("127.0.0.1"));
        if ok { attempt.follow() } else { attempt.error("refusing redirect to a non-HTTPS URL") }
    });
    reqwest::Client::builder()
        .user_agent(brand::user_agent())
        .connect_timeout(std::time::Duration::from_secs(15))
        .redirect(policy)
        .build()
        .map_err(|e| Error::Http(e.to_string()))
}

/// Read an HTTP response body up to `max_bytes`, failing closed if exceeded.
pub(crate) async fn read_body_capped(mut response: reqwest::Response, max_bytes: usize) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| Error::Http(e.to_string()))? {
        if out.len().saturating_add(chunk.len()) > max_bytes {
            return Err(Error::Manifest(format!("larger than {max_bytes} bytes")));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

/// Download and check `lane`'s manifest. A 404 is asked again after 2 s and
/// 4 s: publishing a rolling lane deletes and recreates its release, which
/// leaves the file missing for about a second. Runs on a tokio runtime.
pub async fn fetch_manifest(source: &Source, lane: &str) -> Result<Manifest> {
    let url = source.manifest_url(lane);
    if !source.allows(&url) {
        return Err(Error::Http(format!("refusing a non-HTTPS URL: {url}")));
    }
    let client = http_for(source)?;
    let mut delays = [2u64, 4].into_iter();
    loop {
        let fetched = tokio::time::timeout(std::time::Duration::from_secs(60), async {
            let response = client.get(&url).send().await.map_err(|e| Error::Http(e.to_string()))?;
            if response.status() == reqwest::StatusCode::NOT_FOUND {
                return Ok(None);
            }
            let response = response.error_for_status().map_err(|e| Error::Http(e.to_string()))?;
            let bytes = read_body_capped(response, MAX_MANIFEST_BYTES).await?;
            Ok::<_, Error>(Some(bytes))
        })
        .await
        .map_err(|_| Error::Http("timed out".into()))??;

        let Some(bytes) = fetched else {
            match delays.next() {
                Some(seconds) => {
                    tokio::time::sleep(std::time::Duration::from_secs(seconds)).await;
                    continue;
                }
                None => return Err(Error::Http(format!("the {} lane has no release yet", lane_name(lane)))),
            }
        };
        let text = String::from_utf8(bytes).map_err(|e| Error::Manifest(e.to_string()))?;
        let manifest = Manifest::parse(&text)?;
        if manifest.lane != lane {
            return Err(Error::Untrusted(format!("expected a manifest for the {lane} lane, got {}", manifest.lane)));
        }
        return Ok(manifest);
    }
}

/// What the user chose under Settings › Updates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateSettings {
    pub lane: Option<String>,
    pub check_on_start: bool,
    pub download_in_background: bool,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self { lane: None, check_on_start: true, download_in_background: true }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(lane: &str, commit: &str, time: i64) -> BuildFacts {
        BuildFacts {
            version: "0.1.0".into(),
            lane: lane.into(),
            commit: commit.into(),
            time,
            target: "x86_64-pc-windows-msvc".into(),
        }
    }

    fn manifest(commit: &str, time: i64) -> Manifest {
        Manifest {
            lane: "nightly".into(),
            version: "0.1.0".into(),
            commit: commit.into(),
            time,
            notes: String::new(),
            assets: vec![Asset {
                target: "x86_64-pc-windows-msvc".into(),
                file: "droidiord-x86_64-pc-windows-msvc.zip".into(),
                size: 10,
                sha256: "a".repeat(64),
                signature: "droidiord-x86_64-pc-windows-msvc.zip.minisig".into(),
            }],
        }
    }

    #[test]
    fn the_chosen_lane_wins_then_the_build_lane_then_stable() {
        assert_eq!(effective_lane(Some("weekly"), "dev"), "weekly");
        assert_eq!(effective_lane(Some("bogus"), "dev"), "dev");
        assert_eq!(effective_lane(None, LOCAL_BUILD), "stable");
    }

    #[test]
    fn builds_are_compared_by_commit_then_time() {
        let local = facts("nightly", "abcdef1234", 100);
        assert_eq!(compare(&local, &manifest("abcdef1234", 100)), UpdateCheck::UpToDate);
        assert_eq!(compare(&local, &manifest("1111111111", 200)), UpdateCheck::Newer);
        assert_eq!(compare(&local, &manifest("1111111111", 50)), UpdateCheck::Older);
        assert_eq!(compare(&facts(LOCAL_BUILD, "x", 0), &manifest("1111111111", 200)), UpdateCheck::LocalBuild);
        let mut other = local.clone();
        other.target = "aarch64-apple-darwin".into();
        assert_eq!(compare(&other, &manifest("1111111111", 200)), UpdateCheck::NoAssetForTarget);
    }

    #[test]
    fn manifests_with_traversal_or_bad_hashes_are_refused() {
        let good = serde_json::to_string(&manifest("abcdef1234", 1)).unwrap();
        assert!(Manifest::parse(&good).is_ok());
        let bad_name = good.replace("droidiord-x86_64-pc-windows-msvc.zip\"", "..\\\\evil.zip\"");
        assert!(Manifest::parse(&bad_name).is_err());
        let bad_lane = good.replace("\"nightly\"", "\"canary\"");
        assert!(Manifest::parse(&bad_lane).is_err());
        let bad_commit = good.replace("abcdef1234", "not-a-hash");
        assert!(Manifest::parse(&bad_commit).is_err());
    }

    #[test]
    fn urls_follow_the_lane() {
        let source = Source { base: None, repo: "me/app".into() };
        assert_eq!(source.manifest_url("stable"), "https://github.com/me/app/releases/latest/download/stable.json");
        assert_eq!(source.manifest_url("dev"), "https://github.com/me/app/releases/download/lane-dev/dev.json");
        let local = Source { base: Some("http://127.0.0.1:8765/".into()), repo: "me/app".into() };
        assert_eq!(local.manifest_url("dev"), "http://127.0.0.1:8765/dev.json");
        assert!(local.allows("http://127.0.0.1:8765/dev.json"));
        assert!(local.allows("http://127.0.0.1/dev.json"));
        assert!(!local.allows("http://127.0.0.1.attacker.com/dev.json"));
        assert!(!local.allows("http://127.0.0.1@attacker.com/dev.json"));
        assert!(!source.allows("http://example.com/dev.json"));
    }
}
