//! The model catalog and its schema.
//!
//! A catalog entry describes one installable AI model: what task it performs,
//! which runtime it needs, where the user can download it, and what hardware it
//! needs. The catalog is data, not code, so it can be updated independently of
//! the app.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::hardware::{CpuFeature, PlatformKey};

/// The bundled catalog. Replace this file on release to add new models.
pub const BUILTIN_CATALOG: &str = include_str!("../../../assets/catalog/models.json");

/// A task the app can perform with a model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Task {
    /// Dialogue / music / effects / clean mix, used by Clean Media.
    CleanMedia,
    /// Vocals / drums / bass / other, used by the music stem tools.
    #[serde(rename = "music-4stem")]
    Music4Stem,
    /// Remove noise from speech and recordings.
    Denoise,
    /// Speech to text.
    Transcription,
    /// Text-prompted isolation of any sound (SAM Audio).
    TextPromptSeparation,
}

impl Task {
    pub const ALL: [Task; 5] = [
        Task::CleanMedia,
        Task::Music4Stem,
        Task::Denoise,
        Task::Transcription,
        Task::TextPromptSeparation,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Task::CleanMedia => "Clean Media (dialogue / music / effects)",
            Task::Music4Stem => "Music stems (vocals / drums / bass / other)",
            Task::Denoise => "Denoise / enhance speech",
            Task::Transcription => "Speech to text",
            Task::TextPromptSeparation => "Text-prompted sound isolation",
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Task::CleanMedia => "clean-media",
            Task::Music4Stem => "music-4stem",
            Task::Denoise => "denoise",
            Task::Transcription => "transcription",
            Task::TextPromptSeparation => "text-prompt-separation",
        }
    }
}

impl fmt::Display for Task {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.slug())
    }
}

impl FromStr for Task {
    type Err = CatalogError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "clean-media" | "clean" | "cleanmedia" => Ok(Task::CleanMedia),
            "music-4stem" | "music" | "stems" | "4stem" => Ok(Task::Music4Stem),
            "denoise" | "enhance" => Ok(Task::Denoise),
            "transcription" | "transcribe" | "speech-to-text" => Ok(Task::Transcription),
            "text-prompt-separation" | "sam" | "text-prompt" => Ok(Task::TextPromptSeparation),
            other => Err(CatalogError::UnknownTask(other.to_string())),
        }
    }
}

/// The runtime that executes the model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Engine {
    /// ONNX Runtime (`ort` in Rust).
    Onnx,
    /// GGUF through audio.cpp (SAM Audio).
    Gguf,
    /// A Rust-native library (for example DeepFilterNet's libDF).
    Native,
    /// Cohere GGUF through the CrispASR runtime.
    Cohere,
}

impl Engine {
    pub fn label(self) -> &'static str {
        match self {
            Engine::Onnx => "ONNX Runtime",
            Engine::Gguf => "audio.cpp (GGUF)",
            Engine::Native => "Rust native",
            Engine::Cohere => "CrispASR (Cohere GGUF)",
        }
    }
}

impl fmt::Display for Engine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Engine::Onnx => "onnx",
            Engine::Gguf => "gguf",
            Engine::Native => "native",
            Engine::Cohere => "cohere",
        })
    }
}

impl FromStr for Engine {
    type Err = CatalogError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "onnx" => Ok(Engine::Onnx),
            "gguf" => Ok(Engine::Gguf),
            "native" => Ok(Engine::Native),
            "cohere" => Ok(Engine::Cohere),
            other => Err(CatalogError::UnknownEngine(other.to_string())),
        }
    }
}

/// One downloadable file that belongs to a model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelFile {
    pub name: String,
    pub url: String,
    pub sha256: String,
    pub size_bytes: u64,
}

