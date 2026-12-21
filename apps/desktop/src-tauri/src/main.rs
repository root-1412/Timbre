#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tafseel_core::catalog::Task;
use tafseel_core::modelstore::ModelStore;
use tafseel_core::recommend::{Recommendation, Recommender};
use tafseel_core::update::{download_asset, verify_asset_signature, verify_downloaded_asset};
use tafseel_core::{
    current_platform_key, HardwareProfile, InstalledModel, ModelCatalog, TafseelSettings,
    UpdateAsset, UpdateManifest,
};
use tafseel_engine::{separate_file, BsRoformerModel, MusicSeparationOptions, SeparationOptions};
use tauri::{Emitter, Manager, State};

#[derive(Serialize)]
struct TaskRecommendations {
    task: Task,
    recommendations: Vec<Recommendation>,
}

#[derive(Serialize)]
struct DashboardPayload {
    hardware: HardwareProfile,
    catalog: ModelCatalog,
    tasks: Vec<TaskRecommendations>,
    installed: Vec<InstalledModel>,
}

#[derive(Default)]
struct AppState {
    catalog: OnceLock<Result<ModelCatalog, String>>,
}

impl AppState {
    /// Probe on every call. The frontend throttles dashboard refreshes, and a
    /// cached profile would keep free disk and available RAM stale for the
    /// lifetime of the window.
    fn hardware(&self) -> HardwareProfile {
        HardwareProfile::detect()
    }

    fn catalog(&self) -> Result<ModelCatalog, String> {
        self.catalog
            .get_or_init(|| ModelCatalog::builtin().map_err(|error| error.to_string()))
            .clone()
    }

    fn dashboard(&self) -> Result<DashboardPayload, String> {
        let catalog = self.catalog()?;
        let hardware = self.hardware();
        let tasks = catalog
            .tasks()
            .into_iter()
            .map(|task| TaskRecommendations {
                task,
                recommendations: Recommender::evaluate(&catalog, &hardware, task),
            })
            .collect();
        let store = ModelStore::default_store().map_err(|error| error.to_string())?;
        let installed = store.list().map_err(|error| error.to_string())?;

        Ok(DashboardPayload {
            hardware,
            catalog,
            tasks,
            installed,
        })
    }
}

#[derive(Serialize)]
struct UpdateCheck {
    current: String,
    latest: String,
    update_available: bool,
    notes: String,
    asset: Option<tafseel_core::UpdateAsset>,
}

#[derive(Serialize)]
struct UpdateDownload {
    version: String,
    path: String,
}

#[derive(Serialize)]
struct UpdateInstall {
    restart_required: bool,
    message: String,
}

#[derive(Serialize)]
struct PreflightReport {
    ok: bool,
    issues: Vec<tafseel_core::preflight::PreflightIssue>,
}

#[derive(Serialize)]
struct SeparationOutcome {
    output_dir: String,
    files: Vec<String>,
    peak_clean: f32,
}

#[derive(Serialize)]
struct MusicStemFile {
    label: String,
    path: String,
    peak: f32,
}

#[derive(Serialize)]
struct MusicSeparationOutcome {
    output_dir: String,
    files: Vec<MusicStemFile>,
    peak: f32,
}

const DEFAULT_UPDATE_URL: &str = concat!(
    env!("CARGO_PKG_REPOSITORY"),
    "/releases/latest/download/latest.json"
);

const UPDATE_PUBLIC_KEY: Option<&str> = option_env!("TAFSEEL_UPDATE_PUBLIC_KEY");

fn update_public_key() -> Result<&'static str, String> {
    UPDATE_PUBLIC_KEY
        .map(str::trim)
        .filter(|key| !key.is_empty())
        .ok_or_else(|| "TAFSEEL_UPDATE_PUBLIC_KEY was not set when Tafseel was built".to_string())
}

