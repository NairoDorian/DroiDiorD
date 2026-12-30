//! Trust checks for a downloaded release: size, SHA-256, and a minisign
//! Ed25519 signature whose trusted comment names exactly this build.

use crate::{Asset, Error, Manifest, Result};
use sha2::{Digest, Sha256};

/// The release public keys compiled into this build (see `release-keys.pub`).
const RELEASE_KEYS: &str = include_str!("../release-keys.pub");

/// Compiled public keys, base64, comments and blank lines skipped.
pub fn public_keys() -> Vec<&'static str> {
    RELEASE_KEYS.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).collect()
}

/// Unsigned installs are allowed only when this is set to `1` (local tests).
pub fn unsigned_allowed() -> bool {
    std::env::var(brand::env("ALLOW_UNSIGNED")).is_ok_and(|v| v == "1")
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// The trusted comment a release signature carries.
pub fn trusted_comment(file: &str, lane: &str, commit: &str, time: i64) -> String {
    format!("file:{file} lane:{lane} commit:{commit} time:{time}")
}

/// What a valid signature vouches for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedFacts {
    pub file: String,
    pub lane: String,
    pub commit: String,
    pub time: i64,
}

impl SignedFacts {
    pub fn parse(comment: &str) -> Result<Self> {
        let field = |name: &str| {
            comment
                .split_whitespace()
                .find_map(|part| part.strip_prefix(name).and_then(|rest| rest.strip_prefix(':')))
                .map(str::to_string)
                .ok_or_else(|| Error::Untrusted(format!("the signature does not name its {name}")))
        };
        Ok(Self {
            file: field("file")?,
            lane: field("lane")?,
            commit: field("commit")?,
            time: field("time")?.parse().map_err(|_| Error::Untrusted("the signed time is not a number".into()))?,
        })
    }
}

/// Verify `signature` (the text of a `.minisig` file) over `bytes` with any of
/// `keys`, and return the facts its trusted comment states.
pub fn verify_signature(bytes: &[u8], signature: &str, keys: &[&str]) -> Result<SignedFacts> {
    if keys.is_empty() {
        return Err(Error::Untrusted("this build has no release key to check signatures with".into()));
    }
    let signature = minisign_verify::Signature::decode(signature.trim())
        .map_err(|e| Error::Untrusted(format!("unreadable signature: {e}")))?;
    let mut last_error = None;
    for key in keys {
        let key = match minisign_verify::PublicKey::from_base64(key) {
            Ok(key) => key,
            Err(e) => {
                last_error = Some(e.to_string());
                continue;
            }
        };
        match key.verify(bytes, &signature, false) {
            Ok(()) => return SignedFacts::parse(signature.trusted_comment()),
            Err(e) => last_error = Some(e.to_string()),
        }
    }
    Err(Error::Untrusted(format!(
        "no release key accepts the signature ({})",
        last_error.unwrap_or_else(|| "no usable key".into())
    )))
}

