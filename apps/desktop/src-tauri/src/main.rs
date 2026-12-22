#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;
use timbre_core::cache::{prune_audio_cache, MAX_DECODED_AUDIO_FILES};
use timbre_core::catalog::{ModelCatalog, ModelFile, Task};
use timbre_core::hardware::{HardwareProfile, current_platform_key};
use timbre_core::modelstore::{InstalledModel, ModelStore};
use timbre_core::recommend::{Recommendation, Recommender};
use timbre_core::settings::TimbreSettings;
use timbre_core::update::{
    UpdateAsset, UpdateManifest, download_asset, verified_update_asset, verify_asset_signature,
    verify_downloaded_asset,
};
use timbre_engine::bs_roformer::{BsRoformerModel, MusicSeparationOptions};
use timbre_engine::edit::{EditOptions, render_edit};
use timbre_engine::mix::MixInput;
use timbre_engine::pipeline::{SeparationOptions, separate_file};
use timbre_engine::wav::{read_wav, write_pcm16};
use url::Url;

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
    approved_output_dirs: Mutex<HashSet<PathBuf>>,
}

impl AppState {
    fn approve_output_dir(&self, path: PathBuf) {
        self.approved_output_dirs
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(path);
    }

    fn approved_output_dirs(&self) -> HashSet<PathBuf> {
        self.approved_output_dirs
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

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
    asset: Option<UpdateAsset>,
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
    issues: Vec<timbre_core::preflight::PreflightIssue>,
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

const UPDATE_PUBLIC_KEY: Option<&str> = option_env!("TIMBRE_UPDATE_PUBLIC_KEY");

fn update_public_key() -> Result<&'static str, String> {
    UPDATE_PUBLIC_KEY
        .map(str::trim)
        .filter(|key| !key.is_empty())
        .ok_or_else(|| "TIMBRE_UPDATE_PUBLIC_KEY was not set when Timbre was built".to_string())
}

/// Make `asset://` audio work in an installed build.
///
/// Tauri's asset protocol is served by a GStreamer plugin. A `--no-bundle`
/// binary is not marked as packaged, so Tauri never adds the plugin directory
/// to `GST_PLUGIN_PATH`; WebKit then shows every stem as "Error". Bundled
/// deb builds ship the plugin in the Tauri resource directory
/// (`/usr/lib/Timbre/gstreamer-1.0`); AppImage builds with
/// `bundleMediaFramework` place it in `/usr/lib/gstreamer-1.0`.
fn setup_asset_media_plugin() {
    let mut candidates = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        candidates.push(
            PathBuf::from(home)
                .join(".local")
                .join("lib")
                .join("Timbre")
                .join("gstreamer-1.0"),
        );
    }
    if let Some(appdir) = std::env::var_os("APPDIR") {
        let appdir = PathBuf::from(appdir);
        candidates.push(
            appdir
                .join("usr")
                .join("lib")
                .join("Timbre")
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
                    .join("Timbre")
                    .join("gstreamer-1.0"),
            );
            candidates.push(dir.join("..").join("lib").join("gstreamer-1.0"));
        }
    }
    candidates.push(PathBuf::from("/usr/lib/Timbre").join("gstreamer-1.0"));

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
    let ffprobe = std::env::var("TIMBRE_FFPROBE").unwrap_or_else(|_| "ffprobe".to_string());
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
    use timbre_core::preflight::{self, PreflightInput, PreflightIssue, Severity};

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

        let ffmpeg = std::env::var("TIMBRE_FFMPEG").unwrap_or_else(|_| "ffmpeg".to_string());
        if !command_available(&ffmpeg) {
            issues.push(PreflightIssue {
                severity: Severity::Error,
                message: "FFmpeg was not found. Install it or set TIMBRE_FFMPEG.".to_string(),
            });
        }

        let duration = probe_duration(&input_path);
        if duration.is_none() && input_exists {
            issues.push(preflight::unknown_duration_warning());
        }

        let hardware = state.hardware();
        let duration_secs = duration.unwrap_or(0.0);
        let (workspace, required_ram_mb) = if entry.task == Task::Music4Stem {
            (
                preflight::music_separation_workspace_mb(duration_secs),
                entry
                    .requirements
                    .min_ram_mb
                    .max(preflight::music_separation_ram_mb(duration_secs)),
            )
        } else {
            (
                preflight::separation_workspace_mb(duration_secs),
                entry.requirements.min_ram_mb,
            )
        };
        issues.extend(preflight::check(PreflightInput {
            required_disk_mb: workspace.max(entry.requirements.min_free_disk_mb),
            free_disk_mb: hardware.free_disk_mb,
            required_ram_mb,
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
        Some(value) => vec![value.parse::<Task>().map_err(|error| error.to_string())?],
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
fn get_settings() -> TimbreSettings {
    TimbreSettings::load().unwrap_or_default()
}

#[tauri::command]
fn app_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

#[tauri::command]
fn save_settings(
    mut settings: TimbreSettings,
    state: State<'_, Arc<AppState>>,
) -> Result<(), String> {
    if settings
        .output_dir
        .as_deref()
        .is_some_and(|value| value.trim().is_empty())
    {
        settings.output_dir = None;
    }
    if let Some(output_dir) = settings.output_dir.as_deref() {
        validate_output_root(output_dir, &state.approved_output_dirs())?;
    }
    settings.save().map_err(|error| error.to_string())
}

#[tauri::command]
fn pick_output_folder(
    app: tauri::AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<Option<String>, String> {
    let Some(picked) = app.dialog().file().blocking_pick_folder() else {
        return Ok(None);
    };
    let path = picked.into_path().map_err(|error| error.to_string())?;
    let canonical = std::fs::canonicalize(&path).map_err(|error| error.to_string())?;
    if !canonical.is_dir() {
        return Err("the selected output folder is not a directory".to_string());
    }
    state.approve_output_dir(canonical.clone());
    Ok(Some(canonical.display().to_string()))
}

#[tauri::command]
async fn verify_model(
    path: String,
    model_id: String,
) -> Result<Vec<ModelFile>, String> {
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
) -> Result<InstalledModel, String> {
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

fn validate_external_url(value: &str) -> Result<String, String> {
    let url = Url::parse(value.trim()).map_err(|error| format!("invalid URL: {error}"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("only absolute http or https URLs are allowed".to_string());
    }
    if url.host_str().is_none() {
        return Err("the URL must include a host".to_string());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("URLs with embedded credentials are not allowed".to_string());
    }
    Ok(url.to_string())
}

#[tauri::command]
async fn check_update(manifest_url: Option<String>) -> Result<UpdateCheck, String> {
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
        "Timbre-update".to_string()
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
            .join("Timbre")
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

fn app_data_root() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("Timbre")
}

fn app_temp_root() -> PathBuf {
    std::env::temp_dir().join("Timbre")
}

fn path_is_within(path: &Path, root: &Path) -> bool {
    path == root || path.starts_with(root)
}

/// A custom output root is trusted only when it lives under Timbre's own
/// storage or the user explicitly selected it through the folder picker.
fn is_allowed_output_root(path: &Path, approved: &HashSet<PathBuf>) -> bool {
    let Some(canonical) = std::fs::canonicalize(path).ok() else {
        return false;
    };
    if !canonical.is_absolute() {
        return false;
    }
    for root in [app_data_root(), app_temp_root()] {
        if std::fs::canonicalize(root)
            .ok()
            .is_some_and(|root| path_is_within(&canonical, &root))
        {
            return true;
        }
    }
    approved
        .iter()
        .any(|root| path_is_within(&canonical, root))
}

/// The file manager may only open Timbre-generated output folders.
fn is_allowed_open_path(
    path: &Path,
    approved: &HashSet<PathBuf>,
    data_root: &Path,
) -> bool {
    let Some(canonical) = std::fs::canonicalize(path).ok() else {
        return false;
    };
    if !canonical.is_absolute() {
        return false;
    }
    let is_app_output = ["separations", "music-separations"]
        .iter()
        .filter_map(|subdir| std::fs::canonicalize(data_root.join(subdir)).ok())
        .any(|root| path_is_within(&canonical, &root));
    is_app_output || approved.iter().any(|root| path_is_within(&canonical, root))
}

fn validate_output_root(value: &str, approved: &HashSet<PathBuf>) -> Result<PathBuf, String> {
    let root = PathBuf::from(value);
    if !root.is_absolute() {
        return Err("the output folder must be an absolute path".to_string());
    }
    if !is_allowed_output_root(&root, approved) {
        return Err(
            "the output folder was not selected through the folder picker; choose it in Settings"
                .to_string(),
        );
    }
    std::fs::canonicalize(&root).map_err(|error| error.to_string())
}

fn separation_output_dir(
    default_subdir: &str,
    settings: &TimbreSettings,
    approved: &HashSet<PathBuf>,
) -> Result<PathBuf, String> {
    let base = match settings
        .output_dir
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(value) => validate_output_root(value, approved)?,
        None => app_data_root().join(default_subdir),
    };
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    Ok(base.join(format!("run-{stamp}")))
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
    let ffmpeg = std::env::var("TIMBRE_FFMPEG").unwrap_or_else(|_| "ffmpeg".to_string());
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
    state: State<'_, Arc<AppState>>,
    model_path: String,
    input_path: String,
) -> Result<SeparationOutcome, String> {
    let approved = state.approved_output_dirs();
    tauri::async_runtime::spawn_blocking(move || {
        let settings = TimbreSettings::load().unwrap_or_default();
        let output_dir = separation_output_dir("separations", &settings, &approved)?;
        std::fs::create_dir_all(&output_dir).map_err(|error| error.to_string())?;
        // The asset protocol only serves the app's own storage. A validated
        // custom output folder is outside that scope, so grant just this run's
        // folder.
        app.asset_protocol_scope()
            .allow_directory(&output_dir, false)
            .map_err(|error| format!("could not expose the output folder for playback: {error}"))?;

        let temporary = output_dir.join("input-48k.wav");
        if let Err(error) = decode_to_wav(&input_path, &temporary, 48_000, 2) {
            let _ = std::fs::remove_file(&temporary);
            return Err(error);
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
            peak_clean: timbre_engine::wav::peak(&result.clean),
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn run_music_separation(
    app: tauri::AppHandle,
    state: State<'_, Arc<AppState>>,
    model_path: String,
    input_path: String,
) -> Result<MusicSeparationOutcome, String> {
    let approved = state.approved_output_dirs();
    tauri::async_runtime::spawn_blocking(move || {
        let settings = TimbreSettings::load().unwrap_or_default();
        let threads = settings.effective_threads();
        let output_dir = separation_output_dir("music-separations", &settings, &approved)?;
        std::fs::create_dir_all(&output_dir).map_err(|error| error.to_string())?;
        // A custom output folder lives outside the asset protocol's static
        // scope, so grant only the folder this run writes to.
        app.asset_protocol_scope()
            .allow_directory(&output_dir, false)
            .map_err(|error| format!("could not expose the output folder for playback: {error}"))?;

        let temporary = cache_audio_path();
        decode_to_wav(&input_path, &temporary, 44_100, 2)?;
        let input = match read_wav(&temporary) {
            Ok(input) => input,
            Err(error) => {
                let _ = std::fs::remove_file(&temporary);
                return Err(error.to_string());
            }
        };
        let _ = std::fs::remove_file(&temporary);

        let mut model = BsRoformerModel::load(Path::new(&model_path), threads)
            .map_err(|error| error.to_string())?;
        let options = MusicSeparationOptions::default();
        let output_paths = [
            output_dir.join("drums.wav"),
            output_dir.join("bass.wav"),
            output_dir.join("other.wav"),
            output_dir.join("vocals.wav"),
        ];
        let mut last_percent = -1i32;
        let peaks = model
            .separate_to_files(
                &input,
                &options,
                [
                    output_paths[0].as_path(),
                    output_paths[1].as_path(),
                    output_paths[2].as_path(),
                    output_paths[3].as_path(),
                ],
                &mut |fraction, stage| {
                    let percent = (fraction * 100.0).round() as i32;
                    if percent != last_percent {
                        last_percent = percent;
                        let _ = app.emit(
                            "music-separation-progress",
                            serde_json::json!({ "fraction": fraction, "stage": stage }),
                        );
                    }
                },
            )
            .map_err(|error| error.to_string())?;

        let labels = ["Drums", "Bass", "Other", "Vocals"];
        let mut files = Vec::with_capacity(4);
        for (index, (label, path)) in labels.into_iter().zip(output_paths.iter()).enumerate() {
            files.push(MusicStemFile {
                label: label.to_string(),
                path: path.display().to_string(),
                peak: peaks[index],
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

fn cache_audio_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("Timbre")
        .join("cache")
        .join("audio")
}

fn cache_audio_path() -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    cache_audio_dir().join(format!("decoded-{nanos}.wav"))
}

#[tauri::command]
async fn prepare_audio(path: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let cache_dir = cache_audio_dir();
        let output = cache_audio_path();
        if let Some(parent) = output.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        let temporary = output.with_extension("tmp.wav");
        if let Err(error) = decode_to_wav(&path, &temporary, 48_000, 2) {
            let _ = std::fs::remove_file(&temporary);
            return Err(error);
        }
        if let Err(error) = std::fs::rename(&temporary, &output) {
            let _ = std::fs::remove_file(&temporary);
            return Err(format!("could not finalize decoded audio: {error}"));
        }
        let _ = prune_audio_cache(&cache_dir, Some(&output), MAX_DECODED_AUDIO_FILES);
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
        let mut inputs = Vec::new();
        for stem in stems {
            if stem.mute {
                continue;
            }
            let audio = timbre_engine::wav::read_wav(Path::new(&stem.path))
                .map_err(|error| error.to_string())?;
            inputs.push(MixInput {
                audio,
                gain_db: stem.gain_db,
                pan: stem.pan,
                offset_ms: stem.offset_ms,
            });
        }

        if inputs.is_empty() {
            return Err("add at least one audible stem".to_string());
        }

        let mixed = timbre_engine::mix::render_mix(&inputs, master_gain_db)
            .map_err(|error| error.to_string())?;
        if let Some(parent) = Path::new(&output_path).parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        write_pcm16(Path::new(&output_path), &mixed, 1.0)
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
    options: EditOptions,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let audio = timbre_engine::wav::read_wav(Path::new(&source_path))
            .map_err(|error| error.to_string())?;
        let edited = render_edit(&audio, &options)
            .map_err(|error| error.to_string())?;
        if let Some(parent) = Path::new(&output_path).parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        write_pcm16(Path::new(&output_path), &edited, 1.0)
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
) -> Result<timbre_asr::Transcript, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let settings = TimbreSettings::load().unwrap_or_default();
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
        let decoded = match timbre_engine::wav::read_wav(&temporary) {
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
        let model = match timbre_asr::TranscribeModel::load(Path::new(&model_path), threads) {
            Ok(model) => model,
            Err(error) => {
                emit_transcription_progress(&app, 0.05, STAGE_FAILED);
                return Err(error.to_string());
            }
        };

        emit_transcription_progress(&app, 0.15, STAGE_TRANSCRIBING);
        let options = timbre_asr::TranscribeOptions {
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
fn open_path(state: State<'_, Arc<AppState>>, path: String) -> Result<(), String> {
    let target = PathBuf::from(&path);
    if !target.is_absolute() {
        return Err("the path to open must be absolute".to_string());
    }
    let approved = state.approved_output_dirs();
    if !is_allowed_open_path(&target, &approved, &app_data_root()) {
        return Err(
            "refusing to open a path outside Timbre output folders or folders chosen in Settings"
                .to_string(),
        );
    }
    let target = std::fs::canonicalize(&target).map_err(|error| error.to_string())?;
    open::that(target).map_err(|error| error.to_string())
}

#[tauri::command]
fn remove_model(id: String) -> Result<(), String> {
    let store = ModelStore::default_store().map_err(|error| error.to_string())?;
    store.remove(&id).map_err(|error| error.to_string())
}

#[tauri::command]
fn open_download_page(url: String) -> Result<(), String> {
    let url = validate_external_url(&url)?;
    open::that(url).map_err(|error| error.to_string())
}

fn main() {
    setup_asset_media_plugin();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(Arc::new(AppState::default()))
        .setup(|app| {
            if let Ok(settings) = TimbreSettings::load() {
                if let Some(output_dir) = settings.output_dir.as_deref() {
                    if let Ok(canonical) = std::fs::canonicalize(output_dir) {
                        if canonical.is_dir() {
                            app.state::<Arc<AppState>>().approve_output_dir(canonical);
                        }
                    }
                }
            }
            let _ = prune_audio_cache(&cache_audio_dir(), None, MAX_DECODED_AUDIO_FILES);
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
            app_version,
            save_settings,
            pick_output_folder,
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
        .expect("error while running Timbre");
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
            std::env::temp_dir().join(format!("timbre-{name}-{}-{nanos}", std::process::id()));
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
    fn output_root_validation_requires_picker_approval_or_app_storage() {
        let dir = scratch_dir("output-root");
        let canonical = std::fs::canonicalize(&dir).unwrap();
        let mut approved = HashSet::new();

        let error = validate_output_root(dir.to_str().unwrap(), &approved).unwrap_err();
        assert!(error.contains("folder picker"), "{error}");
        assert!(validate_output_root("relative/output", &approved).is_err());

        approved.insert(canonical.clone());
        assert_eq!(
            validate_output_root(dir.to_str().unwrap(), &approved).unwrap(),
            canonical
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn open_path_only_allows_timbre_outputs_and_approved_folders() {
        let data_root = scratch_dir("open-data");
        let separation = data_root.join("separations").join("run-1");
        let models = data_root.join("models");
        std::fs::create_dir_all(&separation).unwrap();
        std::fs::create_dir_all(&models).unwrap();

        let external = scratch_dir("open-external");
        let external_run = external.join("run-1");
        std::fs::create_dir_all(&external_run).unwrap();
        let mut approved = HashSet::new();

        assert!(is_allowed_open_path(&separation, &approved, &data_root));
        assert!(!is_allowed_open_path(&models, &approved, &data_root));
        assert!(!is_allowed_open_path(&external_run, &approved, &data_root));
        assert!(!is_allowed_open_path(Path::new("relative"), &approved, &data_root));
        assert!(!is_allowed_open_path(
            &data_root.join("missing"),
            &approved,
            &data_root
        ));

        approved.insert(std::fs::canonicalize(&external).unwrap());
        assert!(is_allowed_open_path(&external_run, &approved, &data_root));

        let _ = std::fs::remove_dir_all(&data_root);
        let _ = std::fs::remove_dir_all(&external);
    }

    #[test]
    fn external_links_require_absolute_http_or_https_urls() {
        assert_eq!(
            validate_external_url("https://huggingface.co/example/model").unwrap(),
            "https://huggingface.co/example/model"
        );
        assert!(validate_external_url("http://example.test/page").is_ok());
        for rejected in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "example.test/page",
            "https://user:secret@example.test/",
        ] {
            assert!(
                validate_external_url(rejected).is_err(),
                "`{rejected}` should be rejected"
            );
        }
    }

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
    fn update_download_path_uses_a_safe_version_and_file_name() {
        let root = scratch_dir("update-path");
        let path = update_download_path(
            "0.2.0",
            "https://example.test/releases/download/v0.2.0/Timbre-0.2.0.AppImage?token=abc",
            Some(root.clone()),
        )
        .expect("the path should be accepted");

        assert_eq!(
            path,
            root.join("updates")
                .join("0.2.0")
                .join("Timbre-0.2.0.AppImage")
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
        assert_eq!(update_file_name("https://example.test/"), "Timbre-update");
        assert_eq!(
            update_file_name("https://example.test/assets/Timbre.deb"),
            "Timbre.deb"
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

    #[test]
    fn app_version_returns_the_package_version() {
        assert_eq!(app_version(), env!("CARGO_PKG_VERSION"));
        assert!(!app_version().is_empty());
    }
}
