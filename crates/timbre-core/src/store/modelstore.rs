//! Local model store: verification, import, listing and removal.
//!
//! Models are never executed from the download folder. The user picks a file,
//! the app verifies its SHA-256 against the catalog, and only then copies it
//! into the app-owned model directory.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::catalog::{Engine, ModelEntry, ModelFile, Task};

const INSTALLED_INDEX_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, thiserror::Error)]
pub enum ModelStoreError {
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("could not find a per-user data directory")]
    NoDataDir,
    #[error("could not read model index `{path}`: {source}")]
    IndexRead {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("could not parse model index `{path}`: {source}")]
    IndexParse {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error("could not serialize model index `{path}`: {source}")]
    IndexSerialize {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error("could not write model index `{path}`: {source}")]
    IndexWrite {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("model index schema version {found} is newer than supported ({supported})")]
    UnsupportedSchema { found: u32, supported: u32 },
    #[error("could not {operation} `{path}`: {source}")]
    PathIo {
        operation: &'static str,
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("could not copy `{from}` to `{to}`: {source}")]
    Copy {
        from: PathBuf,
        to: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("`{file}` does not match model `{model}` (expected {expected}, got {actual})")]
    HashMismatch {
        file: String,
        model: String,
        expected: String,
        actual: String,
    },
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
    #[error("{original}; rollback failed: {rollback}")]
    RollbackFailed {
        original: Box<ModelStoreError>,
        rollback: String,
    },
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

/// On-disk model record used to skip installs from retired engines.
#[derive(Debug, Deserialize)]
struct StoredInstalledIndex {
    #[serde(default)]
    schema_version: u32,
    #[serde(default)]
    models: Vec<StoredInstalledModel>,
}

#[derive(Debug, Deserialize)]
struct StoredInstalledModel {
    id: String,
    name: String,
    version: String,
    task: Task,
    #[serde(deserialize_with = "deserialize_optional_engine")]
    engine: Option<Engine>,
    files: Vec<InstalledFile>,
    installed_at_unix: u64,
}

fn deserialize_optional_engine<'de, D>(deserializer: D) -> Result<Option<Engine>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = String::deserialize(deserializer)?;
    Ok(raw.parse::<Engine>().ok())
}

impl StoredInstalledModel {
    fn into_installed(self) -> Option<InstalledModel> {
        let engine = self.engine?;
        Some(InstalledModel {
            id: self.id,
            name: self.name,
            version: self.version,
            task: self.task,
            engine,
            files: self.files,
            installed_at_unix: self.installed_at_unix,
        })
    }
}

fn path_io(operation: &'static str, path: &Path, source: io::Error) -> ModelStoreError {
    ModelStoreError::PathIo {
        operation,
        path: path.to_path_buf(),
        source,
    }
}