/// Every check a download must pass before it is unpacked.
pub fn check_download(
    bytes: &[u8],
    signature: Option<&str>,
    asset: &Asset,
    manifest: &Manifest,
    expected_lane: &str,
    keys: &[&str],
) -> Result<()> {
    if manifest.lane != expected_lane {
        return Err(Error::Untrusted(format!("the manifest is for the {} lane, not {expected_lane}", manifest.lane)));
    }
    if bytes.len() as u64 != asset.size {
        return Err(Error::Untrusted(format!("expected {} bytes, got {}", asset.size, bytes.len())));
    }
    let actual = sha256_hex(bytes);
    if !actual.eq_ignore_ascii_case(&asset.sha256) {
        return Err(Error::Untrusted(format!("SHA-256 mismatch (expected {}, got {actual})", asset.sha256)));
    }
    if keys.is_empty() && unsigned_allowed() {
        tracing::warn!("installing an unsigned update because {}=1", brand::env("ALLOW_UNSIGNED"));
        return Ok(());
    }
    let signature = signature.ok_or_else(|| Error::Untrusted("the release has no signature".into()))?;
    let facts = verify_signature(bytes, signature, keys)?;
    if facts.file != asset.file {
        return Err(Error::Untrusted(format!("the signature is for {}, not {}", facts.file, asset.file)));
    }
    if facts.lane != expected_lane {
        return Err(Error::Untrusted(format!("the signature is for the {} lane, not {expected_lane}", facts.lane)));
    }
    if !facts.commit.eq_ignore_ascii_case(&manifest.commit) || facts.time != manifest.time {
        return Err(Error::Untrusted("the signature is for another build".into()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signed(bytes: &[u8], comment: &str) -> (String, String) {
        let keys = minisign::KeyPair::generate_unencrypted_keypair(minisign::KeyAlgorithm::Ed25519).unwrap();
        let signature =
            minisign::sign(Some(&keys.pk), &keys.sk, std::io::Cursor::new(bytes), Some(comment), None).unwrap();
        (keys.pk.to_base64(), signature.to_string())
    }

    fn manifest_for(bytes: &[u8]) -> (Manifest, Asset) {
        let asset = Asset {
            target: "x86_64-pc-windows-msvc".into(),
            file: "droidiord.zip".into(),
            size: bytes.len() as u64,
            sha256: sha256_hex(bytes),
            signature: "droidiord.zip.minisig".into(),
        };
        let manifest = Manifest {
            lane: "dev".into(),
            version: "0.1.0".into(),
            commit: "abcdef1".into(),
            time: 42,
            notes: String::new(),
            assets: vec![asset.clone()],
        };
        (manifest, asset)
    }

    #[test]
    fn a_signed_download_for_this_build_passes() {
        let bytes = b"release archive bytes";
        let (manifest, asset) = manifest_for(bytes);
        let (key, signature) = signed(bytes, &trusted_comment("droidiord.zip", "dev", "abcdef1", 42));
        check_download(bytes, Some(&signature), &asset, &manifest, "dev", &[&key]).unwrap();
    }

    #[test]
    fn a_signature_or_manifest_for_another_lane_is_refused() {
        let bytes = b"release archive bytes";
        let (manifest, asset) = manifest_for(bytes);
        let (key, signature) = signed(bytes, &trusted_comment("droidiord.zip", "stable", "abcdef1", 42));
        let err = check_download(bytes, Some(&signature), &asset, &manifest, "dev", &[&key]).unwrap_err();
        assert!(err.to_string().contains("stable lane"));
        let (key, dev_sig) = signed(bytes, &trusted_comment("droidiord.zip", "dev", "abcdef1", 42));
        let err = check_download(bytes, Some(&dev_sig), &asset, &manifest, "stable", &[&key]).unwrap_err();
        assert!(err.to_string().contains("not stable"));
    }

    #[test]
    fn tampered_bytes_fail_the_hash() {
        let bytes = b"release archive bytes";
        let (manifest, asset) = manifest_for(bytes);
        let (key, signature) = signed(bytes, &trusted_comment("droidiord.zip", "dev", "abcdef1", 42));
        let tampered = b"release archive bytez";
        assert!(check_download(tampered, Some(&signature), &asset, &manifest, "dev", &[&key]).is_err());
    }

    #[test]
    fn a_foreign_key_is_refused() {
        let bytes = b"release archive bytes";
        let (manifest, asset) = manifest_for(bytes);
        let (_, signature) = signed(bytes, &trusted_comment("droidiord.zip", "dev", "abcdef1", 42));
        let (other_key, _) = signed(bytes, "x");
        assert!(check_download(bytes, Some(&signature), &asset, &manifest, "dev", &[&other_key]).is_err());
    }

    #[test]
    fn no_keys_means_no_install() {
        let bytes = b"abc";
        let (manifest, asset) = manifest_for(bytes);
        if !unsigned_allowed() {
            assert!(check_download(bytes, None, &asset, &manifest, "dev", &[]).is_err());
        }
    }

    #[test]
    fn trusted_comments_parse() {
        let facts = SignedFacts::parse(&trusted_comment("a.zip", "weekly", "abc1234", 7)).unwrap();
        assert_eq!(
            facts,
            SignedFacts { file: "a.zip".into(), lane: "weekly".into(), commit: "abc1234".into(), time: 7 }
        );
        assert!(SignedFacts::parse("file:a.zip").is_err());
    }
}
