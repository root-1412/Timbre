use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, ensure};
use ed25519_dalek::{Signer, SigningKey};
use timbre_core::hardware::PlatformKey;
use timbre_core::update::{UpdateAsset, UpdateManifest, update_signing_payload};

use crate::cli::ManifestArgs;
use crate::format::{format_rfc3339_utc, url_encode_file_name};
use crate::version::{normalize_version, validate_repository, validate_tag};

const UPDATE_SIGNING_KEY_ENV: &str = "TIMBRE_UPDATE_SIGNING_KEY";

pub(crate) fn run(args: ManifestArgs) -> Result<()> {
    let manifest = build_manifest(&args)?;
    write_manifest(&manifest, args.output.as_deref())?;
    if let Some(output) = args.output {
        println!("wrote {}", output.display());
    }
    Ok(())
}

pub(crate) fn public_key_command() -> Result<()> {
    let signing_key = signing_key_from_env()?;
    println!("{}", public_key_from_seed(&signing_key.to_bytes()));
    Ok(())
}

fn signing_key_from_env() -> Result<SigningKey> {
    let raw = std::env::var(UPDATE_SIGNING_KEY_ENV).ok();
    signing_key_from_seed(raw.as_deref())
}

fn signing_key_from_seed(seed_hex: Option<&str>) -> Result<SigningKey> {
    let seed_hex = seed_hex
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .with_context(|| format!("{UPDATE_SIGNING_KEY_ENV} is not set"))?;
    ensure!(
        seed_hex.len() == 64,
        "{UPDATE_SIGNING_KEY_ENV} must be exactly 64 hex characters"
    );
    let seed_bytes = hex::decode(seed_hex)
        .with_context(|| format!("{UPDATE_SIGNING_KEY_ENV} must be valid hex"))?;
    let seed: [u8; 32] = seed_bytes
        .try_into()
        .map_err(|_| anyhow::anyhow!("{UPDATE_SIGNING_KEY_ENV} must be 32 bytes"))?;
    Ok(SigningKey::from_bytes(&seed))
}

fn public_key_from_seed(seed: &[u8; 32]) -> String {
    hex::encode(SigningKey::from_bytes(seed).verifying_key().to_bytes())
}

fn parse_asset_spec(spec: &str) -> Result<(PlatformKey, PathBuf)> {
    let (platform, path) = spec
        .split_once('=')
        .with_context(|| format!("asset `{spec}` must be in PLATFORM=PATH form"))?;
    let platform: PlatformKey = platform
        .parse()
        .with_context(|| format!("invalid platform key `{}`", platform.trim()))?;
    ensure!(!path.is_empty(), "asset `{spec}` has an empty path");
    Ok((platform, PathBuf::from(path)))
}

fn build_manifest(args: &ManifestArgs) -> Result<UpdateManifest> {
    let signing_key = signing_key_from_env()?;
    build_manifest_with_signing_key(args, &signing_key)
}

fn build_manifest_with_signing_key(
    args: &ManifestArgs,
    signing_key: &SigningKey,
) -> Result<UpdateManifest> {
    let version = normalize_version(&args.version)?;
    let tag = args.tag.clone().unwrap_or_else(|| format!("v{version}"));
    validate_tag(&tag)?;
    validate_repository(&args.repository)?;
    ensure!(args.rollout <= 100, "rollout must be between 0 and 100");
    ensure!(!args.assets.is_empty(), "at least one --asset is required");

    let mut platforms = BTreeMap::new();
    for spec in &args.assets {
        let (platform, path) = parse_asset_spec(spec)?;
        ensure!(
            !platforms.contains_key(&platform),
            "duplicate asset for platform `{platform}`"
        );
        ensure!(
            path.is_file(),
            "release artifact does not exist: {}",
            path.display()
        );
        let file_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .with_context(|| format!("artifact has no UTF-8 file name: {}", path.display()))?;
        let sha256 = timbre_core::store::hash::sha256_file(&path)
            .with_context(|| format!("could not hash {}", path.display()))?;
        let size_bytes = fs::metadata(&path)
            .with_context(|| format!("could not stat {}", path.display()))?
            .len();
        let url = format!(
            "https://github.com/{}/releases/download/{}/{}",
            args.repository,
            url_encode_file_name(&tag),
            url_encode_file_name(file_name)
        );
        let signature = signing_key.sign(&update_signing_payload(&sha256));
        platforms.insert(
            platform,
            UpdateAsset {
                url,
                sha256,
                size_bytes: Some(size_bytes),
                signature: Some(hex::encode(signature.to_bytes())),
            },
        );
    }

    let published_at = args.published_at.clone().unwrap_or_else(|| {
        let seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0);
        format_rfc3339_utc(seconds)
    });

    Ok(UpdateManifest {
        schema_version: 1,
        version,
        notes: args.notes.clone(),
        published_at,
        platforms,
        rollout: args.rollout,
    })
}

