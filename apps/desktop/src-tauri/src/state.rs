use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use serde::Serialize;
use timbre_core::catalog::recommend::{Recommendation, Recommender};
use timbre_core::catalog::{ModelCatalog, ModelEntry, Task};
use timbre_core::hardware::HardwareProfile;
use timbre_core::store::modelstore::{InstalledModel, ModelStore};

#[derive(Serialize)]
pub(crate) struct TaskRecommendations {
    pub(crate) task: Task,
    pub(crate) recommendations: Vec<Recommendation>,
}

#[derive(Serialize)]
pub(crate) struct DashboardPayload {
    hardware: HardwareProfile,
    catalog: ModelCatalog,
    tasks: Vec<TaskRecommendations>,
    installed: Vec<InstalledModel>,
}

#[derive(Default)]
pub(crate) struct AppState {
    catalog: OnceLock<Result<ModelCatalog, String>>,
    model_store: OnceLock<Result<ModelStore, String>>,
    approved_output_dirs: Mutex<HashSet<PathBuf>>,
    approved_output_files: Mutex<HashSet<PathBuf>>,
}

impl AppState {
    pub(crate) fn approve_output_dir(&self, path: PathBuf) {
        self.approved_output_dirs
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(path);
    }

    pub(crate) fn approved_output_dirs(&self) -> HashSet<PathBuf> {
        self.approved_output_dirs
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

    pub(crate) fn approve_output_file(&self, path: PathBuf) {
        self.approved_output_files
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(path);
    }

    pub(crate) fn approved_output_files(&self) -> HashSet<PathBuf> {
        self.approved_output_files
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

    /// Probe on every call. The frontend throttles dashboard refreshes, and a
    /// cached profile would keep free disk and available RAM stale for the
    /// lifetime of the window.
    pub(crate) fn hardware(&self) -> HardwareProfile {
        HardwareProfile::detect()
    }

    pub(crate) fn catalog(&self) -> Result<ModelCatalog, String> {
        self.catalog
            .get_or_init(|| ModelCatalog::builtin().map_err(|error| error.to_string()))
            .clone()
    }

    pub(crate) fn model_store(&self) -> Result<ModelStore, String> {
        self.model_store
            .get_or_init(|| ModelStore::default_store().map_err(|error| error.to_string()))
            .clone()
    }

    /// Resolve an installed model to a verified store path. Run commands take a
    /// single model id so preflight and execution cannot select different files.
    pub(crate) fn installed_model(&self, model_id: &str) -> Result<(PathBuf, ModelEntry), String> {
        let catalog = self.catalog()?;
        let entry = catalog
            .find(model_id)
            .ok_or_else(|| format!("unknown model `{model_id}`"))?
            .clone();
        let store = self.model_store()?;
        let installed = store
            .get(model_id)
            .map_err(|error| error.to_string())?
            .ok_or_else(|| format!("model `{model_id}` is not installed"))?;
        let expected = entry
            .files
            .first()
            .ok_or_else(|| format!("model `{model_id}` has no model file"))?;
        let file = installed
            .files
            .iter()
            .find(|file| file.name == expected.name)
            .ok_or_else(|| format!("installed model `{model_id}` is missing {}", expected.name))?;
        let path = std::fs::canonicalize(&file.path).map_err(|error| {
            format!(
                "installed model `{model_id}` file `{}` is unavailable: {error}",
                file.path.display()
            )
        })?;
        let models_dir = std::fs::canonicalize(store.models_dir()).map_err(|error| {
            format!(
                "could not resolve the model store `{}`: {error}",
                store.models_dir().display()
            )
        })?;
        if !path.starts_with(&models_dir) {
            return Err(format!(
                "installed model `{model_id}` is outside the model store"
            ));
        }
        ModelStore::verify(&path, &entry)
            .map_err(|error| format!("model `{model_id}` failed verification: {error}"))?;
        Ok((path, entry))
    }

    pub(crate) fn dashboard(&self) -> Result<DashboardPayload, String> {
        let catalog = self.catalog()?;
        let hardware = self.hardware();
        let store = self.model_store()?;
        build_dashboard(catalog, hardware, &store)
    }
}

fn build_dashboard(
    catalog: ModelCatalog,
    hardware: HardwareProfile,
    store: &ModelStore,
) -> Result<DashboardPayload, String> {
    let tasks = catalog
        .tasks()
        .into_iter()
        .map(|task| TaskRecommendations {
            task,
            recommendations: Recommender::evaluate(&catalog, &hardware, task),
        })
        .collect();
    let installed = store.list().map_err(|error| error.to_string())?;

    Ok(DashboardPayload {
        hardware,
        catalog,
        tasks,
        installed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::scratch_dir;
    use timbre_core::hardware::CpuFeatures;

    fn deterministic_hardware() -> HardwareProfile {
        HardwareProfile {
            os: "linux".to_string(),
            arch: "x86_64".to_string(),
            cpu_brand: "test cpu".to_string(),
            physical_cores: 8,
            logical_cores: 16,
            total_ram_mb: 16_384,
            available_ram_mb: 12_288,
            free_disk_mb: Some(50_000),
            is_low_ram_device: false,
            cpu_features: CpuFeatures {
                avx2: true,
                avx512f: false,
                fma: true,
                neon: false,
            },
        }
    }

    #[test]
    fn dashboard_builds_recommendations_for_every_catalog_task() {
        let catalog = ModelCatalog::builtin().unwrap();
        let hardware = deterministic_hardware();
        let directory = scratch_dir("dashboard-state");
        let store = ModelStore::open(&directory);

        let payload = build_dashboard(catalog.clone(), hardware.clone(), &store).unwrap();

        assert_eq!(payload.hardware.os, "linux");
        assert_eq!(
            payload
                .tasks
                .iter()
                .map(|entry| entry.task)
                .collect::<Vec<_>>(),
            catalog.tasks()
        );
        assert!(payload.installed.is_empty());
        assert_eq!(payload.catalog.tasks(), catalog.tasks());

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn catalog_is_parsed_once_and_reused() {
        let state = AppState::default();
        let first = state.catalog().unwrap();
        let second = state.catalog().unwrap();
        assert_eq!(first.tasks(), second.tasks());
    }
}
