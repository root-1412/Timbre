use std::sync::Arc;

use tauri::State;
use tauri_plugin_dialog::DialogExt;
use timbre_core::catalog::recommend::Recommender;
use timbre_core::catalog::{ModelCatalog, Task};
use timbre_core::hardware::HardwareProfile;
use timbre_core::store::settings::TimbreSettings;

use crate::paths::validate_output_root;
use crate::state::{AppState, TaskRecommendations};

#[tauri::command]
pub(crate) async fn get_dashboard(
    state: State<'_, Arc<AppState>>,
) -> Result<crate::state::DashboardPayload, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.dashboard())
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) async fn probe_hardware(
    state: State<'_, Arc<AppState>>,
) -> Result<HardwareProfile, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.hardware())
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) fn get_catalog(state: State<'_, Arc<AppState>>) -> Result<ModelCatalog, String> {
    state.catalog()
}

#[tauri::command]
pub(crate) fn recommend_models(
    task: Option<String>,
    state: State<'_, Arc<AppState>>,
) -> Result<Vec<TaskRecommendations>, String> {
    let catalog = state.catalog()?;
    let hardware = state.hardware();

    let tasks = match task {
        Some(value) => {
            let task = value.parse::<Task>().map_err(|error| error.to_string())?;
            if !task.is_actionable() {
                return Err(format!(
                    "task `{}` is not available in this build",
                    task.slug()
                ));
            }
            vec![task]
        }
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
pub(crate) async fn get_settings() -> TimbreSettings {
    tauri::async_runtime::spawn_blocking(|| TimbreSettings::load().unwrap_or_default())
        .await
        .unwrap_or_default()
}

#[tauri::command]
pub(crate) fn app_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

#[tauri::command]
pub(crate) async fn save_settings(
    mut settings: TimbreSettings,
    state: State<'_, Arc<AppState>>,
) -> Result<(), String> {
    let approved = state.approved_output_dirs();
    tauri::async_runtime::spawn_blocking(move || {
        if settings
            .output_dir
            .as_deref()
            .is_some_and(|value| value.trim().is_empty())
        {
            settings.output_dir = None;
        }
        if let Some(output_dir) = settings.output_dir.as_deref() {
            validate_output_root(output_dir, &approved)?;
        }
        settings.save().map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) async fn pick_output_folder(
    app: tauri::AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<Option<String>, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || {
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
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) fn restart_app(app: tauri::AppHandle) {
    app.restart();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_version_returns_the_package_version() {
        assert_eq!(app_version(), env!("CARGO_PKG_VERSION"));
        assert!(!app_version().is_empty());
    }
}
