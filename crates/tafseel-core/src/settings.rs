use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

fn default_processing_threads() -> usize {
    4
}

/// Backend preferences that should survive restarts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TafseelSettings {
    #[serde(default = "default_processing_threads")]
    pub processing_threads: usize,
    pub output_dir: Option<String>,
}

impl Default for TafseelSettings {
    fn default() -> Self {
        Self {
            processing_threads: default_processing_threads(),
            output_dir: None,
        }
    }
}

impl TafseelSettings {
    pub fn default_path() -> PathBuf {
        dirs::data_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("Tafseel")
            .join("settings.json")
    }

    pub fn load() -> Self {
        Self::load_from(&Self::default_path())
    }

    pub fn save(&self) -> std::io::Result<()> {
        self.save_to(&Self::default_path())
    }

    pub fn load_from(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|contents| serde_json::from_str(&contents).ok())
            .unwrap_or_default()
    }

    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }

        let json = serde_json::to_string_pretty(self)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
        let temp = path.with_extension("json.tmp");
        fs::write(&temp, json)?;
        if fs::rename(&temp, path).is_err() {
            let _ = fs::remove_file(path);
            fs::rename(&temp, path)?;
        }
        Ok(())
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
        let settings = TafseelSettings::default();
        assert_eq!(settings.processing_threads, 4);
        assert_eq!(settings.output_dir, None);
    }

    #[test]
    fn save_and_load_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let settings = TafseelSettings {
            processing_threads: 8,
            output_dir: Some("/tmp/tafseel-out".to_string()),
        };

        settings.save_to(&path).unwrap();
        let loaded = TafseelSettings::load_from(&path);

        assert_eq!(loaded, settings);
    }

    #[test]
    fn missing_file_returns_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let loaded = TafseelSettings::load_from(&dir.path().join("missing.json"));
        assert_eq!(loaded, TafseelSettings::default());
    }

    #[test]
    fn malformed_json_returns_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        fs::write(&path, "{ not valid json").unwrap();

        let loaded = TafseelSettings::load_from(&path);

        assert_eq!(loaded, TafseelSettings::default());
    }

    #[test]
    fn zero_threads_means_automatic_four() {
        let settings = TafseelSettings {
            processing_threads: 0,
            output_dir: None,
        };
        assert_eq!(settings.effective_threads(), 4);
    }

    #[test]
    fn excessive_threads_clamp_to_thirty_two() {
        let settings = TafseelSettings {
            processing_threads: 999,
            output_dir: None,
        };
        assert_eq!(settings.effective_threads(), 32);
    }
}