/// Make `asset://` audio work in an installed build.
///
/// Tauri's asset protocol is served by a GStreamer plugin. A `--no-bundle`
/// binary is not marked as packaged, so Tauri never adds the plugin directory
/// to `GST_PLUGIN_PATH`; WebKit then shows every stem as "Error". Bundled
/// deb builds ship the plugin in the Tauri resource directory
/// (`/usr/lib/Tafseel/gstreamer-1.0`); AppImage builds with
/// `bundleMediaFramework` place it in `/usr/lib/gstreamer-1.0`.
fn setup_asset_media_plugin() {
    let mut candidates = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        candidates.push(
            PathBuf::from(home)
                .join(".local")
                .join("lib")
                .join("Tafseel")
                .join("gstreamer-1.0"),
        );
    }
    if let Some(appdir) = std::env::var_os("APPDIR") {
        let appdir = PathBuf::from(appdir);
        candidates.push(
            appdir
                .join("usr")
                .join("lib")
                .join("Tafseel")
                .join("gstreamer-1.0"),
        );
        candidates.push(appdir.join("usr").join("lib").join("gstreamer-1.0"));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("gstreamer-1.0"));
            candidates.push(
                dir.join("..")
                    .join("lib")
                    .join("Tafseel")
                    .join("gstreamer-1.0"),
            );
            candidates.push(dir.join("..").join("lib").join("gstreamer-1.0"));
        }
    }
    candidates.push(PathBuf::from("/usr/lib/Tafseel").join("gstreamer-1.0"));

    let Some(plugin_dir) = candidates.into_iter().find(|path| path.is_dir()) else {
        return;
    };

    let mut paths = vec![plugin_dir];
    if let Some(existing) = std::env::var_os("GST_PLUGIN_PATH") {
        paths.extend(std::env::split_paths(&existing));
    }
    if let Ok(joined) = std::env::join_paths(paths) {
        std::env::set_var("GST_PLUGIN_PATH", joined);
    }
    if std::env::var_os("WEBKIT_GST_ALLOWED_URI_PROTOCOLS").is_none() {
        std::env::set_var("WEBKIT_GST_ALLOWED_URI_PROTOCOLS", "asset");
    }
}

#[tauri::command]
async fn get_dashboard(state: State<'_, Arc<AppState>>) -> Result<DashboardPayload, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.dashboard())
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
fn probe_hardware(state: State<'_, Arc<AppState>>) -> HardwareProfile {
    state.hardware()
}

fn command_available(name: &str) -> bool {
    std::process::Command::new(name)
        .arg("-version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

fn probe_duration(input: &str) -> Option<f64> {
    let ffprobe = std::env::var("TAFSEEL_FFPROBE").unwrap_or_else(|_| "ffprobe".to_string());
    let output = std::process::Command::new(ffprobe)
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "default=noprint_wrappers=1:nokey=1",
        ])
        .arg(input)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|duration| *duration > 0.0)
}