fn hash_file(path: &Path) -> Result<String, ModelStoreError> {
    crate::store::hash::sha256_file(path).map_err(|source| path_io("hash", path, source))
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

    /// The default per-user store, e.g. `~/.local/share/Timbre` on Linux.
    ///
    /// # Errors
    /// Returns [`ModelStoreError::NoDataDir`] when no per-user data directory
    /// can be resolved.
    pub fn default_store() -> Result<Self, ModelStoreError> {
        let base = crate::store::paths::app_data_root().ok_or(ModelStoreError::NoDataDir)?;
        Ok(ModelStore::open(base))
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

    /// Find which catalog file (if any) matches `path`.
    ///
    /// # Errors
    /// Returns [`ModelStoreError::PathIo`] when `path` cannot be hashed and
    /// [`ModelStoreError::HashMismatch`] when the digest matches no catalog
    /// file for `entry`.
    pub fn identify(path: &Path, entry: &ModelEntry) -> Result<ModelFile, ModelStoreError> {
        let actual = hash_file(path)?;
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
    ///
    /// # Errors
    /// Returns [`ModelStoreError::Io`] when `path` does not exist,
    /// [`ModelStoreError::InvalidPath`] for unsafe catalog file names,
    /// [`ModelStoreError::HashMismatch`] for a wrong digest,
    /// [`ModelStoreError::MissingFiles`] for an incomplete folder, and
    /// [`ModelStoreError::PathIo`] when a file cannot be hashed.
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
                let actual = hash_file(&candidate)?;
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
    ///
    /// # Errors
    /// Returns any verification error from [`ModelStore::verify`],
    /// [`ModelStoreError::InvalidPath`] for an unsafe model or file name,
    /// [`ModelStoreError::MissingFiles`] when no source files matched, and
    /// [`ModelStoreError::IndexRead`], [`ModelStoreError::IndexParse`],
    /// [`ModelStoreError::IndexSerialize`], [`ModelStoreError::IndexWrite`],
    /// [`ModelStoreError::PathIo`], or [`ModelStoreError::Copy`] when staging
    /// or persisting the model fails. Rollback cleanup failures are preserved
    /// in [`ModelStoreError::RollbackFailed`].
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
        let backup = models_dir.join(format!(".previous-{}-{}", entry.id, nanos));
        let mut transaction = ImportRollback::new(staging, destination.clone(), backup);

        let prepared = (|| -> Result<(InstalledModel, InstalledIndex), ModelStoreError> {
            let installed_files = stage_model_files(
                path,
                &matched,
                &transaction.staging,
                &transaction.destination,
                &entry.id,
            )?;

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
            index.schema_version = INSTALLED_INDEX_SCHEMA_VERSION;
            index.models.retain(|model| model.id != installed.id);
            index.models.push(installed.clone());

            transaction.backup_existing()?;
            Ok((installed, index))
        })();

        let (installed, index) = match prepared {
            Ok(prepared) => prepared,
            Err(error) => {
                let rollback = transaction.rollback();
                return Err(combine_rollback_error(error, rollback));
            }
        };
        if let Err(error) = transaction.commit_staging() {
            let rollback = transaction.rollback();
            return Err(combine_rollback_error(error, rollback));
        }
        if let Err(error) = self.save_index(&index) {
            let rollback = transaction.rollback();
            return Err(combine_rollback_error(error, rollback));
        }
        transaction.finish();

        Ok(installed)
    }

    /// List every model recorded in the installed index.
    ///
    /// # Errors
    /// Returns [`ModelStoreError::IndexRead`], [`ModelStoreError::IndexParse`],
    /// or [`ModelStoreError::UnsupportedSchema`] when the index cannot be read
    /// or understood.
    pub fn list(&self) -> Result<Vec<InstalledModel>, ModelStoreError> {
        Ok(self.load_index()?.models)
    }

    /// Look up one installed model by id.
    ///
    /// # Errors
    /// Returns [`ModelStoreError::IndexRead`], [`ModelStoreError::IndexParse`],
    /// or [`ModelStoreError::UnsupportedSchema`] when the index cannot be read
    /// or understood.
    pub fn get(&self, id: &str) -> Result<Option<InstalledModel>, ModelStoreError> {
        Ok(self
            .load_index()?
            .models
            .into_iter()
            .find(|model| model.id == id))
    }

    /// Remove an installed model and its files from the store.
    ///
    /// # Errors
    /// Returns [`ModelStoreError::InvalidPath`] for an unsafe id,
    /// [`ModelStoreError::NotInstalled`] when the model is absent,
    /// index read/write errors when `installed.json` cannot be updated, and
    /// [`ModelStoreError::PathIo`] when the model directory cannot be removed.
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
            fs::remove_dir_all(&directory)
                .map_err(|source| path_io("remove model directory", &directory, source))?;
        }
        Ok(())
    }

    fn load_index(&self) -> Result<InstalledIndex, ModelStoreError> {
        let path = self.index_path();
        if !path.exists() {
            return Ok(InstalledIndex::default());
        }
        let json = fs::read_to_string(&path).map_err(|source| ModelStoreError::IndexRead {
            path: path.clone(),
            source,
        })?;
        let stored: StoredInstalledIndex =
            serde_json::from_str(&json).map_err(|source| ModelStoreError::IndexParse {
                path: path.clone(),
                source,
            })?;
        if stored.schema_version > INSTALLED_INDEX_SCHEMA_VERSION {
            return Err(ModelStoreError::UnsupportedSchema {
                found: stored.schema_version,
                supported: INSTALLED_INDEX_SCHEMA_VERSION,
            });
        }
        // Retired engines such as legacy Whisper records are skipped instead
        // of breaking the whole installed-model index.
        let models = stored
            .models
            .into_iter()
            .filter_map(StoredInstalledModel::into_installed)
            .collect();
        Ok(InstalledIndex {
            schema_version: INSTALLED_INDEX_SCHEMA_VERSION,
            models,
        })
    }

    fn save_index(&self, index: &InstalledIndex) -> Result<(), ModelStoreError> {
        let path = self.index_path();
        let json = serde_json::to_string_pretty(index).map_err(|source| {
            ModelStoreError::IndexSerialize {
                path: path.clone(),
                source,
            }
        })?;
        crate::store::atomic::write_file_atomic(&path, json)
            .map_err(|source| ModelStoreError::IndexWrite { path, source })?;
        Ok(())
    }
}

