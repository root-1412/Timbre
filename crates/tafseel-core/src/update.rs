//! Signed update manifests and artifact verification.
//!
//! The app reads a static `latest.json` from GitHub Releases (not the API, to
//! avoid rate limits), compares versions, downloads the matching platform
//! artifact and verifies its SHA-256 before installing it.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::modelstore::ModelStore;

#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error("update manifest is invalid: {0}")]
    Json(#[from] serde_json::Error),
    #[error("could not download the update manifest: {0}")]
    Http(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid version `{0}`")]
    InvalidVersion(String),
    #[error("no update artifact for platform `{0}`")]
    NoAsset(String),
    #[error("artifact hash mismatch: expected {expected}, got {actual}")]
    HashMismatch { expected: String, actual: String },
    #[error("artifact size mismatch: expected {expected} bytes, got {actual}")]
    SizeMismatch { expected: u64, actual: u64 },
    #[error("model store error: {0}")]
    ModelStore(#[from] crate::modelstore::ModelStoreError),
}

/// One downloadable artifact in an update manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateAsset {
    pub url: String,
    pub sha256: String,
    #[serde(default)]
    pub size_bytes: Option<u64>,
    /// Ed25519/minisign signature over the artifact or manifest. Optional for
    /// now; SHA-256 is always required.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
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
    pub platforms: BTreeMap<String, UpdateAsset>,
    /// 0-100. The updater may use this for a staged rollout.
    #[serde(default = "default_rollout")]
    pub rollout: u8,
}

fn default_schema_version() -> u32 {
    1
}

fn default_rollout() -> u8 {
    100
}

impl UpdateManifest {
    pub fn parse(json: &str) -> Result<Self, UpdateError> {
        Ok(serde_json::from_str(json)?)
    }

    /// Download and parse `latest.json`.
    pub fn fetch(url: &str) -> Result<Self, UpdateError> {
        let response = ureq::get(url)
            .timeout(std::time::Duration::from_secs(20))
            .call()
            .map_err(|error| UpdateError::Http(error.to_string()))?;
        let body = response
            .into_string()
            .map_err(|error| UpdateError::Http(error.to_string()))?;
        Self::parse(&body)
    }

    pub fn asset_for(&self, platform_key: &str) -> Option<&UpdateAsset> {
        self.platforms.get(platform_key)
    }

    /// Is `self.version` newer than `current`?
    pub fn is_newer_than(&self, current: &str) -> Result<bool, UpdateError> {
        let latest = parse_version(&self.version)?;
        let current = parse_version(current)?;
        Ok(latest > current)
    }
}

/// Verify a downloaded artifact against its manifest entry.
pub fn verify_asset(path: &Path, asset: &UpdateAsset) -> Result<(), UpdateError> {
    let actual = ModelStore::sha256_file(path)?;
    if actual.eq_ignore_ascii_case(&asset.sha256) {
        Ok(())
    } else {
        Err(UpdateError::HashMismatch {
            expected: asset.sha256.clone(),
            actual,
        })
    }
}

/// Download an update artifact to `destination` and verify it before exposing
/// the file at its final path.
///
/// The response is streamed to a sibling `.part` file so a failed or tampered
/// download never replaces an existing artifact. A `size_bytes` value of `0`
/// or `None` means the manifest did not declare a size.
pub fn download_asset(asset: &UpdateAsset, destination: &Path) -> Result<(), UpdateError> {
    let response = ureq::get(&asset.url)
        .timeout(std::time::Duration::from_secs(300))
        .call()
        .map_err(|error| UpdateError::Http(error.to_string()))?;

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
        let written = std::io::copy(&mut response.into_reader(), &mut file)?;
        file.sync_all()?;
        drop(file);

        if let Some(expected) = asset.size_bytes.filter(|size| *size > 0)
            && expected != written
        {
            return Err(UpdateError::SizeMismatch {
                expected,
                actual: written,
            });
        }

        verify_asset(&temp, asset)?;

        if std::fs::rename(&temp, destination).is_err() {
            let _ = std::fs::remove_file(destination);
            std::fs::rename(&temp, destination)?;
        }
        Ok(())
    })();

    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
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
          "url": "https://example.test/Tafseel-linux.tar.gz",
          "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
          "size_bytes": 123
        },
        "android-arm64": {
          "url": "https://example.test/Tafseel.apk",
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
        assert!(manifest.asset_for("linux-x86_64").is_some());
        assert!(manifest.asset_for("windows-x86_64").is_none());
    }

    #[test]
    fn compares_versions() {
        let manifest = UpdateManifest::parse(SAMPLE).unwrap();
        assert!(manifest.is_newer_than("1.1.9").unwrap());
        assert!(!manifest.is_newer_than("1.2.0").unwrap());
        assert!(!manifest.is_newer_than("v1.3.0").unwrap());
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
        verify_asset(&path, &asset).unwrap();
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
    fn downloads_and_verifies_an_asset() {
        let body = b"update payload";
        let asset = asset_for(serve_once("200 OK", body), body);
        let directory = tempfile::tempdir().unwrap();
        let destination = directory.path().join("nested").join("Tafseel.AppImage");

        download_asset(&asset, &destination).unwrap();

        assert_eq!(std::fs::read(&destination).unwrap(), body);
    }

    #[test]
    fn download_rejects_a_hash_mismatch_and_cleans_up() {
        let body = b"tampered";
        let mut asset = asset_for(serve_once("200 OK", body), body);
        asset.sha256 = "0".repeat(64);
        let directory = tempfile::tempdir().unwrap();
        let destination = directory.path().join("Tafseel.AppImage");

        let error = download_asset(&asset, &destination).unwrap_err();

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
        let destination = directory.path().join("Tafseel.AppImage");

        let error = download_asset(&asset, &destination).unwrap_err();

        assert!(matches!(error, UpdateError::SizeMismatch { .. }));
        assert!(!destination.exists());
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 0);
    }

    #[test]
    fn download_reports_http_errors_and_leaves_no_file() {
        let asset = asset_for(serve_once("404 Not Found", b"missing"), b"missing");
        let directory = tempfile::tempdir().unwrap();
        let destination = directory.path().join("Tafseel.AppImage");

        let error = download_asset(&asset, &destination).unwrap_err();

        assert!(matches!(error, UpdateError::Http(_)));
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 0);
    }
}
