use std::path::PathBuf;
use std::sync::Arc;

use serde::Deserialize;
use tauri::State;
use tauri_plugin_dialog::DialogExt;
use url::Url;

use crate::paths::{is_allowed_open_path, normalize_output_file_target, validate_output_file_path};
use crate::state::AppState;

#[derive(Deserialize)]
pub(crate) struct OutputFileFilter {
    name: String,
    extensions: Vec<String>,
}

fn validate_external_url(value: &str) -> Result<String, String> {
    let url = Url::parse(value.trim()).map_err(|error| format!("invalid URL: {error}"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("only absolute http or https URLs are allowed".to_string());
    }
    if url.host_str().is_none() {
        return Err("the URL must include a host".to_string());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("URLs with embedded credentials are not allowed".to_string());
    }
    Ok(url.to_string())
}

/// Pick a save destination through the backend-owned dialog and record the
/// exact file as approved before the frontend can request a write.
#[tauri::command]
pub(crate) async fn pick_output_file(
    app: tauri::AppHandle,
    state: State<'_, Arc<AppState>>,
    default_name: String,
    filters: Vec<OutputFileFilter>,
) -> Result<Option<String>, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || {
        let mut dialog = app.dialog().file().set_file_name(&default_name);
        for filter in filters {
            let extensions: Vec<&str> = filter.extensions.iter().map(String::as_str).collect();
            dialog = dialog.add_filter(&filter.name, &extensions);
        }
        let Some(picked) = dialog.blocking_save_file() else {
            return Ok(None);
        };
        let path = picked.into_path().map_err(|error| error.to_string())?;
        let canonical = normalize_output_file_target(&path)?;
        state.approve_output_file(canonical.clone());
        Ok(Some(canonical.display().to_string()))
    })
    .await
    .map_err(|error| error.to_string())?
}

fn write_transcript(path: &str, contents: &str, state: &AppState) -> Result<(), String> {
    let target = validate_output_file_path(
        path,
        &state.approved_output_dirs(),
        &state.approved_output_files(),
    )?;
    if let Some(parent) = target.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|error| {
                format!(
                    "could not create the folder `{}` for `{path}`: {error}",
                    parent.display()
                )
            })?;
        }
    }
    std::fs::write(&target, contents.as_bytes())
        .map_err(|error| format!("could not write `{path}`: {error}"))
}

/// Write a transcript to an approved destination as UTF-8, creating the folder
/// if needed.
#[tauri::command]
pub(crate) async fn export_transcript(
    state: State<'_, Arc<AppState>>,
    path: String,
    contents: String,
) -> Result<(), String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || write_transcript(&path, &contents, &state))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) async fn open_path(state: State<'_, Arc<AppState>>, path: String) -> Result<(), String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || {
        let target = PathBuf::from(&path);
        if !target.is_absolute() {
            return Err("the path to open must be absolute".to_string());
        }
        let approved = state.approved_output_dirs();
        if !is_allowed_open_path(
            &target,
            &approved,
            &timbre_core::store::paths::app_data_root_or_temp(),
        ) {
            return Err(
                "refusing to open a path outside Timbre output folders or folders chosen in Settings"
                    .to_string(),
            );
        }
        let target = std::fs::canonicalize(&target).map_err(|error| error.to_string())?;
        open::that(target).map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) async fn open_download_page(url: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let url = validate_external_url(&url)?;
        open::that(url).map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::scratch_dir;

    fn state_allowing(dir: &std::path::Path) -> AppState {
        let state = AppState::default();
        state.approve_output_dir(std::fs::canonicalize(dir).unwrap());
        state
    }

    #[test]
    fn export_writes_the_contents_as_utf8() {
        let dir = scratch_dir("export-utf8");
        let state = state_allowing(&dir);
        let target = dir.join("transcript.txt");
        write_transcript(&target.display().to_string(), "مرحبا بالعالم", &state)
            .expect("the export should succeed");

        let written = std::fs::read_to_string(&target).expect("the file should be readable");
        assert_eq!(written, "مرحبا بالعالم");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_creates_the_missing_parent_folders() {
        let dir = scratch_dir("export-folders");
        let state = state_allowing(&dir);
        let target = dir.join("nested").join("deeper").join("transcript.srt");
        write_transcript(
            &target.display().to_string(),
            "1\n00:00:00,000 --> 00:00:02,500\nمرحبا",
            &state,
        )
        .expect("the export should succeed");

        assert!(target.exists(), "the transcript file should exist");
        let written = std::fs::read_to_string(&target).expect("the file should be readable");
        assert!(written.contains("00:00:00,000 --> 00:00:02,500"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_rejects_unapproved_destinations() {
        let dir = scratch_dir("export-unapproved");
        let state = AppState::default();
        let target = dir.join("transcript.txt");
        let error = write_transcript(&target.display().to_string(), "text", &state)
            .expect_err("an unapproved destination must be rejected");
        assert!(error.contains("refusing to write"), "{error}");
        assert!(!target.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_error_names_the_path() {
        let dir = scratch_dir("export-error");
        let state = state_allowing(&dir);
        // A folder in the way of the file makes the write fail.
        let target = dir.join("transcript.txt");
        std::fs::create_dir_all(&target).expect("could not create the blocking folder");

        let error = write_transcript(&target.display().to_string(), "نص", &state)
            .expect_err("writing over a folder should fail");
        assert!(
            error.contains(&target.display().to_string()),
            "the error should name the path: {error}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn external_links_require_absolute_http_or_https_urls() {
        assert_eq!(
            validate_external_url("https://huggingface.co/example/model").unwrap(),
            "https://huggingface.co/example/model"
        );
        assert!(validate_external_url("http://example.test/page").is_ok());
        for rejected in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "example.test/page",
            "https://user:secret@example.test/",
        ] {
            assert!(
                validate_external_url(rejected).is_err(),
                "`{rejected}` should be rejected"
            );
        }
    }
}
