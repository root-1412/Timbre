use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use serde::Serialize;
use timbre_core::catalog::{ModelCatalog, Task};
use timbre_core::hardware::HardwareProfile;
use timbre_core::modelstore::{InstalledModel, ModelStore};
use timbre_core::recommend::{Recommendation, Recommender};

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
    approved_output_dirs: Mutex<HashSet<PathBuf>>,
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

    pub(crate) fn dashboard(&self) -> Result<DashboardPayload, String> {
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
