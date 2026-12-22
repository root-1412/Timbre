use std::path::PathBuf;

use timbre_core::catalog::{ModelCatalog, ModelFile};
use timbre_core::modelstore::{InstalledModel, ModelStore};

#[tauri::command]
pub(crate) fn list_installed_models() -> Result<Vec<InstalledModel>, String> {
    let store = ModelStore::default_store().map_err(|error| error.to_string())?;
    store.list().map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) async fn verify_model(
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
pub(crate) async fn import_model(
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

#[tauri::command]
pub(crate) fn remove_model(id: String) -> Result<(), String> {
    let store = ModelStore::default_store().map_err(|error| error.to_string())?;
    store.remove(&id).map_err(|error| error.to_string())
}