/// Copy the verified source files into the staging directory.
fn stage_model_files(
    source: &Path,
    matched: &[ModelFile],
    staging: &Path,
    destination: &Path,
    model_id: &str,
) -> Result<Vec<InstalledFile>, ModelStoreError> {
    fs::create_dir_all(staging)
        .map_err(|source| path_io("create staging directory", staging, source))?;
    let mut installed_files = Vec::with_capacity(matched.len());
    for file in matched {
        let input = if source.is_file() {
            source.to_path_buf()
        } else {
            source.join(&file.name)
        };
        let temporary = staging.join(&file.name);
        copy_and_verify(&input, &temporary, &file.sha256, model_id)?;
        installed_files.push(InstalledFile {
            name: file.name.clone(),
            path: destination.join(&file.name),
            sha256: file.sha256.clone(),
        });
    }
    Ok(installed_files)
}

/// Remove staging and roll back a half-committed import unless finished.
struct ImportRollback {
    staging: PathBuf,
    destination: PathBuf,
    backup: PathBuf,
    had_existing: bool,
    installed: bool,
    finished: bool,
}

impl ImportRollback {
    fn new(staging: PathBuf, destination: PathBuf, backup: PathBuf) -> Self {
        Self {
            staging,
            destination,
            backup,
            had_existing: false,
            installed: false,
            finished: false,
        }
    }

    fn backup_existing(&mut self) -> Result<(), ModelStoreError> {
        if self.destination.exists() {
            fs::rename(&self.destination, &self.backup).map_err(|source| {
                path_io("move existing install to backup", &self.destination, source)
            })?;
            self.had_existing = true;
        }
        Ok(())
    }

    fn commit_staging(&mut self) -> Result<(), ModelStoreError> {
        fs::rename(&self.staging, &self.destination)
            .map_err(|source| path_io("move staged install into place", &self.staging, source))?;
        self.installed = true;
        Ok(())
    }

    fn finish(mut self) {
        self.finished = true;
        if self.had_existing {
            let _ = fs::remove_dir_all(&self.backup);
        }
    }

    fn rollback_inner(&mut self) -> Vec<String> {
        let mut failures = Vec::new();
        if self.installed {
            if let Err(error) = fs::remove_dir_all(&self.destination) {
                failures.push(format!(
                    "could not remove failed install `{}`: {error}",
                    self.destination.display()
                ));
            }
        }
        if self.had_existing {
            if let Err(error) = fs::rename(&self.backup, &self.destination) {
                failures.push(format!(
                    "could not restore previous install `{}`: {error}",
                    self.destination.display()
                ));
            }
        }
        if self.staging.exists() {
            if let Err(error) = fs::remove_dir_all(&self.staging) {
                failures.push(format!(
                    "could not remove staging `{}`: {error}",
                    self.staging.display()
                ));
            }
        }
        failures
    }

    fn rollback(mut self) -> Result<(), String> {
        let failures = self.rollback_inner();
        self.finished = true;
        if failures.is_empty() {
            Ok(())
        } else {
            Err(failures.join("; "))
        }
    }
}

impl Drop for ImportRollback {
    fn drop(&mut self) {
        // Best-effort cleanup for unwinding paths. Ordinary import failures
        // call `rollback` explicitly so cleanup failures reach the caller.
        if self.finished {
            return;
        }
        let _ = self.rollback_inner();
        self.finished = true;
    }
}

fn combine_rollback_error(
    original: ModelStoreError,
    rollback: Result<(), String>,
) -> ModelStoreError {
    match rollback {
        Ok(()) => original,
        Err(rollback) => ModelStoreError::RollbackFailed {
            original: Box::new(original),
            rollback,
        },
    }
}

fn validate_path_component(value: &str) -> Result<(), ModelStoreError> {
    let mut components = Path::new(value).components();
    let single_normal = match components.next() {
        Some(std::path::Component::Normal(part)) => part == std::ffi::OsStr::new(value),
        _ => false,
    };
    let has_separator = value.contains('/') || value.contains('\\') || value.contains('\0');
    if !single_normal || has_separator {
        return Err(ModelStoreError::InvalidPath(value.to_string()));
    }
    Ok(())
}

