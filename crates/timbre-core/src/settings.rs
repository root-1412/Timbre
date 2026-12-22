use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Failure modes when reading persisted settings.
#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    #[error("settings file {} does not exist", .path.display())]
    NotFound { path: PathBuf },
    #[error("could not read settings {}: {source}", .path.display())]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("could not parse settings {}: {source}", .path.display())]
    Parse {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },
}

fn default_processing_threads() -> usize {
    4
}

/// Backend preferences that should survive restarts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TimbreSettings {
    #[serde(default = "default_processing_threads")]
    pub processing_threads: usize,
    pub output_dir: Option<String>,
}

impl Default for TimbreSettings {
    fn default() -> Self {
        Self {
            processing_threads: default_processing_threads(),
            output_dir: None,
        }
    }
}

impl TimbreSettings {
    pub fn default_path() -> PathBuf {
        dirs::data_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("Timbre")
            .join("settings.json")
    }

    /// Load settings from the default path, distinguishing missing files from
    /// corrupt or unreadable files so callers can choose their own fallback.
    ///
    /// # Errors
    /// Returns [`SettingsError::NotFound`] when the file does not exist,
    /// [`SettingsError::Read`] for other I/O failures, and
    /// [`SettingsError::Parse`] when the file contains invalid JSON.
    pub fn load() -> Result<Self, SettingsError> {
        Self::load_from(&Self::default_path())
    }

    pub fn save(&self) -> std::io::Result<()> {
        self.save_to(&Self::default_path())
    }

    /// Load settings from `path`.
    ///
    /// # Errors
    /// Returns [`SettingsError::NotFound`] when the file does not exist,
    /// [`SettingsError::Read`] for other I/O failures, and
    /// [`SettingsError::Parse`] when the file contains invalid JSON.
    pub fn load_from(path: &Path) -> Result<Self, SettingsError> {
        let contents = match fs::read_to_string(path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(SettingsError::NotFound {
                    path: path.to_path_buf(),
                });
            }
            Err(source) => {
                return Err(SettingsError::Read {
                    path: path.to_path_buf(),
                    source,
                });
            }
        };
        serde_json::from_str(&contents).map_err(|source| SettingsError::Parse {
            path: path.to_path_buf(),
            source,
        })
    }

    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        let json = serde_json::to_string_pretty(self)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
        crate::atomic::write_file_atomic(path, json)
    }

    /// Resolve the stored thread count. `0` means automatic (4 threads).
    pub fn effective_threads(&self) -> usize {
        if self.processing_threads == 0 {
            4
        } else {
            self.processing_threads.clamp(1, 32)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_four_threads_and_no_output_dir() {
        let settings = TimbreSettings::default();
        assert_eq!(settings.processing_threads, 4);
        assert_eq!(settings.output_dir, None);
    }

    #[test]
    fn save_and_load_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let settings = TimbreSettings {
            processing_threads: 8,
            output_dir: Some("/tmp/timbre-out".to_string()),
        };

        settings.save_to(&path).unwrap();
        let loaded = TimbreSettings::load_from(&path).unwrap();

        assert_eq!(loaded, settings);
    }

    #[test]
    fn missing_file_reports_not_found() {
        let dir = tempfile::tempdir().unwrap();
        let error = TimbreSettings::load_from(&dir.path().join("missing.json")).unwrap_err();
        assert!(matches!(error, SettingsError::NotFound { .. }), "{error}");
    }

    #[test]
    fn malformed_json_reports_parse_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        fs::write(&path, "{ not valid json").unwrap();

        let error = TimbreSettings::load_from(&path).unwrap_err();

        assert!(matches!(error, SettingsError::Parse { .. }), "{error}");
    }

    #[test]
    fn unreadable_path_reports_read_error() {
        let dir = tempfile::tempdir().unwrap();
        let error = TimbreSettings::load_from(dir.path()).unwrap_err();
        assert!(matches!(error, SettingsError::Read { .. }), "{error}");
    }

    #[test]
    fn zero_threads_means_automatic_four() {
        let settings = TimbreSettings {
            processing_threads: 0,
            output_dir: None,
        };
        assert_eq!(settings.effective_threads(), 4);
    }

    #[test]
    fn excessive_threads_clamp_to_thirty_two() {
        let settings = TimbreSettings {
            processing_threads: 999,
            output_dir: None,
        };
        assert_eq!(settings.effective_threads(), 32);
    }
}