/// Fail in a second instead of ten minutes into a separation.
#[tauri::command]
async fn preflight_separation(
    state: State<'_, Arc<AppState>>,
    model_id: String,
    model_path: String,
    input_path: String,
) -> Result<PreflightReport, String> {
    use tafseel_core::preflight::{self, PreflightInput, PreflightIssue, Severity};

    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || {
        let catalog = state.catalog()?;
        let entry = catalog
            .find(&model_id)
            .ok_or_else(|| format!("unknown model `{model_id}`"))?;
        let mut issues = Vec::new();

        let input_exists = Path::new(&input_path).is_file();
        if !input_exists {
            issues.push(PreflightIssue {
                severity: Severity::Error,
                message: "The selected input file no longer exists.".to_string(),
            });
        }
        if !Path::new(&model_path).is_file() {
            issues.push(PreflightIssue {
                severity: Severity::Error,
                message:
                    "The selected model file is missing. Import it again from the Models page."
                        .to_string(),
            });
        }

        let ffmpeg = std::env::var("TAFSEEL_FFMPEG").unwrap_or_else(|_| "ffmpeg".to_string());
        if !command_available(&ffmpeg) {
            issues.push(PreflightIssue {
                severity: Severity::Error,
                message: "FFmpeg was not found. Install it or set TAFSEEL_FFMPEG.".to_string(),
            });
        }

        let duration = probe_duration(&input_path);
        if duration.is_none() && input_exists {
            issues.push(preflight::unknown_duration_warning());
        }

        let hardware = state.hardware();
        let workspace = preflight::separation_workspace_mb(duration.unwrap_or(0.0));
        issues.extend(preflight::check(PreflightInput {
            required_disk_mb: workspace.max(entry.requirements.min_free_disk_mb),
            free_disk_mb: hardware.free_disk_mb,
            required_ram_mb: entry.requirements.min_ram_mb,
            available_ram_mb: hardware.available_ram_mb,
        }));

        Ok(PreflightReport {
            ok: !preflight::has_errors(&issues),
            issues,
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
fn get_catalog(state: State<'_, Arc<AppState>>) -> Result<ModelCatalog, String> {
    state.catalog()
}

#[tauri::command]
fn recommend_models(
    task: Option<String>,
    state: State<'_, Arc<AppState>>,
) -> Result<Vec<TaskRecommendations>, String> {
    let catalog = state.catalog()?;
    let hardware = state.hardware();

    let tasks = match task {
        Some(value) => vec![value.parse::<Task>()?],
        None => catalog.tasks(),
    };

    Ok(tasks
        .into_iter()
        .map(|task| TaskRecommendations {
            task,
            recommendations: Recommender::evaluate(&catalog, &hardware, task),
        })
        .collect())
}

#[tauri::command]
fn list_installed_models() -> Result<Vec<InstalledModel>, String> {
    let store = ModelStore::default_store().map_err(|error| error.to_string())?;
    store.list().map_err(|error| error.to_string())
}

#[tauri::command]
fn get_settings() -> TafseelSettings {
    TafseelSettings::load()
}

#[tauri::command]
fn save_settings(settings: TafseelSettings) -> Result<(), String> {
    settings.save().map_err(|error| error.to_string())
}

#[tauri::command]
async fn verify_model(
    path: String,
    model_id: String,
) -> Result<Vec<tafseel_core::ModelFile>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let catalog = ModelCatalog::builtin().map_err(|error| error.to_string())?;
        let entry = catalog
            .find(&model_id)
            .ok_or_else(|| format!("unknown model `{model_id}`"))?;
        ModelStore::verify(&PathBuf::from(path), entry).map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn import_model(
    path: String,
    model_id: String,
) -> Result<tafseel_core::InstalledModel, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let catalog = ModelCatalog::builtin().map_err(|error| error.to_string())?;
        let entry = catalog
            .find(&model_id)
            .ok_or_else(|| format!("unknown model `{model_id}`"))?;
        let store = ModelStore::default_store().map_err(|error| error.to_string())?;
        store
            .import(&PathBuf::from(path), entry)
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn check_update(manifest_url: Option<String>) -> Result<UpdateCheck, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let url = manifest_url
            .or_else(|| std::env::var("TAFSEEL_UPDATE_URL").ok())
            .unwrap_or_else(|| DEFAULT_UPDATE_URL.to_string());
        let manifest = UpdateManifest::fetch(&url).map_err(|error| error.to_string())?;
        let current = env!("CARGO_PKG_VERSION").to_string();
        let update_available = manifest
            .is_newer_than(&current)
            .map_err(|error| error.to_string())?;
        let platform = current_platform_key();
        let asset = manifest.asset_for(&platform).cloned();
        if update_available {
            if let Some(asset) = asset.as_ref() {
                let key = update_public_key()?;
                verify_asset_signature(asset, key).map_err(|error| error.to_string())?;
            }
        }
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

fn update_file_name(url: &str) -> String {
    let trimmed = url.split(['?', '#']).next().unwrap_or(url);
    let last = trimmed.rsplit('/').next().unwrap_or("");
    let cleaned: String = last
        .chars()
        .filter(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_')
        })
        .collect();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        "Tafseel-update".to_string()
    } else {
        cleaned
    }
}

fn is_safe_version_segment(version: &str) -> bool {
    !version.is_empty()
        && version != "."
        && version != ".."
        && version.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_')
        })
}

fn update_download_path(
    version: &str,
    url: &str,
    root: Option<PathBuf>,
) -> Result<PathBuf, String> {
    if !is_safe_version_segment(version) {
        return Err(format!("invalid update version `{version}`"));
    }
    let base = root.unwrap_or_else(|| {
        dirs::data_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("Tafseel")
    });
    Ok(base
        .join("updates")
        .join(version)
        .join(update_file_name(url)))
}

