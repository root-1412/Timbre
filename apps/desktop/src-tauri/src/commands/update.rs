use std::path::{Path, PathBuf};

use serde::Serialize;
use timbre_core::hardware::current_platform_key;
use timbre_core::update::{
    UpdateAsset, UpdateManifest, download_asset, update_download_path, verified_update_asset,
    verify_asset_signature, verify_downloaded_asset,
};
use url::Url;

const DEFAULT_UPDATE_URL: &str = concat!(
    env!("CARGO_PKG_REPOSITORY"),
    "/releases/latest/download/latest.json"
);

const UPDATE_PUBLIC_KEY: Option<&str> = option_env!("TIMBRE_UPDATE_PUBLIC_KEY");

fn update_public_key() -> Result<&'static str, String> {
    UPDATE_PUBLIC_KEY
        .map(str::trim)
        .filter(|key| !key.is_empty())
        .ok_or_else(|| "TIMBRE_UPDATE_PUBLIC_KEY was not set when Timbre was built".to_string())
}

#[derive(Serialize)]
pub(crate) struct UpdateCheck {
    current: String,
    latest: String,
    update_available: bool,
    notes: String,
    asset: Option<UpdateAsset>,
}

#[derive(Serialize)]
pub(crate) struct UpdateDownload {
    version: String,
    path: String,
}

#[derive(Serialize)]
pub(crate) struct UpdateInstall {
    restart_required: bool,
    message: String,
}

const ALLOWED_UPDATE_MANIFEST_PREFIX: &str = "/root-1412/Timbre/releases/";

fn validate_update_manifest_url(value: &str) -> Result<String, String> {
    let url = Url::parse(value.trim())
        .map_err(|error| format!("invalid update manifest URL: {error}"))?;
    if url.scheme() != "https" {
        return Err("the update manifest URL must use https".to_string());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("the update manifest URL must not contain credentials".to_string());
    }
    if url.host_str() != Some("github.com") || url.port_or_known_default() != Some(443) {
        return Err("the update manifest URL must point at github.com over https".to_string());
    }
    if !url.path().starts_with(ALLOWED_UPDATE_MANIFEST_PREFIX) {
        return Err(format!(
            "the update manifest URL must be under https://github.com{ALLOWED_UPDATE_MANIFEST_PREFIX}"
        ));
    }
    Ok(url.to_string())
}

