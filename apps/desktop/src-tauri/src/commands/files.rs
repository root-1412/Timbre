use std::path::PathBuf;
use std::sync::Arc;

use tauri::State;
use url::Url;

use crate::paths::{app_data_root, is_allowed_open_path};
use crate::state::AppState;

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

/// Write a transcript to disk as UTF-8, creating the folder if needed.
#[tauri::command]
pub(crate) fn export_transcript(path: String, contents: String) -> Result<(), String> {
    let target = PathBuf::from(&path);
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

#[tauri::command]
pub(crate) fn open_path(state: State<'_, Arc<AppState>>, path: String) -> Result<(), String> {
    let target = PathBuf::from(&path);
    if !target.is_absolute() {
        return Err("the path to open must be absolute".to_string());
    }
    let approved = state.approved_output_dirs();
    if !is_allowed_open_path(&target, &approved, &app_data_root()) {
        return Err(
            "refusing to open a path outside Timbre output folders or folders chosen in Settings"
                .to_string(),
        );
    }
    let target = std::fs::canonicalize(&target).map_err(|error| error.to_string())?;
    open::that(target).map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) fn open_download_page(url: String) -> Result<(), String> {
    let url = validate_external_url(&url)?;
    open::that(url).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::scratch_dir;

    #[test]
    fn export_writes_the_contents_as_utf8() {
        let dir = scratch_dir("export-utf8");
        let target = dir.join("transcript.txt");
        export_transcript(target.display().to_string(), "مرحبا بالعالم".to_string())
            .expect("the export should succeed");

        let written = std::fs::read_to_string(&target).expect("the file should be readable");
        assert_eq!(written, "مرحبا بالعالم");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_creates_the_missing_parent_folders() {
        let dir = scratch_dir("export-folders");
        let target = dir.join("nested").join("deeper").join("transcript.srt");
        export_transcript(
            target.display().to_string(),
            "1\n00:00:00,000 --> 00:00:02,500\nمرحبا".to_string(),
        )
        .expect("the export should succeed");

        assert!(target.exists(), "the transcript file should exist");
        let written = std::fs::read_to_string(&target).expect("the file should be readable");
        assert!(written.contains("00:00:00,000 --> 00:00:02,500"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_error_names_the_path() {
        let dir = scratch_dir("export-error");
        // A folder in the way of the file makes the write fail.
        let target = dir.join("transcript.txt");
        std::fs::create_dir_all(&target).expect("could not create the blocking folder");

        let error = export_transcript(target.display().to_string(), "نص".to_string())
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
