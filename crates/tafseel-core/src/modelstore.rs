//! Local model store: verification, import, listing and removal.
//!
//! Models are never executed from the download folder. The user picks a file,
//! the app verifies its SHA-256 against the catalog, and only then copies it
//! into the app-owned model directory.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::catalog::{Engine, ModelEntry, ModelFile, Task};

#[derive(Debug, thiserror::Error)]
pub enum ModelStoreError {
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("could not find a per-user data directory")]
    NoDataDir,
    #[error("`{file}` does not match model `{model}` (expected {expected}, got {actual})")]
    HashMismatch {
        file: String,
        model: String,
        expected: String,
        actual: String,
    },
    #[error("`{file}` is not one of the files for model `{model}`")]
    UnknownFile { file: String, model: String },
    #[error("model `{model}` is missing {count} file(s): {files}")]
    MissingFiles {
        model: String,
        count: usize,
        files: String,
    },
    #[error("model `{0}` is not installed")]
    NotInstalled(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledFile {
    pub name: String,
    pub path: PathBuf,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledModel {
    pub id: String,
    pub name: String,
    pub version: String,
    pub task: Task,
    pub engine: Engine,
    pub files: Vec<InstalledFile>,
    pub installed_at_unix: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct InstalledIndex {
    #[serde(default)]
    schema_version: u32,
    #[serde(default)]
    models: Vec<InstalledModel>,
}

/// The app-owned directory that holds verified models.
#[derive(Debug, Clone)]
pub struct ModelStore {
    root: PathBuf,
}

impl ModelStore {
    pub fn open(root: impl Into<PathBuf>) -> Self {
        ModelStore { root: root.into() }
    }

    /// The default per-user store, e.g. `~/.local/share/Tafseel` on Linux.
    pub fn default_store() -> Result<Self, ModelStoreError> {
        let base = dirs::data_dir().ok_or(ModelStoreError::NoDataDir)?;
        Ok(ModelStore::open(base.join("Tafseel")))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn models_dir(&self) -> PathBuf {
        self.root.join("models")
    }

    fn index_path(&self) -> PathBuf {
        self.root.join("installed.json")
    }

    /// Compute the SHA-256 of a file without loading it into memory.
    pub fn sha256_file(path: &Path) -> Result<String, ModelStoreError> {
        let mut file = fs::File::open(path)?;
        let mut hasher = Sha256::new();
        let mut buffer = [0u8; 1024 * 1024];
        loop {
            let read = file.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            hasher.update(&buffer[..read]);
        }
        Ok(hex::encode(hasher.finalize()))
    }

    /// Find which catalog file (if any) matches `path`.
    pub fn identify(path: &Path, entry: &ModelEntry) -> Result<ModelFile, ModelStoreError> {
        let actual = Self::sha256_file(path)?;
        let file_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_string();

        for file in &entry.files {
            if file.sha256.eq_ignore_ascii_case(&actual) {
                return Ok(file.clone());
            }
        }

        let expected = entry
            .files
            .iter()
            .find(|file| file.name == file_name)
            .map(|file| file.sha256.clone())
            .unwrap_or_else(|| {
                entry
                    .files
                    .first()
                    .map(|f| f.sha256.clone())
                    .unwrap_or_default()
            });

        Err(ModelStoreError::HashMismatch {
            file: file_name,
            model: entry.id.clone(),
            expected,
            actual,
        })
    }

    /// Verify a downloaded file or folder against the catalog, without
    /// importing it.
    pub fn verify(path: &Path, entry: &ModelEntry) -> Result<Vec<ModelFile>, ModelStoreError> {
        if path.is_file() {
            return Ok(vec![Self::identify(path, entry)?]);
        }

        let mut matched = Vec::new();
        for file in &entry.files {
            let candidate = path.join(&file.name);
            if candidate.is_file() {
                let actual = Self::sha256_file(&candidate)?;
                if !actual.eq_ignore_ascii_case(&file.sha256) {
                    return Err(ModelStoreError::HashMismatch {
                        file: file.name.clone(),
                        model: entry.id.clone(),
                        expected: file.sha256.clone(),
                        actual,
                    });
                }
                matched.push(file.clone());
            }
        }
        Ok(matched)
    }

    /// Verify and copy a model into the app-owned store.
    pub fn import(
        &self,
        path: &Path,
        entry: &ModelEntry,
    ) -> Result<InstalledModel, ModelStoreError> {
        let matched = Self::verify(path, entry)?;
        if matched.len() != entry.files.len() {
            let missing: Vec<String> = entry
                .files
                .iter()
                .filter(|expected| !matched.iter().any(|file| file.sha256 == expected.sha256))
                .map(|file| file.name.clone())
                .collect();
            return Err(ModelStoreError::MissingFiles {
                model: entry.id.clone(),
                count: missing.len(),
                files: missing.join(", "),
            });
        }

        let destination = self.models_dir().join(&entry.id);
        fs::create_dir_all(&destination)?;

        let mut installed_files = Vec::new();
        for file in &matched {
            let source = if path.is_file() {
                path.to_path_buf()
            } else {
                path.join(&file.name)
            };
            let target = destination.join(&file.name);
            let temporary = destination.join(format!(".{}.tmp", file.name));
            fs::copy(&source, &temporary)?;
            fs::rename(&temporary, &target)?;
            installed_files.push(InstalledFile {
                name: file.name.clone(),
                path: target,
                sha256: file.sha256.clone(),
            });
        }

        let installed = InstalledModel {
            id: entry.id.clone(),
            name: entry.name.clone(),
            version: entry.version.clone(),
            task: entry.task,
            engine: entry.engine,
            files: installed_files,
            installed_at_unix: unix_now(),
        };

        let mut index = self.load_index()?;
        index.schema_version = 1;
        index.models.retain(|model| model.id != installed.id);
        index.models.push(installed.clone());
        self.save_index(&index)?;

        Ok(installed)
    }

    pub fn list(&self) -> Result<Vec<InstalledModel>, ModelStoreError> {
        Ok(self.load_index()?.models)
    }

    pub fn get(&self, id: &str) -> Result<Option<InstalledModel>, ModelStoreError> {
        Ok(self
            .load_index()?
            .models
            .into_iter()
            .find(|model| model.id == id))
    }

    pub fn remove(&self, id: &str) -> Result<(), ModelStoreError> {
        let mut index = self.load_index()?;
        if !index.models.iter().any(|model| model.id == id) {
            return Err(ModelStoreError::NotInstalled(id.to_string()));
        }
        index.models.retain(|model| model.id != id);
        self.save_index(&index)?;

        let directory = self.models_dir().join(id);
        if directory.exists() {
            fs::remove_dir_all(directory)?;
        }
        Ok(())
    }

    fn load_index(&self) -> Result<InstalledIndex, ModelStoreError> {
        let path = self.index_path();
        if !path.exists() {
            return Ok(InstalledIndex::default());
        }
        let json = fs::read_to_string(path)?;
        Ok(serde_json::from_str(&json)?)
    }

    fn save_index(&self, index: &InstalledIndex) -> Result<(), ModelStoreError> {
        fs::create_dir_all(&self.root)?;
        let json = serde_json::to_string_pretty(index)?;
        let temporary = self.root.join(".installed.json.tmp");
        fs::write(&temporary, json)?;
        fs::rename(temporary, self.index_path())?;
        Ok(())
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{ModelFile, Requirements};

    fn fake_model(sha256: String, bytes: &[u8]) -> ModelEntry {
        ModelEntry {
            id: "test-model".into(),
            name: "Test Model".into(),
            version: "1.0.0".into(),
            task: Task::Denoise,
            engine: Engine::Native,
            description: "test".into(),
            homepage: String::new(),
            download_page: String::new(),
            license: "MIT".into(),
            files: vec![ModelFile {
                name: "model.bin".into(),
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
        }
    }

    fn sha256(bytes: &[u8]) -> String {
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        hex::encode(hasher.finalize())
    }

    #[test]
    fn sha256_matches_known_vector() {
        assert_eq!(
            sha256(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn import_verify_list_and_remove() {
        let directory = tempfile::tempdir().unwrap();
        let store = ModelStore::open(directory.path());
        let bytes = b"hello model";
        let entry = fake_model(sha256(bytes), bytes);

        let source = directory.path().join("model.bin");
        fs::write(&source, bytes).unwrap();

        let installed = store.import(&source, &entry).unwrap();
        assert_eq!(installed.id, "test-model");
        assert!(installed.files[0].path.exists());
        assert_eq!(store.list().unwrap().len(), 1);
        assert!(store.get("test-model").unwrap().is_some());

        store.remove("test-model").unwrap();
        assert!(store.list().unwrap().is_empty());
        assert!(!store.models_dir().join("test-model").exists());
    }

    #[test]
    fn import_rejects_wrong_hash() {
        let directory = tempfile::tempdir().unwrap();
        let store = ModelStore::open(directory.path());
        let entry = fake_model(sha256(b"expected"), b"expected");
        let source = directory.path().join("model.bin");
        fs::write(&source, b"tampered").unwrap();

        let error = store.import(&source, &entry).unwrap_err();
        assert!(matches!(error, ModelStoreError::HashMismatch { .. }));
    }
}
