use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, ensure};
use clap::{Args, Parser, Subcommand};
use ed25519_dalek::{Signer, SigningKey};
use semver::Version;
use tafseel_core::ModelStore;
use tafseel_core::update::{UpdateAsset, UpdateManifest, update_signing_payload};

const UPDATE_SIGNING_KEY_ENV: &str = "TAFSEEL_UPDATE_SIGNING_KEY";

#[derive(Parser, Debug)]
#[command(
    name = "tafseel-release",
    version,
    about = "Tafseel release helper: version checks and latest.json manifests"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Generate the `latest.json` update manifest for a GitHub Release.
    Manifest(ManifestArgs),
    /// Print the public key for `TAFSEEL_UPDATE_SIGNING_KEY`.
    PublicKey,
    /// Check that a release tag matches the versions in the repository.
    CheckVersion(CheckVersionArgs),
}

#[derive(Args, Debug)]
struct ManifestArgs {
    /// Release version (for example `0.2.0` or `v0.2.0`).
    #[arg(long)]
    version: String,
    /// GitHub release tag used in download URLs (defaults to `v<version>`).
    #[arg(long)]
    tag: Option<String>,
    /// GitHub repository in `OWNER/REPO` form.
    #[arg(long)]
    repository: String,
    /// Release notes included in the manifest.
    #[arg(long, default_value = "")]
    notes: String,
    /// Artifact in `PLATFORM=PATH` form, for example `linux-x86_64=Tafseel.AppImage`.
    #[arg(long = "asset", value_name = "PLATFORM=PATH")]
    assets: Vec<String>,
    /// Rollout percentage (0-100).
    #[arg(long, default_value_t = 100)]
    rollout: u8,
    /// RFC 3339 timestamp; defaults to the current UTC time.
    #[arg(long)]
    published_at: Option<String>,
    /// Write the manifest to this path instead of stdout.
    #[arg(long)]
    output: Option<PathBuf>,
}

#[derive(Args, Debug)]
struct CheckVersionArgs {
    /// Release tag (for example `v0.2.0`).
    #[arg(long)]
    tag: String,
    /// Repository root; defaults to the current directory.
    #[arg(long, default_value = ".")]
    root: PathBuf,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::Manifest(args) => {
            let manifest = build_manifest(&args)?;
            write_manifest(&manifest, args.output.as_deref())?;
            if let Some(output) = args.output {
                println!("wrote {}", output.display());
            }
            Ok(())
        }
        Command::PublicKey => {
            let signing_key = signing_key_from_env()?;
            println!("{}", public_key_from_seed(&signing_key.to_bytes()));
            Ok(())
        }
        Command::CheckVersion(args) => {
            let version = check_version(&args.tag, &args.root)?;
            println!("release versions match {version}");
            Ok(())
        }
    }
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

fn normalize_version(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    let trimmed = trimmed.strip_prefix('v').unwrap_or(trimmed);
    let version =
        Version::parse(trimmed).with_context(|| format!("invalid release version `{raw}`"))?;
    Ok(version.to_string())
}

fn validate_tag(tag: &str) -> Result<()> {
    ensure!(!tag.trim().is_empty(), "release tag is empty");
    let version = tag
        .strip_prefix('v')
        .with_context(|| format!("release tag `{tag}` must start with `v`"))?;
    ensure!(
        !version.starts_with('v'),
        "release tag `{tag}` has too many `v` prefixes"
    );
    let normalized = normalize_version(version)?;
    ensure!(
        tag == format!("v{normalized}"),
        "release tag `{tag}` is not a valid `vMAJOR.MINOR.PATCH` tag"
    );
    Ok(())
}

fn validate_repository(repository: &str) -> Result<()> {
    let (owner, name) = repository
        .split_once('/')
        .with_context(|| format!("repository `{repository}` must be in OWNER/REPO form"))?;
    let valid = |part: &str| {
        !part.is_empty()
            && part.chars().all(|character| {
                character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_')
            })
    };
    ensure!(
        valid(owner) && valid(name) && !name.contains('/'),
        "repository `{repository}` must be in OWNER/REPO form"
    );
    Ok(())
}

fn valid_platform_key(platform: &str) -> bool {
    !platform.is_empty()
        && platform.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.')
        })
}

