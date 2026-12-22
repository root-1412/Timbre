use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use timbre_core::store::settings::TimbreSettings;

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
    for root in [
        timbre_core::store::paths::app_data_root_or_temp(),
        timbre_core::store::paths::app_temp_root(),
    ] {
        if std::fs::canonicalize(root)
            .ok()
            .is_some_and(|root| path_is_within(&canonical, &root))
        {
            return true;
        }
    }
    approved.iter().any(|root| path_is_within(&canonical, root))
}

/// The file manager may open Timbre-generated output folders and folders the
/// user explicitly approved through the Settings folder picker.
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

/// Canonicalize an existing file, or canonicalize its existing parent and keep
/// the chosen file name for a destination that has not been written yet.
pub(crate) fn normalize_output_file_target(path: &Path) -> Result<PathBuf, String> {
    if path.exists() {
        return std::fs::canonicalize(path).map_err(|error| error.to_string());
    }
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .ok_or_else(|| "the output file needs a parent folder".to_string())?;
    let name = path
        .file_name()
        .ok_or_else(|| "the output file path must end in a file name".to_string())?;
    let canonical_parent = std::fs::canonicalize(parent).map_err(|error| error.to_string())?;
    Ok(canonical_parent.join(name))
}

/// Validate a file destination before an IPC write. A path is writable only
/// when it is an exact file approved through the save dialog, or when it lives
/// under Timbre storage or an approved output folder.
pub(crate) fn validate_output_file_path(
    value: &str,
    approved_dirs: &HashSet<PathBuf>,
    approved_files: &HashSet<PathBuf>,
) -> Result<PathBuf, String> {
    let target = PathBuf::from(value);
    if !target.is_absolute() {
        return Err("the output file must be an absolute path".to_string());
    }
    if target
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Err("the output file path must not contain `..`".to_string());
    }
    let Some(file_name) = target.file_name() else {
        return Err("the output file path must end in a file name".to_string());
    };

    if target.exists() {
        let canonical = std::fs::canonicalize(&target).map_err(|error| error.to_string())?;
        if !canonical.is_file() {
            return Err(format!(
                "the output file path `{}` is not a file",
                target.display()
            ));
        }
        if approved_files.contains(&canonical) || is_allowed_output_root(&canonical, approved_dirs)
        {
            return Ok(canonical);
        }
        return Err(format!(
            "refusing to write `{}` outside Timbre storage or a folder chosen through the picker",
            target.display()
        ));
    }

    let mut existing = target.parent().unwrap_or_else(|| Path::new(""));
    let mut missing = Vec::new();
    while !existing.exists() {
        let Some(name) = existing.file_name() else {
            return Err("the output folder does not exist".to_string());
        };
        missing.push(name.to_os_string());
        existing = existing
            .parent()
            .ok_or_else(|| "the output folder does not exist".to_string())?;
    }
    let canonical_base = std::fs::canonicalize(existing).map_err(|error| error.to_string())?;
    if !canonical_base.is_dir() {
        return Err("the output file parent is not a folder".to_string());
    }
    let base_allowed = is_allowed_output_root(&canonical_base, approved_dirs);
    let mut resolved = canonical_base;
    for component in missing.into_iter().rev() {
        resolved.push(component);
    }
    resolved.push(file_name);
    if approved_files.contains(&resolved) || base_allowed {
        Ok(resolved)
    } else {
        Err(format!(
            "refusing to write `{}` outside Timbre storage or a folder chosen through the picker",
            target.display()
        ))
    }
}

pub(crate) fn new_separation_run_dir(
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
        None => timbre_core::store::paths::app_data_root_or_temp().join(default_subdir),
    };
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    Ok(base.join(format!("run-{stamp}")))
}

pub(crate) fn cache_audio_dir() -> PathBuf {
    timbre_core::media::cache::decoded_audio_dir(&timbre_core::store::paths::app_data_root_or_temp())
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
    fn output_file_validation_requires_app_or_picker_approval() {
        let approved_dir = scratch_dir("file-approved-dir");
        let outside = scratch_dir("file-outside");
        let external_file = outside.join("chosen.txt");
        let mut approved_dirs = HashSet::new();
        let mut approved_files = HashSet::new();
        let canonical_approved = std::fs::canonicalize(&approved_dir).unwrap();

        approved_dirs.insert(canonical_approved.clone());
        let nested = approved_dir.join("new").join("nested.txt");
        assert_eq!(
            validate_output_file_path(nested.to_str().unwrap(), &approved_dirs, &approved_files)
                .unwrap(),
            canonical_approved.join("new").join("nested.txt")
        );

        let not_allowed = outside.join("blocked.txt");
        assert!(validate_output_file_path(
            not_allowed.to_str().unwrap(),
            &approved_dirs,
            &approved_files
        )
        .is_err());
        assert!(validate_output_file_path(
            approved_dir.join("..").join("escape.txt").to_str().unwrap(),
            &approved_dirs,
            &approved_files
        )
        .is_err());
        assert!(
            validate_output_file_path("relative.txt", &approved_dirs, &approved_files).is_err()
        );

        let canonical_outside = std::fs::canonicalize(&outside).unwrap();
        approved_files.insert(canonical_outside.join("chosen.txt"));
        assert_eq!(
            validate_output_file_path(
                external_file.to_str().unwrap(),
                &approved_dirs,
                &approved_files
            )
            .unwrap(),
            canonical_outside.join("chosen.txt")
        );

        let _ = std::fs::remove_dir_all(&approved_dir);
        let _ = std::fs::remove_dir_all(&outside);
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
