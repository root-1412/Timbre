use std::path::PathBuf;
use std::sync::Arc;

use tauri::State;
use timbre_core::catalog::ModelFile;
use timbre_core::modelstore::{InstalledModel, ModelStore};

use crate::state::AppState;

#[tauri::command]
pub(crate) async fn list_installed_models(
    state: State<'_, Arc<AppState>>,
) -> Result<Vec<InstalledModel>, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || {
        let store = state.model_store()?;
        store.list().map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) async fn verify_model(
    state: State<'_, Arc<AppState>>,
    path: String,
    model_id: String,
) -> Result<Vec<ModelFile>, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || {
        let catalog = state.catalog()?;
        let entry = catalog
            .find(&model_id)
            .ok_or_else(|| format!("unknown model `{model_id}`"))?;
        ModelStore::verify(&PathBuf::from(path), entry).map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) async fn import_model(
    state: State<'_, Arc<AppState>>,
    path: String,
    model_id: String,
) -> Result<InstalledModel, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || {
        let catalog = state.catalog()?;
        let entry = catalog
            .find(&model_id)
            .ok_or_else(|| format!("unknown model `{model_id}`"))?;
        let store = state.model_store()?;
        store
            .import(&PathBuf::from(path), entry)
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) async fn remove_model(
    state: State<'_, Arc<AppState>>,
    id: String,
) -> Result<(), String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || {
        let store = state.model_store()?;
        store.remove(&id).map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}
