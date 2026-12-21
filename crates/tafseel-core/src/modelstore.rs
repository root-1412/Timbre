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
    #[error("`{0}` is not a safe model path component")]
    InvalidPath(String),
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
        if !path.exists() {
            return Err(ModelStoreError::Io(io::Error::new(
                io::ErrorKind::NotFound,
                format!("model path `{}` does not exist", path.display()),
            )));
        }

        if path.is_file() {
            return Ok(vec![Self::identify(path, entry)?]);
        }

        let mut matched = Vec::new();
        let mut missing = Vec::new();
        for file in &entry.files {
            validate_path_component(&file.name)?;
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
            } else {
                missing.push(file.name.clone());
            }
        }
        if !missing.is_empty() {
            return Err(ModelStoreError::MissingFiles {
                model: entry.id.clone(),
                count: missing.len(),
                files: missing.join(", "),
            });
        }
        Ok(matched)
    }

    /// Verify and copy a model into the app-owned store.
    pub fn import(
        &self,
        path: &Path,
        entry: &ModelEntry,
    ) -> Result<InstalledModel, ModelStoreError> {
        validate_path_component(&entry.id)?;
        for file in &entry.files {
            validate_path_component(&file.name)?;
        }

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

        let models_dir = self.models_dir();
        let destination = models_dir.join(&entry.id);
        let nanos = unix_nanos();
        let staging = models_dir.join(format!(
            ".staging-{}-{}-{}",
            entry.id,
            nanos,
            std::process::id()
        ));

        let staged = (|| -> Result<Vec<InstalledFile>, ModelStoreError> {
            fs::create_dir_all(&staging)?;
            let mut installed_files = Vec::new();
            for file in &matched {
                let source = if path.is_file() {
                    path.to_path_buf()
                } else {
                    path.join(&file.name)
                };
                let temporary = staging.join(&file.name);
                copy_and_verify(&source, &temporary, &file.sha256).map_err(
                    |error| match error {
                        ModelStoreError::HashMismatch {
                            file,
                            expected,
                            actual,
                            ..
                        } => ModelStoreError::HashMismatch {
                            file,
                            model: entry.id.clone(),
                            expected,
                            actual,
                        },
                        other => other,
                    },
                )?;
                installed_files.push(InstalledFile {
                    name: file.name.clone(),
                    path: destination.join(&file.name),
                    sha256: file.sha256.clone(),
                });
            }
            Ok(installed_files)
        })();
        let installed_files = match staged {
            Ok(files) => files,
            Err(error) => {
                let _ = fs::remove_dir_all(&staging);
                return Err(error);
            }
        };

        let installed = InstalledModel {
            id: entry.id.clone(),
            name: entry.name.clone(),
            version: entry.version.clone(),
            task: entry.task,
            engine: entry.engine,
            files: installed_files,
            installed_at_unix: unix_now(),
        };

        let mut index = match self.load_index() {
            Ok(index) => index,
            Err(error) => {
                let _ = fs::remove_dir_all(&staging);
                return Err(error);
            }
        };
        index.schema_version = 1;
        index.models.retain(|model| model.id != installed.id);
        index.models.push(installed.clone());

        let backup = models_dir.join(format!(".previous-{}-{}", entry.id, nanos));
        let had_existing = destination.exists();
        if had_existing {
            match fs::rename(&destination, &backup) {
                Ok(()) => {}
                Err(error) => {
                    let _ = fs::remove_dir_all(&staging);
                    return Err(error.into());
                }
            }
        }

        if let Err(error) = fs::rename(&staging, &destination) {
            let _ = fs::remove_dir_all(&staging);
            if had_existing {
                let _ = fs::rename(&backup, &destination);
            }
            return Err(error.into());
        }

        if let Err(error) = self.save_index(&index) {
            let _ = fs::remove_dir_all(&destination);
            if had_existing {
                let _ = fs::rename(&backup, &destination);
            }
            let _ = fs::remove_dir_all(&staging);
            return Err(error);
        }

        if had_existing {
            let _ = fs::remove_dir_all(&backup);
        }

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
        validate_path_component(id)?;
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

fn validate_path_component(value: &str) -> Result<(), ModelStoreError> {
    let mut components = Path::new(value).components();
    let single_normal = match components.next() {
        Some(std::path::Component::Normal(part)) => part == std::ffi::OsStr::new(value),
        _ => false,
    };
    let has_separator = value.contains('/') || value.contains('\\') || value.contains('\0');
    if !single_normal || components.next().is_some() || has_separator {
        return Err(ModelStoreError::InvalidPath(value.to_string()));
    }
    Ok(())
}

fn copy_and_verify(
    source: &Path,
    destination: &Path,
    expected_sha256: &str,
) -> Result<(), ModelStoreError> {
    if let Err(error) = fs::copy(source, destination) {
        let _ = fs::remove_file(destination);
        return Err(error.into());
    }
    let actual = match ModelStore::sha256_file(destination) {
        Ok(actual) => actual,
        Err(error) => {
            let _ = fs::remove_file(destination);
            return Err(error);
        }
    };
    if !actual.eq_ignore_ascii_case(expected_sha256) {
        let _ = fs::remove_file(destination);
        return Err(ModelStoreError::HashMismatch {
            file: destination
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default()
                .to_string(),
            model: String::new(),
            expected: expected_sha256.to_string(),
            actual,
        });
    }
    Ok(())
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn unix_nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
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

    fn entry_with_files(id: &str, files: &[(&str, &[u8])]) -> ModelEntry {
        let mut entry = fake_model(String::new(), &[]);
        entry.id = id.into();
        entry.files = files
            .iter()
            .map(|(name, bytes)| ModelFile {
                name: (*name).into(),
                url: String::new(),
                sha256: sha256(bytes),
                size_bytes: bytes.len() as u64,
            })
            .collect();
        entry
    }

    fn leftover_store_entries(store: &ModelStore) -> Vec<String> {
        let models_dir = store.models_dir();
        if !models_dir.exists() {
            return Vec::new();
        }
        fs::read_dir(models_dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with(".staging-") || name.starts_with(".previous-"))
            .collect()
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

    #[test]
    fn verify_missing_folder_is_an_error() {
        let directory = tempfile::tempdir().unwrap();
        let bytes = b"model bytes";
        let entry = fake_model(sha256(bytes), bytes);
        let missing = directory.path().join("missing-folder");

        let error = ModelStore::verify(&missing, &entry).unwrap_err();
        match error {
            ModelStoreError::Io(error) => assert_eq!(error.kind(), io::ErrorKind::NotFound),
            other => panic!("expected I/O NotFound error, got {other}"),
        }
    }

    #[test]
    fn verify_folder_requires_all_files() {
        let directory = tempfile::tempdir().unwrap();
        let first = b"first";
        let second = b"second";
        let entry = entry_with_files("folder-model", &[("a.bin", first), ("b.bin", second)]);

        let folder = directory.path().join("model-folder");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("a.bin"), first).unwrap();

        let error = ModelStore::verify(&folder, &entry).unwrap_err();
        match error {
            ModelStoreError::MissingFiles {
                model,
                count,
                files,
            } => {
                assert_eq!(model, "folder-model");
                assert_eq!(count, 1);
                assert_eq!(files, "b.bin");
            }
            other => panic!("expected MissingFiles, got {other}"),
        }

        fs::write(folder.join("b.bin"), second).unwrap();
        let matched = ModelStore::verify(&folder, &entry).unwrap();
        assert_eq!(matched.len(), 2);
    }

    #[test]
    fn reimport_failure_preserves_old_install() {
        let directory = tempfile::tempdir().unwrap();
        let store = ModelStore::open(directory.path().join("store"));
        let source = directory.path().join("model.bin");

        let v1_bytes = b"version one";
        let v1 = entry_with_files("test-model", &[("model.bin", v1_bytes)]);
        fs::write(&source, v1_bytes).unwrap();
        let installed = store.import(&source, &v1).unwrap();

        let v2 = {
            let mut entry = entry_with_files("test-model", &[("model.bin", b"version two")]);
            entry.version = "2.0.0".into();
            entry
        };
        fs::write(&source, b"not version two").unwrap();
        let error = store.import(&source, &v2).unwrap_err();
        assert!(matches!(error, ModelStoreError::HashMismatch { .. }));

        let models = store.list().unwrap();
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].version, "1.0.0");
        assert_eq!(fs::read(&installed.files[0].path).unwrap(), v1_bytes);
        let leftovers = leftover_store_entries(&store);
        assert!(leftovers.is_empty(), "leftover entries: {leftovers:?}");
    }

    #[test]
    fn reimport_replaces_stale_files() {
        let directory = tempfile::tempdir().unwrap();
        let store = ModelStore::open(directory.path().join("store"));
        let source = directory.path().join("model.bin");

        let v1 = entry_with_files("swap-model", &[("a.bin", b"old")]);
        fs::write(&source, b"old").unwrap();
        store.import(&source, &v1).unwrap();

        let v2 = entry_with_files("swap-model", &[("b.bin", b"new")]);
        fs::write(&source, b"new").unwrap();
        let installed = store.import(&source, &v2).unwrap();

        let model_dir = store.models_dir().join("swap-model");
        assert!(!model_dir.join("a.bin").exists());
        assert_eq!(fs::read(model_dir.join("b.bin")).unwrap(), b"new");
        assert_eq!(installed.files.len(), 1);
        assert_eq!(installed.files[0].name, "b.bin");
        assert_eq!(installed.files[0].path, model_dir.join("b.bin"));

        let models = store.list().unwrap();
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].files.len(), 1);
        assert_eq!(models[0].files[0].name, "b.bin");
        assert_eq!(models[0].files[0].sha256, sha256(b"new"));
        let leftovers = leftover_store_entries(&store);
        assert!(leftovers.is_empty(), "leftover entries: {leftovers:?}");
    }

    #[test]
    fn reimport_save_failure_restores_old_install() {
        let directory = tempfile::tempdir().unwrap();
        let store = ModelStore::open(directory.path().join("store"));
        let source = directory.path().join("model.bin");

        let v1 = entry_with_files("rollback-model", &[("model.bin", b"version one")]);
        fs::write(&source, b"version one").unwrap();
        let installed = store.import(&source, &v1).unwrap();

        let blocker = store.root().join(".installed.json.tmp");
        fs::create_dir(&blocker).unwrap();

        let v2 = {
            let mut entry = entry_with_files("rollback-model", &[("model.bin", b"version two")]);
            entry.version = "2.0.0".into();
            entry
        };
        fs::write(&source, b"version two").unwrap();
        let error = store.import(&source, &v2).unwrap_err();
        assert!(matches!(error, ModelStoreError::Io(_)));

        let models = store.list().unwrap();
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].version, "1.0.0");
        assert_eq!(fs::read(&installed.files[0].path).unwrap(), b"version one");
        let leftovers = leftover_store_entries(&store);
        assert!(leftovers.is_empty(), "leftover entries: {leftovers:?}");
    }

    #[test]
    fn copy_and_verify_rejects_mismatched_source_and_removes_temp() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source.bin");
        fs::write(&source, b"actual").unwrap();
        let staging = directory.path().join("staging");
        fs::create_dir(&staging).unwrap();
        let destination = staging.join("model.bin.tmp");

        let error = copy_and_verify(&source, &destination, &sha256(b"expected")).unwrap_err();
        match error {
            ModelStoreError::HashMismatch {
                expected, actual, ..
            } => {
                assert_eq!(expected, sha256(b"expected"));
                assert_eq!(actual, sha256(b"actual"));
            }
            other => panic!("expected HashMismatch, got {other}"),
        }
        assert!(!destination.exists());
        assert_eq!(fs::read_dir(&staging).unwrap().count(), 0);

        copy_and_verify(&source, &destination, &sha256(b"actual")).unwrap();
        assert_eq!(fs::read(&destination).unwrap(), b"actual");
    }

    #[test]
    fn import_rejects_unsafe_id_and_file_name() {
        let directory = tempfile::tempdir().unwrap();
        let store = ModelStore::open(directory.path().join("store"));
        let source = directory.path().join("model.bin");
        let bytes = b"model bytes";
        fs::write(&source, bytes).unwrap();
        let bad_parts = ["../escape", "a/b", ".", "..", "a\\b"];

        for bad in bad_parts {
            let entry = entry_with_files(bad, &[("model.bin", bytes.as_slice())]);
            let error = store.import(&source, &entry).unwrap_err();
            assert!(
                matches!(error, ModelStoreError::InvalidPath(ref value) if value == bad),
                "id {bad:?} got {error}"
            );
        }
        assert!(!store.root().join("escape").exists());
        assert!(!directory.path().join("escape").exists());
        assert!(!store.models_dir().join("a").exists());
        assert!(!store.root().join("model.bin").exists());
        assert!(!store.models_dir().join("model.bin").exists());

        for bad in bad_parts {
            let entry = entry_with_files("safe-model", &[(bad, bytes.as_slice())]);
            let error = store.import(&source, &entry).unwrap_err();
            assert!(
                matches!(error, ModelStoreError::InvalidPath(ref value) if value == bad),
                "file {bad:?} got {error}"
            );
            assert!(!store.models_dir().join("safe-model").exists());
        }
        assert!(!store.root().join("escape").exists());
        assert!(!directory.path().join("escape").exists());
        assert!(!store.models_dir().join("a").exists());
    }

    #[test]
    fn remove_rejects_unsafe_id() {
        let directory = tempfile::tempdir().unwrap();
        let store = ModelStore::open(directory.path().join("store"));
        let bad_parts = ["../escape", "a/b", ".", "..", "a\\b"];

        for bad in bad_parts {
            let error = store.remove(bad).unwrap_err();
            assert!(
                matches!(error, ModelStoreError::InvalidPath(ref value) if value == bad),
                "id {bad:?} got {error}"
            );
        }
        assert!(!directory.path().join("escape").exists());
    }
}
