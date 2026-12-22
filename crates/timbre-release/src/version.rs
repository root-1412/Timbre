use std::fs;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use semver::Version;

use crate::cli::CheckVersionArgs;

pub(crate) fn run(args: CheckVersionArgs) -> Result<()> {
    let version = check_version(&args.tag, &args.root)?;
    println!("release versions match {version}");
    Ok(())
}

pub(crate) fn normalize_version(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    let trimmed = trimmed.strip_prefix('v').unwrap_or(trimmed);
    let version =
        Version::parse(trimmed).with_context(|| format!("invalid release version `{raw}`"))?;
    Ok(version.to_string())
}

pub(crate) fn validate_tag(tag: &str) -> Result<()> {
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

pub(crate) fn validate_repository(repository: &str) -> Result<()> {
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
        valid(owner) && valid(name),
        "repository `{repository}` must be in OWNER/REPO form"
    );
    Ok(())
}

#[derive(serde::Deserialize)]
struct VersionFile {
    version: String,
}

pub(crate) fn check_version(tag: &str, root: &Path) -> Result<String> {
    validate_tag(tag)?;
    let version = normalize_version(tag)?;

    let workspace_cargo = read_file(&root.join("Cargo.toml"))?;
    let expected_workspace = toml_value(&workspace_cargo, "[workspace.package]", "version")
        .context("Cargo.toml has no [workspace.package] version")?;

    let desktop_cargo = read_file(&root.join("apps/desktop/src-tauri/Cargo.toml"))?;
    let expected_desktop = toml_value(&desktop_cargo, "[package]", "version")
        .context("apps/desktop/src-tauri/Cargo.toml has no [package] version")?;

    let tauri_conf: VersionFile = read_json(&root.join("apps/desktop/src-tauri/tauri.conf.json"))?;
    let tauri_version = tauri_conf.version;

    let desktop_package: VersionFile = read_json(&root.join("apps/desktop/package.json"))?;
    let package_version = desktop_package.version;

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

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let text = read_file(path)?;
    serde_json::from_str(&text).with_context(|| format!("invalid JSON in {}", path.display()))
}

pub(crate) fn toml_value(text: &str, section: &str, key: &str) -> Option<String> {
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
            "[package]\nname = \"timbre-desktop\"\nversion = \"0.2.0\"\n",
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
    fn parses_toml_sections() {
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
    }
}