#[tauri::command]
pub(crate) async fn check_update(manifest_url: Option<String>) -> Result<UpdateCheck, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let url = match manifest_url {
            Some(url) => validate_update_manifest_url(&url)?,
            None => std::env::var("TIMBRE_UPDATE_URL")
                .ok()
                .unwrap_or_else(|| DEFAULT_UPDATE_URL.to_string()),
        };
        let manifest = UpdateManifest::fetch(&url).map_err(|error| error.to_string())?;
        let current = env!("CARGO_PKG_VERSION").to_string();
        let update_available = manifest
            .is_newer_than(&current)
            .map_err(|error| error.to_string())?;
        let platform = current_platform_key();
        let asset = if manifest.asset_for(&platform).is_some() {
            let key = update_public_key()?;
            let asset = verified_update_asset(&manifest, &platform, key)
                .map_err(|error| error.to_string())?;
            asset.cloned()
        } else {
            None
        };
        Ok(UpdateCheck {
            current,
            latest: manifest.version.clone(),
            update_available,
            notes: manifest.notes.clone(),
            asset,
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) async fn download_update(
    version: String,
    asset: UpdateAsset,
) -> Result<UpdateDownload, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let key = update_public_key()?;
        verify_asset_signature(&asset, key).map_err(|error| error.to_string())?;
        let destination =
            update_download_path(&version, &asset.url, None).map_err(|error| error.to_string())?;
        if destination.is_file() && verify_downloaded_asset(&destination, &asset, key).is_ok() {
            return Ok(UpdateDownload {
                version,
                path: destination.display().to_string(),
            });
        }
        download_asset(&destination, &asset).map_err(|error| error.to_string())?;
        verify_downloaded_asset(&destination, &asset, key).map_err(|error| error.to_string())?;
        Ok(UpdateDownload {
            version,
            path: destination.display().to_string(),
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[cfg(target_os = "linux")]
fn install_linux_appimage(downloaded: &Path, destination: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;

    let file_name = destination
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "the running AppImage path has no file name".to_string())?;
    let parent = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let backup = destination.with_file_name(format!("{file_name}.previous"));
    std::fs::copy(destination, &backup)
        .map_err(|error| format!("could not back up the current AppImage: {error}"))?;

    let temp = parent.join(format!(".Timbre-update-{}.AppImage", std::process::id()));
    let result = (|| -> Result<(), String> {
        std::fs::copy(downloaded, &temp)
            .map_err(|error| format!("could not stage the new AppImage: {error}"))?;
        std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o755))
            .map_err(|error| format!("could not make the new AppImage executable: {error}"))?;
        std::fs::rename(&temp, destination)
            .map_err(|error| format!("could not replace the current AppImage: {error}"))
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

/// NSIS silent install, update mode, then relaunch the app from the installer.
#[cfg(any(target_os = "windows", test))]
fn windows_update_installer_args() -> [&'static str; 3] {
    ["/S", "/UPDATE", "/R"]
}

#[cfg(any(target_os = "windows", test))]
fn windows_update_install_message(version: &str) -> String {
    format!("Timbre {version} installer started; the app will relaunch when it finishes.")
}

fn install_update_sync(
    version: &str,
    path: &Path,
    asset: &UpdateAsset,
    public_key_hex: &str,
) -> Result<UpdateInstall, String> {
    if !path.is_file() {
        return Err(format!(
            "downloaded update `{}` does not exist",
            path.display()
        ));
    }
    verify_downloaded_asset(path, asset, public_key_hex).map_err(|error| error.to_string())?;

    #[cfg(target_os = "linux")]
    {
        let current = std::env::var_os("APPIMAGE")
            .map(PathBuf::from)
            .filter(|path| path.is_file())
            .ok_or_else(|| {
                "Automatic updates install into a running AppImage. Download the new release from GitHub instead.".to_string()
            })?;
        install_linux_appimage(path, &current)?;
        Ok(UpdateInstall {
            restart_required: true,
            message: format!("Timbre {version} is installed. Restart to use it."),
        })
    }

    #[cfg(target_os = "windows")]
    {
        // The NSIS installer closes this process, replaces files, and relaunches
        // the app itself (`/R`). Do not wait for it here: the current process
        // may be terminated before the child exits.
        std::process::Command::new(path)
            .args(windows_update_installer_args())
            .spawn()
            .map_err(|error| format!("could not run the update installer: {error}"))?;
        Ok(UpdateInstall {
            restart_required: false,
            message: windows_update_install_message(version),
        })
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = version;
        Err("automatic updates are not supported on this platform".to_string())
    }
}

#[tauri::command]
pub(crate) async fn install_update(
    version: String,
    path: String,
    asset: UpdateAsset,
) -> Result<UpdateInstall, String> {
    let public_key = update_public_key()?;
    tauri::async_runtime::spawn_blocking(move || {
        install_update_sync(&version, Path::new(&path), &asset, public_key)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::scratch_dir;

    #[test]
    fn update_manifest_links_must_target_this_repository_release() {
        assert!(validate_update_manifest_url(DEFAULT_UPDATE_URL).is_ok());
        assert!(validate_update_manifest_url(
            "https://github.com/root-1412/Timbre/releases/download/v1.0.0/latest.json"
        )
        .is_ok());
        for rejected in [
            "http://github.com/root-1412/Timbre/releases/latest/download/latest.json",
            "https://example.test/root-1412/Timbre/releases/latest/download/latest.json",
            "https://github.com/other/repo/releases/latest/download/latest.json",
            "https://user@github.com/root-1412/Timbre/releases/latest/download/latest.json",
            "https://github.com:8443/root-1412/Timbre/releases/latest/download/latest.json",
            "https://github.com/root-1412/Timbre/archive/main.zip",
            "not a url",
        ] {
            assert!(
                validate_update_manifest_url(rejected).is_err(),
                "`{rejected}` should be rejected"
            );
        }
    }

    #[test]
    fn update_url_points_at_this_repository() {
        assert_eq!(
            DEFAULT_UPDATE_URL,
            "https://github.com/root-1412/Timbre/releases/latest/download/latest.json"
        );
        assert_eq!(
            DEFAULT_UPDATE_URL,
            concat!(
                env!("CARGO_PKG_REPOSITORY"),
                "/releases/latest/download/latest.json"
            )
        );
    }

    #[test]
    fn install_update_rejects_tampered_artifact_before_installing() {
        let dir = scratch_dir("update-tampered");
        let current = dir.join("Timbre.AppImage");
        let downloaded = dir.join("downloaded.AppImage");
        std::fs::write(&current, b"old version").unwrap();
        std::fs::write(&downloaded, b"tampered payload").unwrap();
        let asset = UpdateAsset {
            url: String::new(),
            sha256: "0".repeat(64),
            size_bytes: Some(16),
            signature: Some("00".repeat(64)),
        };
        let public_key = "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a";

        let error = match install_update_sync("0.2.0", &downloaded, &asset, public_key) {
            Ok(_) => panic!("a tampered artifact must be rejected before installing"),
            Err(error) => error,
        };

        assert!(error.contains("hash mismatch"), "{error}");
        assert_eq!(std::fs::read(&current).unwrap(), b"old version");

        let mut wrong_signature = asset.clone();
        wrong_signature.sha256 =
            "18d329ffdb6b606aada033d1a02875dff1bffbae1c1c8697d8d44f4e47604c32".into();
        let error = match install_update_sync("0.2.0", &downloaded, &wrong_signature, public_key) {
            Ok(_) => panic!("an invalid signature must be rejected before installing"),
            Err(error) => error,
        };
        assert!(error.contains("signature"), "{error}");
        assert_eq!(std::fs::read(&current).unwrap(), b"old version");
        assert!(!dir.join("Timbre.AppImage.previous").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn installing_an_appimage_keeps_a_previous_copy_and_sets_executable() {
        use std::os::unix::fs::PermissionsExt;

        let dir = scratch_dir("update-appimage");
        let current = dir.join("Timbre.AppImage");
        let downloaded = dir.join("downloaded.AppImage");
        std::fs::write(&current, b"old version").unwrap();
        std::fs::write(&downloaded, b"new version").unwrap();

        install_linux_appimage(&downloaded, &current).expect("install should succeed");

        assert_eq!(std::fs::read(&current).unwrap(), b"new version");
        assert_eq!(
            std::fs::read(dir.join("Timbre.AppImage.previous")).unwrap(),
            b"old version"
        );
        assert_ne!(
            std::fs::metadata(&current).unwrap().permissions().mode() & 0o111,
            0
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn windows_update_installer_uses_nsis_silent_update_flags() {
        assert_eq!(windows_update_installer_args(), ["/S", "/UPDATE", "/R"]);
    }

    #[test]
    fn windows_update_installer_lets_nsis_relaunch_the_app() {
        let message = windows_update_install_message("0.2.0");
        assert!(
            message.contains("0.2.0"),
            "message should name version: {message}"
        );
        assert!(
            message.contains("relaunch"),
            "message should explain the app relaunches after installing: {message}"
        );
    }
}
