//! Signed update manifests and artifact verification.
//!
//! The app reads a static `latest.json` from GitHub Releases (not the API, to
//! avoid rate limits), compares versions, downloads the matching platform
//! artifact and verifies its SHA-256 before installing it.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use ed25519_dalek::{Signature, VerifyingKey};

use crate::hardware::PlatformKey;
use serde::{Deserialize, Serialize};

/// Domain-separation prefix for update artifact signatures.
pub const UPDATE_SIGNATURE_CONTEXT: &[u8] = b"timbre-update-v1\n";

/// Maximum size of an update artifact that may be downloaded.
pub const MAX_UPDATE_DOWNLOAD_BYTES: u64 = 512 * 1024 * 1024;

const UPDATE_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error("update manifest is invalid: {0}")]
    Json(#[from] serde_json::Error),
    #[error("update request failed: {0}")]
    Http(#[from] ureq::Error),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid version `{0}`")]
    InvalidVersion(String),
    #[error("artifact hash mismatch: expected {expected}, got {actual}")]
    HashMismatch { expected: String, actual: String },
    #[error("artifact size mismatch: expected {expected} bytes, got {actual}")]
    SizeMismatch { expected: u64, actual: u64 },
    #[error("artifact signature is invalid: {0}")]
    InvalidSignature(String),
    #[error("unsupported update manifest schema version {0}")]
    UnsupportedSchema(u32),
    #[error("update artifact exceeds the {limit} byte download limit")]
    TooLarge { limit: u64 },
}

/// One downloadable artifact in an update manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateAsset {
    pub url: String,
    pub sha256: String,
    /// Declared artifact size in bytes; absent means undeclared, zero is rejected.
    #[serde(
        default,
        deserialize_with = "deserialize_size_bytes",
        skip_serializing_if = "Option::is_none"
    )]
    pub size_bytes: Option<u64>,
    /// Hex-encoded 64-byte Ed25519 signature over the UTF-8 bytes
    /// `timbre-update-v1\n<lowercase sha256 hex>`, where the hash is the
    /// SHA-256 of the artifact. Absent or invalid signatures are rejected
    /// during verification.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
}

fn deserialize_size_bytes<'de, D>(deserializer: D) -> Result<Option<u64>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<u64>::deserialize(deserializer)?;
    if value == Some(0) {
        return Err(serde::de::Error::custom(
            "update asset size_bytes must be greater than zero",
        ));
    }
    Ok(value)
}

/// The `latest.json` document published with each release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateManifest {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    pub version: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub published_at: String,
    /// Platform key (`windows-x86_64`, `linux-x86_64`, `android-arm64`, ...).
    pub platforms: BTreeMap<PlatformKey, UpdateAsset>,
    /// 0-100. The updater may use this for a staged rollout.
    #[serde(default = "default_rollout")]
    pub rollout: u8,
}

fn default_schema_version() -> u32 {
    UPDATE_SCHEMA_VERSION
}

fn default_rollout() -> u8 {
    100
}

impl UpdateManifest {
    /// Parse and validate a `latest.json` document.
    ///
    /// # Errors
    /// Returns [`UpdateError::Json`] when the manifest is invalid or declares a
    /// zero `size_bytes`, and [`UpdateError::UnsupportedSchema`] when
    /// `schema_version` is not the supported version.
    pub fn parse(json: &str) -> Result<Self, UpdateError> {
        let manifest: Self = serde_json::from_str(json)?;
        if manifest.schema_version != UPDATE_SCHEMA_VERSION {
            return Err(UpdateError::UnsupportedSchema(manifest.schema_version));
        }
        Ok(manifest)
    }

    /// Download and parse `latest.json`.
    ///
    /// # Errors
    /// Returns [`UpdateError::Http`] for request failures,
    /// [`UpdateError::Io`] when the response body cannot be read, and any error
    /// from [`UpdateManifest::parse`] when the body is not a valid manifest.
    pub fn fetch(url: &str) -> Result<Self, UpdateError> {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(std::time::Duration::from_secs(20)))
            .build();
        let mut response = ureq::Agent::new_with_config(agent).get(url).call()?;
        let body = response.body_mut().read_to_string()?;
        Self::parse(&body)
    }

    pub fn asset_for(&self, platform_key: &PlatformKey) -> Option<&UpdateAsset> {
        self.platforms.get(platform_key)
    }

    /// Is `self.version` newer than `current`?
    ///
    /// # Errors
    /// Returns [`UpdateError::InvalidVersion`] when either version is not valid
    /// semver.
    pub fn is_newer_than(&self, current: &str) -> Result<bool, UpdateError> {
        let latest = parse_version(&self.version)?;
        let current = parse_version(current)?;
        Ok(latest > current)
    }
}

