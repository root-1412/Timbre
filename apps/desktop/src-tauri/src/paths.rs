use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use timbre_core::settings::TimbreSettings;

pub(crate) fn app_data_root() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("Timbre")
}

pub(crate) fn app_temp_root() -> PathBuf {
    std::env::temp_dir().join("Timbre")
}

fn path_is_within(path: &Path, root: &Path) -> bool {
    path == root || path.starts_with(root)
}

/// A custom output root is trusted only when it lives under Timbre's own
/// storage or the user explicitly selected it through the folder picker.
fn is_allowed_output_root(path: &Path, approved: &HashSet<PathBuf>) -> bool {
    let Some(canonical) = std::fs::canonicalize(path).ok() else {
        return false;
    };
    if !canonical.is_absolute() {
        return false;
    }
    for root in [app_data_root(), app_temp_root()] {
        if std::fs::canonicalize(root)
            .ok()
            .is_some_and(|root| path_is_within(&canonical, &root))
        {
            return true;
        }
    }
    approved
        .iter()
        .any(|root| path_is_within(&canonical, root))
}

/// The file manager may only open Timbre-generated output folders.
pub(crate) fn is_allowed_open_path(
    path: &Path,
    approved: &HashSet<PathBuf>,
    data_root: &Path,
) -> bool {
    let Some(canonical) = std::fs::canonicalize(path).ok() else {
        return false;
    };
    if !canonical.is_absolute() {
        return false;
    }
    let is_app_output = ["separations", "music-separations"]
        .iter()
        .filter_map(|subdir| std::fs::canonicalize(data_root.join(subdir)).ok())
        .any(|root| path_is_within(&canonical, &root));
    is_app_output || approved.iter().any(|root| path_is_within(&canonical, root))
}

pub(crate) fn validate_output_root(
    value: &str,
    approved: &HashSet<PathBuf>,
) -> Result<PathBuf, String> {
    let root = PathBuf::from(value);
    if !root.is_absolute() {
        return Err("the output folder must be an absolute path".to_string());
    }
    if !is_allowed_output_root(&root, approved) {
        return Err(
            "the output folder was not selected through the folder picker; choose it in Settings"
                .to_string(),
        );
    }
    std::fs::canonicalize(&root).map_err(|error| error.to_string())
}

pub(crate) fn separation_output_dir(
    default_subdir: &str,
    settings: &TimbreSettings,
    approved: &HashSet<PathBuf>,
) -> Result<PathBuf, String> {
    let base = match settings
        .output_dir
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(value) => validate_output_root(value, approved)?,
        None => app_data_root().join(default_subdir),
    };
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    Ok(base.join(format!("run-{stamp}")))
}

pub(crate) fn cache_audio_dir() -> PathBuf {
    app_data_root().join("cache").join("audio")
}

pub(crate) fn cache_audio_path() -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    cache_audio_dir().join(format!("decoded-{nanos}.wav"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::scratch_dir;

    #[test]
    fn output_root_validation_requires_picker_approval_or_app_storage() {
        let dir = scratch_dir("output-root");
        let canonical = std::fs::canonicalize(&dir).unwrap();
        let mut approved = HashSet::new();

        let error = validate_output_root(dir.to_str().unwrap(), &approved).unwrap_err();
        assert!(error.contains("folder picker"), "{error}");
        assert!(validate_output_root("relative/output", &approved).is_err());

        approved.insert(canonical.clone());
        assert_eq!(
            validate_output_root(dir.to_str().unwrap(), &approved).unwrap(),
            canonical
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn open_path_only_allows_timbre_outputs_and_approved_folders() {
        let data_root = scratch_dir("open-data");
        let separation = data_root.join("separations").join("run-1");
        let models = data_root.join("models");
        std::fs::create_dir_all(&separation).unwrap();
        std::fs::create_dir_all(&models).unwrap();

        let external = scratch_dir("open-external");
        let external_run = external.join("run-1");
        std::fs::create_dir_all(&external_run).unwrap();
        let mut approved = HashSet::new();

        assert!(is_allowed_open_path(&separation, &approved, &data_root));
        assert!(!is_allowed_open_path(&models, &approved, &data_root));
        assert!(!is_allowed_open_path(&external_run, &approved, &data_root));
        assert!(!is_allowed_open_path(
            Path::new("relative"),
            &approved,
            &data_root
        ));
        assert!(!is_allowed_open_path(
            &data_root.join("missing"),
            &approved,
            &data_root
        ));

        approved.insert(std::fs::canonicalize(&external).unwrap());
        assert!(is_allowed_open_path(&external_run, &approved, &data_root));

        let _ = std::fs::remove_dir_all(&data_root);
        let _ = std::fs::remove_dir_all(&external);
    }
}