fn write_manifest(manifest: &UpdateManifest, output: Option<&Path>) -> Result<()> {
    let json = format!("{}\n", serde_json::to_string_pretty(manifest)?);
    match output {
        Some(path) => {
            if let Some(parent) = path
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
            {
                fs::create_dir_all(parent)
                    .with_context(|| format!("could not create {}", parent.display()))?;
            }
            fs::write(path, json).with_context(|| format!("could not write {}", path.display()))?;
        }
        None => print!("{json}"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::SigningKey;
    use timbre_core::update::{update_signing_payload, verify_asset_signature};

    fn test_signing_key() -> SigningKey {
        SigningKey::from_bytes(&[7u8; 32])
    }

    fn manifest_args(asset: &std::path::Path) -> ManifestArgs {
        ManifestArgs {
            version: "v0.2.0".into(),
            tag: Some("v0.2.0".into()),
            repository: "root-1412/Timbre".into(),
            notes: "Desktop updates".into(),
            assets: vec![format!("linux-x86_64={}", asset.display())],
            rollout: 50,
            published_at: Some("2026-12-14T00:00:00Z".into()),
            output: None,
        }
    }

    #[test]
    fn builds_a_manifest_with_url_hash_and_size() {
        let directory = tempfile::tempdir().unwrap();
        let asset_path = directory.path().join("Timbre_0.2.0_amd64.AppImage");
        std::fs::write(&asset_path, b"release artifact").unwrap();

        let signing_key = test_signing_key();
        let manifest =
            build_manifest_with_signing_key(&manifest_args(&asset_path), &signing_key).unwrap();

        assert_eq!(manifest.schema_version, 1);
        assert_eq!(manifest.version, "0.2.0");
        assert_eq!(manifest.notes, "Desktop updates");
        assert_eq!(manifest.published_at, "2026-12-14T00:00:00Z");
        assert_eq!(manifest.rollout, 50);
        let asset = manifest
            .asset_for(&"linux-x86_64".parse().unwrap())
            .unwrap();
        assert_eq!(
            asset.url,
            "https://github.com/root-1412/Timbre/releases/download/v0.2.0/Timbre_0.2.0_amd64.AppImage"
        );
        assert_eq!(
            asset.sha256,
            "133cfccb5b503cf4040c95f3dfad56d07c1574283a1e39066b594f6ee33711ba"
        );
        assert_eq!(asset.size_bytes, Some(16));
        let signature = asset
            .signature
            .as_deref()
            .expect("manifest asset should carry a signature");
        assert_eq!(signature.len(), 128);
        let public_key = public_key_from_seed(&signing_key.to_bytes());
        verify_asset_signature(asset, &public_key).unwrap();
        assert_eq!(
            hex::decode(signature).unwrap(),
            signing_key
                .sign(&update_signing_payload(&asset.sha256))
                .to_bytes()
                .to_vec()
        );

        let json = serde_json::to_value(&manifest).unwrap();
        assert_eq!(
            json["platforms"]["linux-x86_64"]["signature"],
            serde_json::json!(signature)
        );
        assert_eq!(json["platforms"]["linux-x86_64"]["size_bytes"], 16);
    }

    #[test]
    fn rejects_missing_and_invalid_signing_keys() {
        assert!(signing_key_from_seed(None).is_err());
        assert!(signing_key_from_seed(Some("")).is_err());
        assert!(signing_key_from_seed(Some("   ")).is_err());
        assert!(signing_key_from_seed(Some(&"ab".repeat(31))).is_err());
        assert!(signing_key_from_seed(Some(&"ab".repeat(33))).is_err());
        assert!(signing_key_from_seed(Some(&"zz".repeat(32))).is_err());
        assert!(signing_key_from_seed(Some(&"ab".repeat(32))).is_ok());
    }

    #[test]
    fn public_key_from_seed_is_deterministic_hex() {
        let rfc_seed: [u8; 32] =
            hex::decode("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60")
                .unwrap()
                .try_into()
                .unwrap();
        assert_eq!(
            public_key_from_seed(&rfc_seed),
            "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a"
        );

        let seed = [7u8; 32];
        let public_key = public_key_from_seed(&seed);
        assert_eq!(public_key.len(), 64);
        assert_eq!(public_key, public_key_from_seed(&seed));
        assert!(
            public_key
                .chars()
                .all(|character| character.is_ascii_hexdigit())
        );
    }

    #[test]
    fn defaults_tag_and_published_at() {
        let directory = tempfile::tempdir().unwrap();
        let asset_path = directory.path().join("Timbre.AppImage");
        std::fs::write(&asset_path, b"x").unwrap();
        let mut args = manifest_args(&asset_path);
        args.version = "0.2.0".into();
        args.tag = None;
        args.published_at = None;

        let manifest = build_manifest_with_signing_key(&args, &test_signing_key()).unwrap();

        assert!(manifest.version == "0.2.0");
        assert!(
            manifest
                .asset_for(&"linux-x86_64".parse().unwrap())
                .unwrap()
                .url
                .contains("/download/v0.2.0/")
        );
        assert!(manifest.published_at.ends_with('Z'));
        assert!(manifest.published_at.len() == 20);
    }

    #[test]
    fn rejects_invalid_or_duplicate_manifest_assets() {
        let directory = tempfile::tempdir().unwrap();
        let asset_path = directory.path().join("Timbre.AppImage");
        std::fs::write(&asset_path, b"x").unwrap();

        let mut missing = manifest_args(&asset_path);
        missing.assets = vec![format!(
            "linux-x86_64={}",
            directory.path().join("missing").display()
        )];
        assert!(build_manifest_with_signing_key(&missing, &test_signing_key()).is_err());

        let mut malformed = manifest_args(&asset_path);
        malformed.assets = vec!["linux-x86_64".into()];
        assert!(build_manifest_with_signing_key(&malformed, &test_signing_key()).is_err());

        let mut duplicate = manifest_args(&asset_path);
        duplicate.assets = vec![
            format!("linux-x86_64={}", asset_path.display()),
            format!("linux-x86_64={}", asset_path.display()),
        ];
        assert!(build_manifest_with_signing_key(&duplicate, &test_signing_key()).is_err());

        let mut invalid_platform = manifest_args(&asset_path);
        invalid_platform.assets = vec![format!("linux x86={}", asset_path.display())];
        assert!(build_manifest_with_signing_key(&invalid_platform, &test_signing_key()).is_err());

        let mut empty = manifest_args(&asset_path);
        empty.assets.clear();
        assert!(build_manifest_with_signing_key(&empty, &test_signing_key()).is_err());

        let mut rollout = manifest_args(&asset_path);
        rollout.rollout = 101;
        assert!(build_manifest_with_signing_key(&rollout, &test_signing_key()).is_err());
    }

    #[test]
    fn rejects_invalid_versions_tags_and_repositories() {
        let directory = tempfile::tempdir().unwrap();
        let asset_path = directory.path().join("Timbre.AppImage");
        std::fs::write(&asset_path, b"x").unwrap();

        for version in ["", "one", "0.2", "v0.2.0/evil"] {
            let mut args = manifest_args(&asset_path);
            args.version = version.into();
            assert!(
                build_manifest_with_signing_key(&args, &test_signing_key()).is_err(),
                "version {version:?}"
            );
        }
        for tag in ["", "0.2.0", "v0.2/evil", "v0.2.0?x=1"] {
            assert!(validate_tag(tag).is_err(), "tag {tag:?}");
        }
        validate_tag("v0.2.0").unwrap();
        validate_tag("v0.2.0-rc.1").unwrap();
        for repository in [
            "",
            "Timbre",
            "owner/",
            "/repo",
            "owner/repo/extra",
            "owner repo/x",
        ] {
            assert!(
                validate_repository(repository).is_err(),
                "repository {repository:?}"
            );
        }
        validate_repository("root-1412/Timbre").unwrap();
    }

    #[test]
    fn parses_asset_specs() {
        let (platform, path) = parse_asset_spec("linux-x86_64=/tmp/a=b.AppImage").unwrap();
        assert_eq!(platform.as_str(), "linux-x86_64");
        assert_eq!(path, PathBuf::from("/tmp/a=b.AppImage"));
        assert!(parse_asset_spec("linux-x86_64").is_err());
        assert!(parse_asset_spec("=path").is_err());
        assert!(parse_asset_spec("linux=").is_err());
    }
}