fn parse_asset_spec(spec: &str) -> Result<(String, PathBuf)> {
    let (platform, path) = spec
        .split_once('=')
        .with_context(|| format!("asset `{spec}` must be in PLATFORM=PATH form"))?;
    ensure!(
        !platform.trim().is_empty(),
        "asset `{spec}` has an empty platform"
    );
    ensure!(!path.is_empty(), "asset `{spec}` has an empty path");
    Ok((platform.to_string(), PathBuf::from(path)))
}

fn url_encode_file_name(name: &str) -> String {
    let mut encoded = String::with_capacity(name.len());
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

fn format_rfc3339_utc(seconds: u64) -> String {
    let days = (seconds / 86_400) as i64;
    let seconds_of_day = seconds % 86_400;
    let (year, month, day) = civil_from_days(days);
    let hour = seconds_of_day / 3_600;
    let minute = (seconds_of_day % 3_600) / 60;
    let second = seconds_of_day % 60;
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Convert days since 1970-01-01 to a proleptic Gregorian (year, month, day).
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { year + 1 } else { year };
    (year, month, day)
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
            valid_platform_key(&platform),
            "invalid platform key `{platform}`"
        );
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
        let sha256 = ModelStore::sha256_file(&path)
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

fn check_version(tag: &str, root: &Path) -> Result<String> {
    validate_tag(tag)?;
    let version = normalize_version(tag)?;

    let workspace_cargo = read_file(&root.join("Cargo.toml"))?;
    let expected_workspace = toml_value(&workspace_cargo, "[workspace.package]", "version")
        .context("Cargo.toml has no [workspace.package] version")?;

    let desktop_cargo = read_file(&root.join("apps/desktop/src-tauri/Cargo.toml"))?;
    let expected_desktop = toml_value(&desktop_cargo, "[package]", "version")
        .context("apps/desktop/src-tauri/Cargo.toml has no [package] version")?;

    let tauri_conf = read_json(&root.join("apps/desktop/src-tauri/tauri.conf.json"))?;
    let tauri_version = tauri_conf
        .get("version")
        .and_then(|value| value.as_str())
        .context("apps/desktop/src-tauri/tauri.conf.json has no version")?
        .to_string();

    let desktop_package = read_json(&root.join("apps/desktop/package.json"))?;
    let package_version = desktop_package
        .get("version")
        .and_then(|value| value.as_str())
        .context("apps/desktop/package.json has no version")?
        .to_string();

    let checks = [
        ("Cargo.toml", expected_workspace),
        ("apps/desktop/src-tauri/Cargo.toml", expected_desktop),
        ("apps/desktop/src-tauri/tauri.conf.json", tauri_version),
        ("apps/desktop/package.json", package_version),
    ];
    let mismatches: Vec<String> = checks
        .into_iter()
        .filter(|(_, found)| *found != version)
        .map(|(path, found)| format!("{path} = {found}"))
        .collect();
    ensure!(
        mismatches.is_empty(),
        "version mismatch for tag {tag}: expected {version}, found {}",
        mismatches.join(", ")
    );
    Ok(version)
}

fn read_file(path: &Path) -> Result<String> {
    fs::read_to_string(path).with_context(|| format!("could not read {}", path.display()))
}

fn read_json(path: &Path) -> Result<serde_json::Value> {
    let text = read_file(path)?;
    serde_json::from_str(&text).with_context(|| format!("invalid JSON in {}", path.display()))
}

fn toml_value(text: &str, section: &str, key: &str) -> Option<String> {
    let wanted = section
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim();
    let mut current = String::new();
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.starts_with('[') && line.ends_with(']') {
            current = line[1..line.len() - 1].trim().to_string();
            continue;
        }
        if current != wanted {
            continue;
        }
        let Some((name, value)) = line.split_once('=') else {
            continue;
        };
        if name.trim() != key {
            continue;
        }
        let value = value.trim();
        if let Some(rest) = value.strip_prefix('"') {
            if let Some(end) = rest.find('"') {
                return Some(rest[..end].to_string());
            }
        }
        return Some(value.split_whitespace().next().unwrap_or("").to_string());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::SigningKey;
    use tafseel_core::update::{update_signing_payload, verify_asset_signature};

    fn test_signing_key() -> SigningKey {
        SigningKey::from_bytes(&[7u8; 32])
    }

    fn manifest_args(asset: &std::path::Path) -> ManifestArgs {
        ManifestArgs {
            version: "v0.2.0".into(),
            tag: Some("v0.2.0".into()),
            repository: "root-1412/Tafseel".into(),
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
        let asset_path = directory.path().join("Tafseel_0.2.0_amd64.AppImage");
        std::fs::write(&asset_path, b"release artifact").unwrap();

        let signing_key = test_signing_key();
        let manifest =
            build_manifest_with_signing_key(&manifest_args(&asset_path), &signing_key).unwrap();

        assert_eq!(manifest.schema_version, 1);
        assert_eq!(manifest.version, "0.2.0");
        assert_eq!(manifest.notes, "Desktop updates");
        assert_eq!(manifest.published_at, "2026-12-14T00:00:00Z");
        assert_eq!(manifest.rollout, 50);
        let asset = manifest.asset_for("linux-x86_64").unwrap();
        assert_eq!(
            asset.url,
            "https://github.com/root-1412/Tafseel/releases/download/v0.2.0/Tafseel_0.2.0_amd64.AppImage"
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
        let asset_path = directory.path().join("Tafseel.AppImage");
        std::fs::write(&asset_path, b"x").unwrap();
        let mut args = manifest_args(&asset_path);
        args.version = "0.2.0".into();
        args.tag = None;
        args.published_at = None;

        let manifest = build_manifest_with_signing_key(&args, &test_signing_key()).unwrap();

        assert!(manifest.version == "0.2.0");
        assert!(
            manifest
                .asset_for("linux-x86_64")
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
        let asset_path = directory.path().join("Tafseel.AppImage");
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
        let asset_path = directory.path().join("Tafseel.AppImage");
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
            "Tafseel",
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
        validate_repository("root-1412/Tafseel").unwrap();
    }

    #[test]
    fn url_encodes_asset_names() {
        assert_eq!(
            url_encode_file_name("Tafseel 0.2.0.AppImage"),
            "Tafseel%200.2.0.AppImage"
        );
        assert_eq!(url_encode_file_name("a+b~c"), "a%2Bb~c");
    }

    #[test]
    fn formats_utc_timestamps() {
        assert_eq!(format_rfc3339_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_rfc3339_utc(1_700_000_000), "2023-11-14T22:13:20Z");
        assert_eq!(format_rfc3339_utc(1_709_210_096), "2024-02-29T12:34:56Z");
    }

    #[test]
    fn checks_release_versions_across_files() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        std::fs::create_dir_all(root.join("apps/desktop/src-tauri")).unwrap();
        std::fs::write(
            root.join("Cargo.toml"),
            "[workspace.package]\nversion = \"0.2.0\"\n",
        )
        .unwrap();
        std::fs::write(
            root.join("apps/desktop/src-tauri/Cargo.toml"),
            "[package]\nname = \"tafseel-desktop\"\nversion = \"0.2.0\"\n",
        )
        .unwrap();
        std::fs::write(
            root.join("apps/desktop/src-tauri/tauri.conf.json"),
            r#"{"version": "0.2.0"}"#,
        )
        .unwrap();
        std::fs::write(
            root.join("apps/desktop/package.json"),
            r#"{"version": "0.2.0"}"#,
        )
        .unwrap();

        assert_eq!(check_version("v0.2.0", root).unwrap(), "0.2.0");

        std::fs::write(
            root.join("apps/desktop/package.json"),
            r#"{"version": "0.1.9"}"#,
        )
        .unwrap();
        let error = check_version("v0.2.0", root).unwrap_err().to_string();
        assert!(error.contains("package.json"), "{error}");
        assert!(error.contains("0.1.9"), "{error}");

        let error = check_version("0.2.0", root).unwrap_err().to_string();
        assert!(error.contains("0.2.0") && error.contains("`v`"), "{error}");
    }

    #[test]
    fn parses_toml_sections_and_asset_specs() {
        let text = "[package]\nname = \"x\"\nversion = \"0.2.0\"\n\n[workspace.package]\nversion = \"0.3.0\"\n";
        assert_eq!(
            toml_value(text, "[package]", "version").as_deref(),
            Some("0.2.0")
        );
        assert_eq!(
            toml_value(text, "[workspace.package]", "version").as_deref(),
            Some("0.3.0")
        );
        assert_eq!(toml_value(text, "[missing]", "version"), None);

        let (platform, path) = parse_asset_spec("linux-x86_64=/tmp/a=b.AppImage").unwrap();
        assert_eq!(platform, "linux-x86_64");
        assert_eq!(path, PathBuf::from("/tmp/a=b.AppImage"));
        assert!(parse_asset_spec("linux-x86_64").is_err());
        assert!(parse_asset_spec("=path").is_err());
        assert!(parse_asset_spec("linux=").is_err());
    }
}