/// Hardware requirements and audio contract for a model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Requirements {
    /// Platform keys such as `linux-x86_64`. Use `any` to allow all.
    #[serde(default)]
    pub platforms: Vec<PlatformKey>,
    #[serde(default)]
    pub min_ram_mb: u64,
    #[serde(default)]
    pub recommended_ram_mb: u64,
    #[serde(default)]
    pub min_free_disk_mb: u64,
    /// Required CPU features, for example `avx2`. Missing features cause a
    /// warning but not a hard rejection, because ONNX Runtime can fall back.
    #[serde(default)]
    pub cpu_features: Vec<CpuFeature>,
    /// Rough real-time factor on a typical CPU. 1.0 means one minute of audio
    /// takes about one minute to process.
    #[serde(default)]
    pub estimated_rtf: f32,
    /// The stems the model produces, in display order.
    #[serde(default)]
    pub stems: Vec<String>,
}

impl Requirements {
    /// Whether these requirements allow `platform_key`.
    pub fn allows_platform(&self, platform_key: &PlatformKey) -> bool {
        self.platforms.is_empty()
            || self
                .platforms
                .iter()
                .any(|platform| platform.matches(platform_key))
    }
}

/// One model in the catalog.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelEntry {
    pub id: String,
    pub name: String,
    pub version: String,
    pub task: Task,
    pub engine: Engine,
    pub description: String,
    #[serde(default)]
    pub homepage: String,
    /// The page the user is sent to in order to download the model.
    pub download_page: String,
    pub license: String,
    pub files: Vec<ModelFile>,
    pub requirements: Requirements,
    /// 1 (fair) to 5 (excellent).
    pub quality: u8,
    /// 1 (slow) to 5 (very fast).
    pub speed: u8,
    #[serde(default)]
    pub tags: Vec<String>,
}

impl ModelEntry {
    pub fn total_size_bytes(&self) -> u64 {
        self.files.iter().map(|file| file.size_bytes).sum()
    }

    pub fn total_size_mb(&self) -> u64 {
        self.total_size_bytes() / (1024 * 1024)
    }

    pub fn supports_platform(&self, platform_key: &PlatformKey) -> bool {
        self.requirements.allows_platform(platform_key)
    }

    pub fn primary_file(&self) -> Option<&ModelFile> {
        self.files.first()
    }
}

/// The complete catalog document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelCatalog {
    pub schema_version: u32,
    #[serde(default)]
    pub updated_at: String,
    pub models: Vec<ModelEntry>,
}

#[derive(Debug, thiserror::Error)]
pub enum CatalogError {
    #[error("catalog JSON is invalid: {0}")]
    Json(#[from] serde_json::Error),
    #[error("catalog has no models")]
    Empty,
    #[error("catalog schema version {found} is newer than supported ({supported})")]
    UnsupportedSchema { found: u32, supported: u32 },
    #[error(
        "unknown task `{0}` (try clean-media, music-4stem, denoise, transcription, text-prompt-separation)"
    )]
    UnknownTask(String),
    #[error("unknown engine `{0}` (try onnx, gguf, native, cohere)")]
    UnknownEngine(String),
}

pub const SUPPORTED_SCHEMA_VERSION: u32 = 1;

impl ModelCatalog {
    /// Parse a catalog document.
    ///
    /// # Errors
    /// Returns [`CatalogError::Json`] when the JSON is malformed or contains an
    /// unknown task, engine, or CPU feature; [`CatalogError::UnsupportedSchema`]
    /// when `schema_version` is newer than [`SUPPORTED_SCHEMA_VERSION`]; and
    /// [`CatalogError::Empty`] when the catalog lists no models.
    pub fn parse(json: &str) -> Result<Self, CatalogError> {
        let catalog: ModelCatalog = serde_json::from_str(json)?;
        if catalog.schema_version > SUPPORTED_SCHEMA_VERSION {
            return Err(CatalogError::UnsupportedSchema {
                found: catalog.schema_version,
                supported: SUPPORTED_SCHEMA_VERSION,
            });
        }
        if catalog.models.is_empty() {
            return Err(CatalogError::Empty);
        }
        Ok(catalog)
    }