fn copy_and_verify(
    source: &Path,
    destination: &Path,
    expected_sha256: &str,
    model_id: &str,
) -> Result<(), ModelStoreError> {
    if let Err(error) = fs::copy(source, destination) {
        let _ = fs::remove_file(destination);
        return Err(ModelStoreError::Copy {
            from: source.to_path_buf(),
            to: destination.to_path_buf(),
            source: error,
        });
    }
    let actual = match hash_file(destination) {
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
            model: model_id.to_string(),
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
    use sha2::{Digest, Sha256};

    fn fake_model(sha256: String, bytes: &[u8]) -> ModelEntry {
        ModelEntry {
            id: "test-model".into(),
            name: "Test Model".into(),
            version: "1.0.0".into(),
            task: Task::Denoise,
            engine: Engine::Native,
            available: true,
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

        let blocker = store.root().join("installed.json.tmp");
        fs::create_dir(&blocker).unwrap();

        let v2 = {
            let mut entry = entry_with_files("rollback-model", &[("model.bin", b"version two")]);
            entry.version = "2.0.0".into();
            entry
        };
        fs::write(&source, b"version two").unwrap();
        let error = store.import(&source, &v2).unwrap_err();
        assert!(
            matches!(error, ModelStoreError::IndexWrite { .. }),
            "{error}"
        );
        assert!(
            error.to_string().contains("installed.json"),
            "error should name the index path: {error}"
        );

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

        let error =
            copy_and_verify(&source, &destination, &sha256(b"expected"), "test-model").unwrap_err();
        match error {
            ModelStoreError::HashMismatch {
                model,
                expected,
                actual,
                ..
            } => {
                assert_eq!(model, "test-model");
                assert_eq!(expected, sha256(b"expected"));
                assert_eq!(actual, sha256(b"actual"));
            }
            other => panic!("expected HashMismatch, got {other}"),
        }
        assert!(!destination.exists());
        assert_eq!(fs::read_dir(&staging).unwrap().count(), 0);

        copy_and_verify(&source, &destination, &sha256(b"actual"), "test-model").unwrap();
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
    fn rollback_failure_is_reported_with_the_original_error() {
        let directory = tempfile::tempdir().unwrap();
        let staging = directory.path().join(".staging-test");
        let destination = directory.path().join("test-model");
        let backup = directory.path().join(".previous-test");
        fs::create_dir_all(&backup).unwrap();
        fs::write(backup.join("model.bin"), b"old").unwrap();
        fs::write(&destination, b"new install is a file").unwrap();

        let mut transaction = ImportRollback::new(staging, destination.clone(), backup.clone());
        transaction.had_existing = true;
        transaction.installed = true;
        let rollback_error = transaction.rollback().unwrap_err();
        assert!(
            rollback_error.contains("could not restore previous install"),
            "{rollback_error}"
        );
        assert!(
            backup.exists(),
            "the backup should be preserved when restore fails"
        );
        assert!(destination.exists());

        let combined = combine_rollback_error(
            ModelStoreError::Io(io::Error::other("index save failed")),
            Err(rollback_error.clone()),
        );
        match combined {
            ModelStoreError::RollbackFailed { original, rollback } => {
                assert!(original.to_string().contains("index save failed"));
                assert!(rollback.contains("could not restore previous install"));
            }
            other => panic!("expected RollbackFailed, got {other}"),
        }

        fs::remove_file(&destination).unwrap();
        fs::rename(&backup, &destination).unwrap();
        fs::remove_dir_all(&destination).unwrap();
    }

    #[test]
    fn legacy_whisper_install_records_are_skipped_on_load() {
        let directory = tempfile::tempdir().unwrap();
        let store = ModelStore::open(directory.path().join("store"));
        fs::create_dir_all(store.root()).unwrap();
        fs::write(
            store.root().join("installed.json"),
            r#"{
              "schema_version": 1,
              "models": [
                {
                  "id": "cohere-model",
                  "name": "Cohere",
                  "version": "1.0.0",
                  "task": "transcription",
                  "engine": "cohere",
                  "files": [],
                  "installed_at_unix": 1
                },
                {
                  "id": "whisper-old",
                  "name": "Whisper Tiny",
                  "version": "1.0.0",
                  "task": "transcription",
                  "engine": "whisper",
                  "files": [],
                  "installed_at_unix": 1
                }
              ]
            }"#,
        )
        .unwrap();

        let models = store.list().unwrap();
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].id, "cohere-model");
        assert!(store.get("whisper-old").unwrap().is_none());
    }

    #[test]
    fn rejects_newer_index_schema_version() {
        let directory = tempfile::tempdir().unwrap();
        let store = ModelStore::open(directory.path().join("store"));
        fs::create_dir_all(store.root()).unwrap();
        fs::write(
            store.root().join("installed.json"),
            r#"{"schema_version": 2, "models": []}"#,
        )
        .unwrap();

        let error = store.list().unwrap_err();
        assert!(
            matches!(
                error,
                ModelStoreError::UnsupportedSchema {
                    found: 2,
                    supported: 1
                }
            ),
            "{error}"
        );
    }

    #[test]
    fn corrupt_index_error_names_the_path() {
        let directory = tempfile::tempdir().unwrap();
        let store = ModelStore::open(directory.path().join("store"));
        fs::create_dir_all(store.root()).unwrap();
        fs::write(store.root().join("installed.json"), "{ not json").unwrap();

        let error = store.list().unwrap_err();
        assert!(
            matches!(error, ModelStoreError::IndexParse { .. }),
            "{error}"
        );
        assert!(
            error.to_string().contains("installed.json"),
            "error should name the index path: {error}"
        );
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