/// Build the exact byte payload covered by an update artifact signature.
pub fn update_signing_payload(sha256_hex: &str) -> Vec<u8> {
    let sha = sha256_hex.to_ascii_lowercase();
    let mut payload = Vec::with_capacity(UPDATE_SIGNATURE_CONTEXT.len() + sha.len());
    payload.extend_from_slice(UPDATE_SIGNATURE_CONTEXT);
    payload.extend_from_slice(sha.as_bytes());
    payload
}

/// Verify an artifact's Ed25519 signature over its declared SHA-256.
///
/// # Errors
/// Returns [`UpdateError::InvalidSignature`] when the signature is missing or
/// malformed, the public key is invalid, or Ed25519 verification fails.
pub fn verify_asset_signature(
    asset: &UpdateAsset,
    public_key_hex: &str,
) -> Result<(), UpdateError> {
    let signature_hex = asset
        .signature
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| UpdateError::InvalidSignature("missing signature".to_string()))?;

    let public_key_bytes = hex::decode(public_key_hex.trim())
        .map_err(|error| UpdateError::InvalidSignature(format!("invalid public key: {error}")))?;
    let public_key: [u8; 32] = public_key_bytes
        .try_into()
        .map_err(|_| UpdateError::InvalidSignature("public key must be 32 bytes".to_string()))?;
    let verifying_key = VerifyingKey::from_bytes(&public_key)
        .map_err(|error| UpdateError::InvalidSignature(format!("invalid public key: {error}")))?;

    let signature_bytes = hex::decode(signature_hex)
        .map_err(|error| UpdateError::InvalidSignature(format!("invalid signature: {error}")))?;
    let signature = Signature::from_slice(&signature_bytes)
        .map_err(|error| UpdateError::InvalidSignature(format!("invalid signature: {error}")))?;

    let payload = update_signing_payload(&asset.sha256);
    verifying_key
        .verify_strict(&payload, &signature)
        .map_err(|error| UpdateError::InvalidSignature(error.to_string()))
}

/// Return the platform's update asset after verifying its manifest signature.
///
/// Returns `Ok(None)` when the manifest publishes no artifact for `platform_key`.
/// Callers must treat an absent signature as invalid through this helper.
///
/// # Errors
/// Returns [`UpdateError::InvalidSignature`] when the key, signature, or
/// declared SHA-256 payload fails Ed25519 verification.
pub fn verified_update_asset<'a>(
    manifest: &'a UpdateManifest,
    platform_key: &PlatformKey,
    public_key_hex: &str,
) -> Result<Option<&'a UpdateAsset>, UpdateError> {
    let Some(asset) = manifest.asset_for(platform_key) else {
        return Ok(None);
    };
    verify_asset_signature(asset, public_key_hex)?;
    Ok(Some(asset))
}

/// Verify a downloaded artifact's size and SHA-256 against its manifest entry.
///
/// # Errors
/// Returns [`UpdateError::Io`] when the artifact cannot be hashed,
/// [`UpdateError::SizeMismatch`] when a declared `size_bytes` differs from the
/// file length, and [`UpdateError::HashMismatch`] when the SHA-256 differs.
pub fn verify_asset_hash(path: &Path, asset: &UpdateAsset) -> Result<(), UpdateError> {
    if let Some(expected) = asset.size_bytes {
        let actual = path.metadata()?.len();
        if actual != expected {
            return Err(UpdateError::SizeMismatch { expected, actual });
        }
    }

    let actual = crate::store::hash::sha256_file(path)?;
    if actual.eq_ignore_ascii_case(&asset.sha256) {
        Ok(())
    } else {
        Err(UpdateError::HashMismatch {
            expected: asset.sha256.clone(),
            actual,
        })
    }
}

/// Verify both the hash/size and the signature of a downloaded artifact.
///
/// # Errors
/// Returns any error from [`verify_asset_hash`] or
/// [`verify_asset_signature`].
pub fn verify_signed_asset(
    path: &Path,
    asset: &UpdateAsset,
    public_key_hex: &str,
) -> Result<(), UpdateError> {
    verify_asset_hash(path, asset)?;
    verify_asset_signature(asset, public_key_hex)
}

