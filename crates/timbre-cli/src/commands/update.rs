use anyhow::{Context, Result, anyhow};
use timbre_core::hardware::{PlatformKey, current_platform_key};
use timbre_core::update::{UpdateAsset, UpdateManifest, verified_update_asset, verify_asset_hash};

use crate::cli::UpdateCommand;

pub(crate) fn resolve_update_public_key(flag: Option<String>) -> Result<String> {
    flag
        .or_else(|| option_env!("TIMBRE_UPDATE_PUBLIC_KEY").map(str::to_string))
        .map(|key| key.trim().to_string())
        .filter(|key| !key.is_empty())
        .ok_or_else(|| {
            anyhow!(
                "update verification requires --public-key or TIMBRE_UPDATE_PUBLIC_KEY at build time"
            )
        })
}

pub(crate) fn resolve_platform_key(platform: Option<String>) -> Result<PlatformKey> {
    match platform {
        Some(value) => value
            .parse::<PlatformKey>()
            .with_context(|| format!("invalid platform key `{value}`")),
        None => Ok(current_platform_key()),
    }
}

pub(crate) fn run(command: UpdateCommand) -> Result<()> {
    match command {
        UpdateCommand::Check {
            manifest,
            current,
            platform,
            public_key,
            json,
        } => {
            let manifest = UpdateManifest::fetch(&manifest)
                .with_context(|| format!("could not fetch {manifest}"))?;
            let platform = resolve_platform_key(platform)?;
            let current = current.unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string());
            let newer = manifest.is_newer_than(&current).with_context(|| {
                format!(
                    "could not compare versions {current} and {}",
                    manifest.version
                )
            })?;
            let public_key = resolve_update_public_key(public_key)?;
            let asset = verified_update_asset(&manifest, &platform, &public_key)
                .with_context(|| format!("could not verify manifest for platform {platform}"))?;

            if json {
                let payload = serde_json::json!({
                    "current": current,
                    "latest": manifest.version,
                    "update_available": newer,
                    "platform": platform,
                    "asset": asset,
                    "notes": manifest.notes,
                });
                println!("{}", serde_json::to_string_pretty(&payload)?);
                return Ok(());
            }

            println!("Current  {current}");
            println!("Latest   {}", manifest.version);
            println!("Platform {platform}");
            if newer {
                println!("Update available.");
                match asset {
                    Some(asset) => {
                        println!("  URL    {}", asset.url);
                        println!("  SHA256 {}", asset.sha256);
                        if let Some(size) = asset.size_bytes {
                            println!("  Size   {} MB", size / (1024 * 1024));
                        }
                    }
                    None => println!("  No artifact published for this platform."),
                }
            } else {
                println!("Already up to date.");
            }
            if !manifest.notes.is_empty() {
                println!("\n{}", manifest.notes);
            }
            Ok(())
        }
        UpdateCommand::Verify {
            path,
            manifest,
            platform,
            public_key,
            sha256,
        } => {
            if let Some(manifest_url) = manifest {
                let manifest = UpdateManifest::fetch(&manifest_url)
                    .with_context(|| format!("could not fetch {manifest_url}"))?;
                let platform = resolve_platform_key(platform)?;
                let public_key = resolve_update_public_key(public_key)?;
                let asset = verified_update_asset(&manifest, &platform, &public_key)
                    .with_context(|| format!("could not verify manifest for platform {platform}"))?
                    .ok_or_else(|| {
                        anyhow!("manifest publishes no artifact for platform `{platform}`")
                    })?;
                verify_asset_hash(&path, asset)
                    .with_context(|| format!("could not verify {}", path.display()))?;
                println!(
                    "{} matches the manifest SHA-256 and signature",
                    path.display()
                );
                return Ok(());
            }

            let Some(sha256) = sha256 else {
                return Err(anyhow!("pass --manifest or --sha256"));
            };
            let asset = UpdateAsset {
                url: String::new(),
                sha256,
                size_bytes: None,
                signature: None,
            };
            verify_asset_hash(&path, &asset)
                .with_context(|| format!("could not verify {}", path.display()))?;
            println!("{} matches the expected SHA-256", path.display());
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_public_key_flag_is_trimmed_and_empty_is_rejected() {
        assert_eq!(
            resolve_update_public_key(Some("  abc123  ".to_string())).unwrap(),
            "abc123"
        );
        assert!(resolve_update_public_key(Some("   ".to_string())).is_err());
    }

    #[test]
    fn platform_resolution_uses_override_or_current_device() {
        let override_key = resolve_platform_key(Some("Windows-AMD64".to_string())).unwrap();
        assert_eq!(override_key.as_str(), "windows-x86_64");
        assert_eq!(resolve_platform_key(None).unwrap(), current_platform_key());
        assert!(resolve_platform_key(Some("linux".to_string())).is_err());
    }
}