    /// The catalog compiled into the app.
    ///
    /// # Errors
    /// Returns [`CatalogError`] when the bundled catalog fails to parse.
    pub fn builtin() -> Result<Self, CatalogError> {
        Self::parse(BUILTIN_CATALOG)
    }

    pub fn find(&self, id: &str) -> Option<&ModelEntry> {
        self.models.iter().find(|model| model.id == id)
    }

    pub fn for_task(&self, task: Task) -> impl Iterator<Item = &ModelEntry> {
        self.models.iter().filter(move |model| model.task == task)
    }

    pub fn tasks(&self) -> Vec<Task> {
        let mut tasks = Vec::new();
        for model in &self.models {
            if !tasks.contains(&model.task) {
                tasks.push(model.task);
            }
        }
        tasks
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_catalog_parses() {
        let catalog = ModelCatalog::builtin().expect("bundled catalog should parse");
        assert!(!catalog.models.is_empty());
        assert!(catalog.find("bandit-v2-int8").is_some());
    }

    #[test]
    fn catalog_contains_arabic_cohere_models() {
        let catalog = ModelCatalog::builtin().unwrap();
        let ids: Vec<_> = catalog
            .models
            .iter()
            .map(|model| model.id.as_str())
            .collect();
        assert!(ids.contains(&"cohere-transcribe-2-nano-q8"));
        assert!(ids.contains(&"cohere-transcribe-2-q5"));
        assert!(!ids.iter().any(|id| id.starts_with("whisper-")));
        let nano = catalog.find("cohere-transcribe-2-nano-q8").unwrap();
        assert_eq!(nano.engine, Engine::Cohere);
        assert_eq!(nano.task, Task::Transcription);
    }

    #[test]
    fn task_round_trip() {
        for task in Task::ALL {
            let parsed: Task = task.slug().parse().unwrap();
            assert_eq!(parsed, task);
        }
    }

    #[test]
    fn engine_round_trip() {
        for engine in [Engine::Onnx, Engine::Gguf, Engine::Native, Engine::Cohere] {
            let parsed: Engine = engine.to_string().parse().unwrap();
            assert_eq!(parsed, engine);
        }
    }

    #[test]
    fn unknown_catalog_enums_return_typed_errors() {
        assert!(matches!(
            "nope".parse::<Task>(),
            Err(CatalogError::UnknownTask(value)) if value == "nope"
        ));
        assert!(matches!(
            "nope".parse::<Engine>(),
            Err(CatalogError::UnknownEngine(value)) if value == "nope"
        ));
        assert!(matches!(
            "whisper".parse::<Engine>(),
            Err(CatalogError::UnknownEngine(value)) if value == "whisper"
        ));
    }

    #[test]
    fn catalog_rejects_unknown_cpu_feature_names() {
        let json = r#"{
          "schema_version": 1,
          "models": [{
            "id": "model",
            "name": "Model",
            "task": "clean-media",
            "engine": "onnx",
            "download_page": "https://example.invalid",
            "files": [],
            "requirements": { "cpu_features": ["made-up-feature"] }
          }]
        }"#;
        let error = ModelCatalog::parse(json).unwrap_err();
        assert!(matches!(error, CatalogError::Json(_)), "{error}");
        assert!(error.to_string().contains("made-up-feature"), "{error}");
    }

    #[test]
    fn platform_matching() {
        let requirements = Requirements {
            platforms: vec![
                "linux-x86_64".parse().unwrap(),
                "windows-x86_64".parse().unwrap(),
            ],
            ..Requirements {
                platforms: vec![],
                min_ram_mb: 0,
                recommended_ram_mb: 0,
                min_free_disk_mb: 0,
                cpu_features: vec![],
                estimated_rtf: 0.0,
                stems: vec![],
            }
        };
        assert!(requirements.allows_platform(&"linux-x86_64".parse().unwrap()));
        assert!(!requirements.allows_platform(&"android-arm64".parse().unwrap()));
    }
}