/// Download `asset` to `destination`, refusing responses larger
/// than `max_bytes`, and verify it before exposing the file at its final path.
///
/// The response is streamed to a sibling `.part` file so a failed or tampered
/// download never replaces an existing artifact. An absent `size_bytes` means
/// the manifest did not declare a size; a declared zero is rejected on load.
///
/// # Errors
/// Returns [`UpdateError::TooLarge`] when the declared or streamed size exceeds
/// `max_bytes`, [`UpdateError::Http`] for request failures,
/// [`UpdateError::Io`] when the temporary file cannot be written,
/// [`UpdateError::SizeMismatch`] or [`UpdateError::HashMismatch`] when the
/// downloaded bytes fail verification, or any error from [`verify_asset_hash`].
pub fn download_asset_with_limit(
    destination: &Path,
    asset: &UpdateAsset,
    max_bytes: u64,
) -> Result<(), UpdateError> {
    if let Some(declared) = asset.size_bytes {
        if declared > max_bytes {
            return Err(UpdateError::TooLarge { limit: max_bytes });
        }
    }

    let config = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(300)))
        .build();
    let response = ureq::Agent::new_with_config(config)
        .get(&asset.url)
        .call()?;

    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let temp = destination.with_file_name(format!(
        "{}.part",
        destination
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("update")
    ));

    let result = (|| -> Result<(), UpdateError> {
        let mut file = std::fs::File::create(&temp)?;
        let mut reader = response
            .into_body()
            .into_reader()
            .take(max_bytes.saturating_add(1));
        let written = std::io::copy(&mut reader, &mut file)?;
        file.sync_all()?;
        drop(file);

        if written > max_bytes {
            return Err(UpdateError::TooLarge { limit: max_bytes });
        }

        if let Some(expected) = asset.size_bytes {
            if expected != written {
                return Err(UpdateError::SizeMismatch {
                    expected,
                    actual: written,
                });
            }
        }

        verify_asset_hash(&temp, asset)?;

        crate::store::atomic::replace_file(&temp, destination)?;
        Ok(())
    })();

    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

/// Download `asset` to `destination` using the default 512 MB limit.
///
/// # Errors
/// Returns any error from [`download_asset_with_limit`].
pub fn download_asset(destination: &Path, asset: &UpdateAsset) -> Result<(), UpdateError> {
    download_asset_with_limit(destination, asset, MAX_UPDATE_DOWNLOAD_BYTES)
}

/// Derive a safe local file name from an update artifact URL.
///
/// Falls back to `Timbre-update` when the URL has no usable file name.
pub fn update_file_name(url: &str) -> String {
    let trimmed = url.split(['?', '#']).next().unwrap_or(url);
    let last = trimmed.rsplit('/').next().unwrap_or("");
    let cleaned: String = last
        .chars()
        .filter(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_')
        })
        .collect();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        "Timbre-update".to_string()
    } else {
        cleaned
    }
}

/// Whether `version` is safe to use as a single path segment.
pub fn is_safe_version_segment(version: &str) -> bool {
    !version.is_empty()
        && version != "."
        && version != ".."
        && version.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_')
        })
}

/// Choose the local download path for an update artifact.
///
/// `root` overrides the platform data directory (defaults to
/// `<data_dir>/Timbre`) and exists mainly for tests.
///
/// # Errors
/// Returns [`UpdateError::InvalidVersion`] when `version` is not a safe path
/// segment.
pub fn update_download_path(
    version: &str,
    url: &str,
    root: Option<PathBuf>,
) -> Result<PathBuf, UpdateError> {
    if !is_safe_version_segment(version) {
        return Err(UpdateError::InvalidVersion(version.to_string()));
    }
    let base = root.unwrap_or_else(crate::store::paths::app_data_root_or_temp);
    Ok(base
        .join("updates")
        .join(version)
        .join(update_file_name(url)))
}