#[tauri::command]
async fn download_update(version: String, asset: UpdateAsset) -> Result<UpdateDownload, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let key = update_public_key()?;
        verify_asset_signature(&asset, key).map_err(|error| error.to_string())?;
        let destination = update_download_path(&version, &asset.url, None)?;
        if destination.is_file() && verify_downloaded_asset(&destination, &asset, key).is_ok() {
            return Ok(UpdateDownload {
                version,
                path: destination.display().to_string(),
            });
        }
        download_asset(&asset, &destination).map_err(|error| error.to_string())?;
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

    let temp = parent.join(format!(".Tafseel-update-{}.AppImage", std::process::id()));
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
    format!("Tafseel {version} installer started; the app will relaunch when it finishes.")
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
            message: format!("Tafseel {version} is installed. Restart to use it."),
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
async fn install_update(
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

#[tauri::command]
fn restart_app(app: tauri::AppHandle) {
    app.restart();
}

fn separation_dir(root: Option<PathBuf>) -> PathBuf {
    let base = root.unwrap_or_else(|| {
        dirs::data_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("Tafseel")
            .join("separations")
    });
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    base.join(format!("run-{stamp}"))
}

fn music_separation_dir(root: Option<PathBuf>) -> PathBuf {
    let base = root.unwrap_or_else(|| {
        dirs::data_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("Tafseel")
            .join("music-separations")
    });
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    base.join(format!("run-{stamp}"))
}

/// Decode a media file into a float PCM WAV.
///
/// `channels` is the channel count ffmpeg mixes down to, so callers that only
/// need one track can ask for mono instead of paying for a stereo buffer.
fn decode_to_wav(
    input: &str,
    output: &Path,
    sample_rate: u32,
    channels: u32,
) -> Result<(), String> {
    if let Some(parent) = output.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let ffmpeg = std::env::var("TAFSEEL_FFMPEG").unwrap_or_else(|_| "ffmpeg".to_string());
    let result = std::process::Command::new(&ffmpeg)
        .arg("-y")
        .arg("-hide_banner")
        .arg("-loglevel")
        .arg("error")
        .arg("-i")
        .arg(input)
        .arg("-vn")
        .arg("-ac")
        .arg(channels.to_string())
        .arg("-ar")
        .arg(sample_rate.to_string())
        .arg("-c:a")
        .arg("pcm_f32le")
        .arg(output)
        .output()
        .map_err(|error| format!("could not run ffmpeg ({ffmpeg}): {error}"))?;
    if !result.status.success() {
        let stderr = String::from_utf8_lossy(&result.stderr);
        let detail = stderr.trim();
        let detail = if detail.is_empty() {
            "no ffmpeg error output"
        } else {
            detail
        };
        return Err(format!("ffmpeg could not decode the input file: {detail}"));
    }
    Ok(())
}

#[tauri::command]
async fn run_separation(
    app: tauri::AppHandle,
    model_path: String,
    input_path: String,
    output_dir: Option<String>,
) -> Result<SeparationOutcome, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let settings = TafseelSettings::load();
        let output_dir = output_dir
            .map(PathBuf::from)
            .unwrap_or_else(|| separation_dir(settings.output_dir.clone().map(PathBuf::from)));
        std::fs::create_dir_all(&output_dir).map_err(|error| error.to_string())?;
        // The asset protocol only serves the app's own storage. A custom output
        // folder is outside that scope, so grant just this run's folder.
        app.asset_protocol_scope()
            .allow_directory(&output_dir, false)
            .map_err(|error| format!("could not expose the output folder for playback: {error}"))?;

        let temporary = output_dir.join("input-48k.wav");
        let ffmpeg = std::env::var("TAFSEEL_FFMPEG").unwrap_or_else(|_| "ffmpeg".to_string());
        let status = std::process::Command::new(&ffmpeg)
            .arg("-y")
            .arg("-hide_banner")
            .arg("-loglevel")
            .arg("error")
            .arg("-i")
            .arg(&input_path)
            .arg("-vn")
            .arg("-ac")
            .arg("2")
            .arg("-ar")
            .arg("48000")
            .arg("-c:a")
            .arg("pcm_f32le")
            .arg(&temporary)
            .status()
            .map_err(|error| format!("could not run ffmpeg ({ffmpeg}): {error}"))?;
        if !status.success() {
            let _ = std::fs::remove_file(&temporary);
            return Err("ffmpeg could not decode the input file".to_string());
        }

        let mut last_percent = -1i32;
        let options = SeparationOptions {
            threads: settings.effective_threads(),
            ..SeparationOptions::default()
        };
        let result = separate_file(
            Path::new(&model_path),
            &temporary,
            &output_dir,
            &options,
            &mut |fraction, stage| {
                let percent = (fraction * 100.0).round() as i32;
                if percent != last_percent {
                    last_percent = percent;
                    let _ = app.emit(
                        "separation-progress",
                        serde_json::json!({ "fraction": fraction, "stage": stage }),
                    );
                }
            },
        );
        let _ = std::fs::remove_file(&temporary);
        let result = result.map_err(|error| error.to_string())?;

        let files = ["dialogue.wav", "music.wav", "effects.wav", "clean.wav"]
            .iter()
            .map(|name| result.output_dir.join(name).display().to_string())
            .collect();

        Ok(SeparationOutcome {
            output_dir: result.output_dir.display().to_string(),
            files,
            peak_clean: tafseel_engine::wav::peak(&result.clean),
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn run_music_separation(
    app: tauri::AppHandle,
    model_path: String,
    input_path: String,
) -> Result<MusicSeparationOutcome, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let settings = TafseelSettings::load();
        let threads = settings.effective_threads();
        let output_dir = music_separation_dir(settings.output_dir.clone().map(PathBuf::from));
        std::fs::create_dir_all(&output_dir).map_err(|error| error.to_string())?;
        // A custom output folder lives outside the asset protocol's static
        // scope, so grant only the folder this run writes to.
        app.asset_protocol_scope()
            .allow_directory(&output_dir, false)
            .map_err(|error| format!("could not expose the output folder for playback: {error}"))?;

        let temporary = cache_audio_path();
        decode_to_wav(&input_path, &temporary, 44_100, 2)?;
        let input = match tafseel_engine::read_wav(&temporary) {
            Ok(input) => input,
            Err(error) => {
                let _ = std::fs::remove_file(&temporary);
                return Err(error.to_string());
            }
        };
        let _ = std::fs::remove_file(&temporary);

        let mut model = BsRoformerModel::load(Path::new(&model_path), threads)
            .map_err(|error| error.to_string())?;
        let options = MusicSeparationOptions {
            threads,
            ..MusicSeparationOptions::default()
        };
        let mut last_percent = -1i32;
        let stems = model
            .separate(&input, &options, &mut |fraction, stage| {
                let percent = (fraction * 100.0).round() as i32;
                if percent != last_percent {
                    last_percent = percent;
                    let _ = app.emit(
                        "music-separation-progress",
                        serde_json::json!({ "fraction": fraction, "stage": stage }),
                    );
                }
            })
            .map_err(|error| error.to_string())?;

        let mut files = Vec::with_capacity(4);
        for (label, file_name, audio) in [
            ("Drums", "drums.wav", &stems.drums),
            ("Bass", "bass.wav", &stems.bass),
            ("Other", "other.wav", &stems.other),
            ("Vocals", "vocals.wav", &stems.vocals),
        ] {
            let path = output_dir.join(file_name);
            tafseel_engine::write_pcm16(&path, audio, 1.0).map_err(|error| error.to_string())?;
            files.push(MusicStemFile {
                label: label.to_string(),
                path: path.display().to_string(),
                peak: tafseel_engine::wav::peak(audio),
            });
        }

        let peak = files.iter().map(|file| file.peak).fold(0f32, f32::max);

        Ok(MusicSeparationOutcome {
            output_dir: output_dir.display().to_string(),
            files,
            peak,
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[derive(Deserialize)]
struct MixStem {
    path: String,
    gain_db: f32,
    pan: f32,
    mute: bool,
    offset_ms: f64,
}

fn cache_audio_path() -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    dirs::data_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("Tafseel")
        .join("cache")
        .join("audio")
        .join(format!("decoded-{nanos}.wav"))
}

#[tauri::command]
async fn prepare_audio(path: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let output = cache_audio_path();
        if let Some(parent) = output.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        let ffmpeg = std::env::var("TAFSEEL_FFMPEG").unwrap_or_else(|_| "ffmpeg".to_string());
        let status = std::process::Command::new(&ffmpeg)
            .arg("-y")
            .arg("-hide_banner")
            .arg("-loglevel")
            .arg("error")
            .arg("-i")
            .arg(&path)
            .arg("-vn")
            .arg("-ac")
            .arg("2")
            .arg("-ar")
            .arg("48000")
            .arg("-c:a")
            .arg("pcm_f32le")
            .arg(&output)
            .status()
            .map_err(|error| format!("could not run ffmpeg ({ffmpeg}): {error}"))?;
        if !status.success() {
            return Err("ffmpeg could not decode the input file".to_string());
        }
        Ok(output.display().to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn render_mix(
    stems: Vec<MixStem>,
    master_gain_db: f32,
    output_path: String,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut decoded = Vec::new();
        let mut sample_rate = 48_000u32;

        for stem in stems {
            if stem.mute {
                continue;
            }
            let audio = tafseel_engine::wav::read_wav(Path::new(&stem.path))
                .map_err(|error| error.to_string())?;
            sample_rate = audio.sample_rate;
            let stereo = audio.stereo().map_err(|error| error.to_string())?;
            let offset = (stem.offset_ms / 1000.0 * audio.sample_rate as f64).round() as i64;
            decoded.push((stem, stereo, offset));
        }

        if decoded.is_empty() {
            return Err("add at least one audible stem".to_string());
        }

        let shift = decoded
            .iter()
            .map(|(_, _, offset)| *offset)
            .min()
            .unwrap_or(0)
            .min(0)
            .unsigned_abs() as usize;
        let max_frames = decoded
            .iter()
            .map(|(_, audio, offset)| (*offset + shift as i64) as usize + audio.frames())
            .max()
            .unwrap_or(0);

        let mut left = vec![0.0f32; max_frames];
        let mut right = vec![0.0f32; max_frames];
        for (stem, audio, offset) in decoded {
            let offset = (offset + shift as i64) as usize;
            let gain = 10f32.powf(stem.gain_db / 20.0);
            let pan = stem.pan.clamp(-1.0, 1.0);
            let left_gain = gain * if pan > 0.0 { 1.0 - pan } else { 1.0 };
            let right_gain = gain * if pan < 0.0 { 1.0 + pan } else { 1.0 };
            let source = if audio.channel_count() == 1 {
                let channel = &audio.channels[0];
                (channel, channel)
            } else {
                (&audio.channels[0], &audio.channels[1])
            };
            for frame in 0..audio.frames() {
                let target = offset + frame;
                if target >= max_frames {
                    break;
                }
                left[target] += source.0[frame] * left_gain;
                right[target] += source.1[frame] * right_gain;
            }
        }

        let mixed = tafseel_engine::wav::Audio::from_channels(sample_rate, vec![left, right])
            .map_err(|error| error.to_string())?;
        if let Some(parent) = Path::new(&output_path).parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        tafseel_engine::wav::write_pcm16(
            Path::new(&output_path),
            &mixed,
            10f32.powf(master_gain_db / 20.0),
        )
        .map_err(|error| error.to_string())?;
        Ok(output_path)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn render_editor(
    source_path: String,
    output_path: String,
    trim_start: f64,
    trim_end: f64,
    fade_in: f64,
    fade_out: f64,
    gain_db: f32,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let audio = tafseel_engine::wav::read_wav(Path::new(&source_path))
            .map_err(|error| error.to_string())?;
        let stereo = audio.stereo().map_err(|error| error.to_string())?;
        let rate = audio.sample_rate as f64;
        let total = stereo.frames();
        let start = (trim_start.max(0.0) * rate).round() as usize;
        let end = (trim_end.max(0.0) * rate).round() as usize;
        let start = start.min(total);
        let end = end.min(total);
        if end <= start {
            return Err("the trim region is empty".to_string());
        }
        let frames = end - start;
        let gain = 10f32.powf(gain_db / 20.0);
        let fade_in_frames = (fade_in.max(0.0) * rate).round() as usize;
        let fade_out_frames = (fade_out.max(0.0) * rate).round() as usize;
        let mut left = Vec::with_capacity(frames);
        let mut right = Vec::with_capacity(frames);
        for index in 0..frames {
            let mut envelope = gain;
            if fade_in_frames > 0 && index < fade_in_frames {
                envelope *= index as f32 / fade_in_frames as f32;
            }
            if fade_out_frames > 0 && index + fade_out_frames >= frames {
                envelope *= (frames - index) as f32 / fade_out_frames as f32;
            }
            left.push(stereo.channels[0][start + index] * envelope);
            right.push(stereo.channels[1][start + index] * envelope);
        }
        let edited =
            tafseel_engine::wav::Audio::from_channels(audio.sample_rate, vec![left, right])
                .map_err(|error| error.to_string())?;
        if let Some(parent) = Path::new(&output_path).parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        tafseel_engine::wav::write_pcm16(Path::new(&output_path), &edited, 1.0)
            .map_err(|error| error.to_string())?;
        Ok(output_path)
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Progress stages reported with the `transcription-progress` event.
const STAGE_LOADING_MODEL: &str = "Loading model";
const STAGE_TRANSCRIBING: &str = "Transcribing";
const STAGE_DONE: &str = "Done";
const STAGE_FAILED: &str = "Failed";

/// Sample rate the transcription backend expects.
const TRANSCRIBE_SAMPLE_RATE: u32 = 16_000;

/// Channel count the transcription backend expects: one track only.
const TRANSCRIBE_CHANNELS: u32 = 1;

/// Emit one `transcription-progress` event for the transcribe view.
fn emit_transcription_progress(app: &tauri::AppHandle, fraction: f32, stage: &str) {
    let _ = app.emit(
        "transcription-progress",
        serde_json::json!({ "fraction": fraction, "stage": stage }),
    );
}

/// Transcribe a media file locally and return the timestamped transcript.
///
/// The heavy work runs on a blocking worker so the UI keeps painting: the
/// file is decoded to 16 kHz, mixed down to mono, and handed to the local
/// Cohere model. Progress is reported with the `transcription-progress` event.
#[tauri::command]
async fn transcribe_audio(
    app: tauri::AppHandle,
    model_path: String,
    input_path: String,
    language: Option<String>,
) -> Result<tafseel_asr::Transcript, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let settings = TafseelSettings::load();
        let threads = settings.effective_threads();

        // The backend wants 16 kHz mono PCM, so decode the source once into
        // the cache, as a single track, and mix the channels down before the
        // model sees it.
        let temporary = cache_audio_path();
        if let Err(error) = decode_to_wav(
            &input_path,
            &temporary,
            TRANSCRIBE_SAMPLE_RATE,
            TRANSCRIBE_CHANNELS,
        ) {
            let _ = std::fs::remove_file(&temporary);
            emit_transcription_progress(&app, 0.0, STAGE_FAILED);
            return Err(error);
        }
        let decoded = match tafseel_engine::wav::read_wav(&temporary) {
            Ok(audio) => audio,
            Err(error) => {
                let _ = std::fs::remove_file(&temporary);
                emit_transcription_progress(&app, 0.0, STAGE_FAILED);
                return Err(error.to_string());
            }
        };
        let _ = std::fs::remove_file(&temporary);
        let audio = match decoded.mono() {
            Ok(audio) => audio,
            Err(error) => {
                emit_transcription_progress(&app, 0.0, STAGE_FAILED);
                return Err(error.to_string());
            }
        };
        // Release the decoded buffer before the model is loaded, so the
        // samples are not held in memory twice during inference.
        drop(decoded);

        emit_transcription_progress(&app, 0.05, STAGE_LOADING_MODEL);
        let model = match tafseel_asr::TranscribeModel::load(Path::new(&model_path), threads) {
            Ok(model) => model,
            Err(error) => {
                emit_transcription_progress(&app, 0.05, STAGE_FAILED);
                return Err(error.to_string());
            }
        };

        emit_transcription_progress(&app, 0.15, STAGE_TRANSCRIBING);
        let options = tafseel_asr::TranscribeOptions {
            threads,
            // A blank language means "let the model decide", like `None`.
            language: language
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty()),
        };
        match model.transcribe(&audio, &options) {
            Ok(transcript) => {
                emit_transcription_progress(&app, 1.0, STAGE_DONE);
                Ok(transcript)
            }
            Err(error) => {
                emit_transcription_progress(&app, 0.15, STAGE_FAILED);
                Err(error.to_string())
            }
        }
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Write a transcript to disk as UTF-8, creating the folder if needed.
#[tauri::command]
fn export_transcript(path: String, contents: String) -> Result<(), String> {
    let target = PathBuf::from(&path);
    if let Some(parent) = target.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|error| {
                format!(
                    "could not create the folder `{}` for `{path}`: {error}",
                    parent.display()
                )
            })?;
        }
    }
    std::fs::write(&target, contents.as_bytes())
        .map_err(|error| format!("could not write `{path}`: {error}"))
}

#[tauri::command]
fn open_path(path: String) -> Result<(), String> {
    open::that(path).map_err(|error| error.to_string())
}

#[tauri::command]
fn remove_model(id: String) -> Result<(), String> {
    let store = ModelStore::default_store().map_err(|error| error.to_string())?;
    store.remove(&id).map_err(|error| error.to_string())
}

#[tauri::command]
fn open_download_page(url: String) -> Result<(), String> {
    open::that(url).map_err(|error| error.to_string())
}

fn main() {
    setup_asset_media_plugin();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(Arc::new(AppState::default()))
        .setup(|app| {
            let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/128x128.png"))?;
            if let Some(window) = app.get_webview_window("main") {
                window.set_icon(icon)?;
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_dashboard,
            probe_hardware,
            preflight_separation,
            get_catalog,
            recommend_models,
            list_installed_models,
            get_settings,
            save_settings,
            verify_model,
            import_model,
            remove_model,
            check_update,
            download_update,
            install_update,
            restart_app,
            open_download_page,
            run_separation,
            run_music_separation,
            prepare_audio,
            render_mix,
            render_editor,
            transcribe_audio,
            export_transcript,
            open_path,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Tafseel");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A unique scratch directory under the system temp folder.
    fn scratch_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let dir =
            std::env::temp_dir().join(format!("tafseel-{name}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("could not create the scratch directory");
        dir
    }

    #[test]
    fn export_writes_the_contents_as_utf8() {
        let dir = scratch_dir("export-utf8");
        let target = dir.join("transcript.txt");
        export_transcript(target.display().to_string(), "مرحبا بالعالم".to_string())
            .expect("the export should succeed");

        let written = std::fs::read_to_string(&target).expect("the file should be readable");
        assert_eq!(written, "مرحبا بالعالم");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_creates_the_missing_parent_folders() {
        let dir = scratch_dir("export-folders");
        let target = dir.join("nested").join("deeper").join("transcript.srt");
        export_transcript(
            target.display().to_string(),
            "1\n00:00:00,000 --> 00:00:02,500\nمرحبا".to_string(),
        )
        .expect("the export should succeed");

        assert!(target.exists(), "the transcript file should exist");
        let written = std::fs::read_to_string(&target).expect("the file should be readable");
        assert!(written.contains("00:00:00,000 --> 00:00:02,500"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn update_url_points_at_this_repository() {
        assert_eq!(
            DEFAULT_UPDATE_URL,
            "https://github.com/root-1412/Tafseel/releases/latest/download/latest.json"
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
    fn update_download_path_uses_a_safe_version_and_file_name() {
        let root = scratch_dir("update-path");
        let path = update_download_path(
            "0.2.0",
            "https://example.test/releases/download/v0.2.0/Tafseel-0.2.0.AppImage?token=abc",
            Some(root.clone()),
        )
        .expect("the path should be accepted");

        assert_eq!(
            path,
            root.join("updates")
                .join("0.2.0")
                .join("Tafseel-0.2.0.AppImage")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn update_download_path_rejects_traversal_versions() {
        let root = scratch_dir("update-traversal");
        for version in ["../etc", "0.2/0", "", ".."] {
            assert!(
                update_download_path(
                    version,
                    "https://example.test/update.bin",
                    Some(root.clone())
                )
                .is_err(),
                "version `{version}` should be rejected"
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn update_file_name_falls_back_when_the_url_has_no_usable_name() {
        assert_eq!(update_file_name("https://example.test/"), "Tafseel-update");
        assert_eq!(
            update_file_name("https://example.test/assets/Tafseel.deb"),
            "Tafseel.deb"
        );
    }

    #[test]
    fn install_update_rejects_tampered_artifact_before_installing() {
        let dir = scratch_dir("update-tampered");
        let current = dir.join("Tafseel.AppImage");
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
        assert!(!dir.join("Tafseel.AppImage.previous").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn installing_an_appimage_keeps_a_previous_copy_and_sets_executable() {
        use std::os::unix::fs::PermissionsExt;

        let dir = scratch_dir("update-appimage");
        let current = dir.join("Tafseel.AppImage");
        let downloaded = dir.join("downloaded.AppImage");
        std::fs::write(&current, b"old version").unwrap();
        std::fs::write(&downloaded, b"new version").unwrap();

        install_linux_appimage(&downloaded, &current).expect("install should succeed");

        assert_eq!(std::fs::read(&current).unwrap(), b"new version");
        assert_eq!(
            std::fs::read(dir.join("Tafseel.AppImage.previous")).unwrap(),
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

    #[test]
    fn export_error_names_the_path() {
        let dir = scratch_dir("export-error");
        // A folder in the way of the file makes the write fail.
        let target = dir.join("transcript.txt");
        std::fs::create_dir_all(&target).expect("could not create the blocking folder");

        let error = export_transcript(target.display().to_string(), "نص".to_string())
            .expect_err("writing over a folder should fail");
        assert!(
            error.contains(&target.display().to_string()),
            "the error should name the path: {error}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
