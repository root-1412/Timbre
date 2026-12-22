use std::path::{Path, PathBuf};
use std::sync::Arc;

use tauri::State;
use timbre_core::catalog::{ModelCatalog, ModelEntry, ModelFile};
use timbre_core::store::modelstore::{InstalledModel, ModelStore};

use crate::state::AppState;

fn catalog_entry<'a>(catalog: &'a ModelCatalog, model_id: &str) -> Result<&'a ModelEntry, String> {
    catalog
        .find(model_id)
        .ok_or_else(|| format!("unknown model `{model_id}`"))
}

fn verify_with_catalog(
    catalog: &ModelCatalog,
    model_id: &str,
    path: &Path,
) -> Result<Vec<ModelFile>, String> {
    let entry = catalog_entry(catalog, model_id)?;
    ModelStore::verify(path, entry).map_err(|error| error.to_string())
}

fn import_into_store(
    catalog: &ModelCatalog,
    store: &ModelStore,
    model_id: &str,
    path: &Path,
) -> Result<InstalledModel, String> {
    let entry = catalog_entry(catalog, model_id)?;
    store.import(path, entry).map_err(|error| error.to_string())
}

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
        verify_with_catalog(&catalog, &model_id, &PathBuf::from(path))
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
        let store = state.model_store()?;
        import_into_store(&catalog, &store, &model_id, &PathBuf::from(path))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::scratch_dir;
    use timbre_core::catalog::{Engine, Requirements, Task};
    use timbre_core::store::hash::sha256_file;
    use timbre_core::store::modelstore::ModelStore;

    fn model_catalog(path: &Path) -> ModelCatalog {
        let bytes = std::fs::read(path).unwrap();
        let sha256 = sha256_file(path).unwrap();
        ModelCatalog {
            schema_version: 1,
            updated_at: String::new(),
            models: vec![ModelEntry {
                id: "test-model".into(),
                name: "Test Model".into(),
                version: "1.0.0".into(),
                task: Task::CleanMedia,
                engine: Engine::Onnx,
                available: true,
                description: String::new(),
                homepage: String::new(),
                download_page: String::new(),
                license: "MIT".into(),
                files: vec![ModelFile {
                    name: "test-model.onnx".into(),
                    url: String::new(),
                    sha256,
                    size_bytes: bytes.len() as u64,
                }],
                requirements: Requirements {
                    platforms: vec![],
                    min_ram_mb: 0,
                    recommended_ram_mb: 0,
                    min_free_disk_mb: 0,
                    cpu_features: vec![],
                    estimated_rtf: 0.0,
                    stems: vec![],
                },
                quality: 3,
                speed: 3,
                tags: vec![],
            }],
        }
    }

    #[test]
    fn verify_and_import_resolve_models_through_the_catalog() {
        let directory = scratch_dir("model-commands");
        let source = directory.join("test-model.onnx");
        std::fs::write(&source, b"model weights").unwrap();
        let catalog = model_catalog(&source);
        let store = ModelStore::open(directory.join("store"));

        let matched = verify_with_catalog(&catalog, "test-model", &source).unwrap();
        assert_eq!(matched.len(), 1);
        assert_eq!(matched[0].name, "test-model.onnx");

        let installed = import_into_store(&catalog, &store, "test-model", &source).unwrap();
        assert_eq!(installed.id, "test-model");
        assert_eq!(store.list().unwrap().len(), 1);
        store.remove("test-model").unwrap();
        assert!(store.list().unwrap().is_empty());

        let unknown = verify_with_catalog(&catalog, "missing", &source).unwrap_err();
        assert!(unknown.contains("unknown model"), "{unknown}");
        let tampered = directory.join("tampered.onnx");
        std::fs::write(&tampered, b"wrong weights").unwrap();
        let mismatch = verify_with_catalog(&catalog, "test-model", &tampered).unwrap_err();
        assert!(mismatch.contains("does not match model"), "{mismatch}");

        let _ = std::fs::remove_dir_all(&directory);
    }
}