fn parse_version(value: &str) -> Result<semver::Version, UpdateError> {
    let trimmed = value.trim().trim_start_matches('v');
    semver::Version::parse(trimmed).map_err(|_| UpdateError::InvalidVersion(value.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
    {
      "schema_version": 1,
      "version": "1.2.0",
      "notes": "New model picker",
      "published_at": "2026-12-09T00:00:00Z",
      "platforms": {
        "linux-x86_64": {
          "url": "https://example.test/Timbre-linux.tar.gz",
          "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
          "size_bytes": 123
        },
        "android-arm64": {
          "url": "https://example.test/Timbre.apk",
          "sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
        }
      }
    }
    "#;

    #[test]
    fn parses_manifest_and_selects_asset() {
        let manifest = UpdateManifest::parse(SAMPLE).unwrap();
        assert_eq!(manifest.version, "1.2.0");
        assert_eq!(manifest.rollout, 100);
        assert!(
            manifest
                .asset_for(&"linux-x86_64".parse().unwrap())
                .is_some()
        );
        assert!(
            manifest
                .asset_for(&"windows-x86_64".parse().unwrap())
                .is_none()
        );
    }

    #[test]
    fn manifest_rejects_declared_zero_size() {
        let json = SAMPLE.replace("\"size_bytes\": 123", "\"size_bytes\": 0");
        let error = UpdateManifest::parse(&json).unwrap_err();
        assert!(matches!(error, UpdateError::Json(_)), "{error}");
        assert!(error.to_string().contains("greater than zero"), "{error}");
    }

    #[test]
    fn compares_versions() {
        let manifest = UpdateManifest::parse(SAMPLE).unwrap();
        assert!(manifest.is_newer_than("1.1.9").unwrap());
        assert!(!manifest.is_newer_than("1.2.0").unwrap());
        assert!(!manifest.is_newer_than("v1.3.0").unwrap());
    }

    #[test]
    fn parse_rejects_unknown_schema_version() {
        let json = SAMPLE.replace("\"schema_version\": 1", "\"schema_version\": 2");
        let error = UpdateManifest::parse(&json).unwrap_err();
        assert!(
            matches!(error, UpdateError::UnsupportedSchema(2)),
            "{error}"
        );
    }

    #[test]
    fn signature_verification_accepts_signed_payload_and_rejects_tampering() {
        use ed25519_dalek::{Signer, SigningKey};

        let signing_key = SigningKey::from_bytes(&[7u8; 32]);
        let public_key_hex = hex::encode(signing_key.verifying_key().to_bytes());
        let sha = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let signature = signing_key.sign(&update_signing_payload(sha));
        let asset = UpdateAsset {
            url: String::new(),
            sha256: sha.into(),
            size_bytes: Some(3),
            signature: Some(hex::encode(signature.to_bytes())),
        };

        verify_asset_signature(&asset, &public_key_hex).unwrap();

        let manifest = UpdateManifest {
            schema_version: UPDATE_SCHEMA_VERSION,
            version: "1.0.0".into(),
            notes: String::new(),
            published_at: String::new(),
            platforms: BTreeMap::from([("linux-x86_64".parse().unwrap(), asset.clone())]),
            rollout: 100,
        };
        assert_eq!(
            verified_update_asset(&manifest, &"linux-x86_64".parse().unwrap(), &public_key_hex)
                .unwrap(),
            Some(&asset)
        );
        assert!(
            verified_update_asset(
                &manifest,
                &"windows-x86_64".parse().unwrap(),
                &public_key_hex
            )
            .unwrap()
            .is_none()
        );

        let mut tampered = asset.clone();
        tampered.sha256 = tampered.sha256.replacen('b', "c", 1);
        let error = verify_asset_signature(&tampered, &public_key_hex).unwrap_err();
        assert!(matches!(error, UpdateError::InvalidSignature(_)), "{error}");

        let mut missing = asset.clone();
        missing.signature = None;
        let error = verify_asset_signature(&missing, &public_key_hex).unwrap_err();
        assert!(matches!(error, UpdateError::InvalidSignature(_)), "{error}");
    }

    #[test]
    fn verify_asset_rejects_size_mismatch() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("asset.bin");
        std::fs::write(&path, b"abc").unwrap();
        let asset = UpdateAsset {
            url: String::new(),
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into(),
            size_bytes: Some(100),
            signature: None,
        };

        let error = verify_asset_hash(&path, &asset).unwrap_err();

        assert!(matches!(
            error,
            UpdateError::SizeMismatch {
                expected: 100,
                actual: 3
            }
        ));
    }

    #[test]
    fn verifies_artifact_hash() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("asset.bin");
        std::fs::write(&path, b"abc").unwrap();
        let asset = UpdateAsset {
            url: String::new(),
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into(),
            size_bytes: Some(3),
            signature: None,
        };
        verify_asset_hash(&path, &asset).unwrap();
    }

    /// Serve one HTTP response from a local socket and return its URL.
    fn serve_once(status: &str, body: &'static [u8]) -> String {
        use std::io::{Read, Write};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let status = status.to_string();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 1024];
            let _ = stream.read(&mut request);
            let header = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(body);
        });
        format!("http://{address}/asset.bin")
    }

    fn asset_for(url: String, body: &[u8]) -> UpdateAsset {
        use sha2::{Digest, Sha256};
        let digest = Sha256::digest(body);
        UpdateAsset {
            url,
            sha256: hex::encode(digest),
            size_bytes: Some(body.len() as u64),
            signature: None,
        }
    }

    #[test]
    fn download_limit_rejects_oversized_response_without_leaving_files() {
        let body = b"data";
        let mut asset = asset_for(serve_once("200 OK", body), body);
        // Keep the declared size within the limit so the request is actually
        // made and the streaming bound (not the pre-flight check) rejects it.
        asset.size_bytes = Some(3);
        let directory = tempfile::tempdir().unwrap();
        let destination = directory.path().join("Timbre.AppImage");
        let part = destination.with_file_name("Timbre.AppImage.part");

        let error = download_asset_with_limit(&destination, &asset, 3).unwrap_err();

        assert!(
            matches!(error, UpdateError::TooLarge { limit: 3 }),
            "{error}"
        );
        assert!(!destination.exists());
        assert!(!part.exists());
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 0);
    }

    #[test]
    fn download_limit_rejects_declared_oversized_asset_before_request() {
        let asset = UpdateAsset {
            url: "http://127.0.0.1:1/unreachable".into(),
            sha256: "a".repeat(64),
            size_bytes: Some(100),
            signature: None,
        };
        let directory = tempfile::tempdir().unwrap();
        let destination = directory.path().join("Timbre.AppImage");
        let part = destination.with_file_name("Timbre.AppImage.part");

        let error = download_asset_with_limit(&destination, &asset, 3).unwrap_err();

        assert!(
            matches!(error, UpdateError::TooLarge { limit: 3 }),
            "{error}"
        );
        assert!(!destination.exists());
        assert!(!part.exists());
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 0);
    }

    #[test]
    fn downloads_and_verifies_an_asset() {
        let body = b"update payload";
        let asset = asset_for(serve_once("200 OK", body), body);
        let directory = tempfile::tempdir().unwrap();
        let destination = directory.path().join("nested").join("Timbre.AppImage");

        download_asset(&destination, &asset).unwrap();

        assert_eq!(std::fs::read(&destination).unwrap(), body);
    }

    #[test]
    fn download_rejects_a_hash_mismatch_and_cleans_up() {
        let body = b"tampered";
        let mut asset = asset_for(serve_once("200 OK", body), body);
        asset.sha256 = "0".repeat(64);
        let directory = tempfile::tempdir().unwrap();
        let destination = directory.path().join("Timbre.AppImage");

        let error = download_asset(&destination, &asset).unwrap_err();

        assert!(matches!(error, UpdateError::HashMismatch { .. }));
        assert!(!destination.exists());
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 0);
    }

    #[test]
    fn download_rejects_a_size_mismatch_and_cleans_up() {
        let body = b"short";
        let mut asset = asset_for(serve_once("200 OK", body), body);
        asset.size_bytes = Some(100);
        let directory = tempfile::tempdir().unwrap();
        let destination = directory.path().join("Timbre.AppImage");

        let error = download_asset(&destination, &asset).unwrap_err();

        assert!(matches!(error, UpdateError::SizeMismatch { .. }));
        assert!(!destination.exists());
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 0);
    }

    #[test]
    fn download_reports_http_errors_and_leaves_no_file() {
        let asset = asset_for(serve_once("404 Not Found", b"missing"), b"missing");
        let directory = tempfile::tempdir().unwrap();
        let destination = directory.path().join("Timbre.AppImage");

        let error = download_asset(&destination, &asset).unwrap_err();

        assert!(matches!(&error, UpdateError::Http(_)), "{error}");
        assert!(std::error::Error::source(&error).is_some());
        assert!(!error.to_string().contains("manifest"), "{error}");
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 0);
    }

    #[test]
    fn update_download_path_uses_a_safe_version_and_file_name() {
        let root = tempfile::tempdir().unwrap();
        let path = update_download_path(
            "0.2.0",
            "https://example.test/releases/download/v0.2.0/Timbre-0.2.0.AppImage?token=abc",
            Some(root.path().to_path_buf()),
        )
        .expect("the path should be accepted");

        assert_eq!(
            path,
            root.path()
                .join("updates")
                .join("0.2.0")
                .join("Timbre-0.2.0.AppImage")
        );
    }

    #[test]
    fn update_download_path_rejects_traversal_versions() {
        let root = tempfile::tempdir().unwrap();
        for version in ["../etc", "0.2/0", "", ".."] {
            let error = update_download_path(
                version,
                "https://example.test/update.bin",
                Some(root.path().to_path_buf()),
            )
            .unwrap_err();
            assert!(
                matches!(error, UpdateError::InvalidVersion(_)),
                "version `{version}` should be rejected"
            );
        }
    }

    #[test]
    fn update_file_name_falls_back_when_the_url_has_no_usable_name() {
        assert_eq!(update_file_name("https://example.test/"), "Timbre-update");
        assert_eq!(
            update_file_name("https://example.test/assets/Timbre.deb"),
            "Timbre.deb"
        );
    }
}
