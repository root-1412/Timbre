//! Shared ONNX Runtime session loading for engine models.

use std::path::Path;

use ort::session::Session;

use crate::error::{EngineError, Result};

/// Build an ONNX Runtime session for `model_label` with at least one thread.
pub(crate) fn load_session(
    model_label: &str,
    path: &Path,
    threads: usize,
) -> Result<(Session, usize)> {
    let threads = threads.max(1);
    let session = Session::builder()
        .map_err(|error| {
            EngineError::Model(format!(
                "could not create the ONNX Runtime session builder: {error}"
            ))
        })?
        .with_intra_threads(threads)
        .map_err(|error| {
            EngineError::Model(format!(
                "could not set the ONNX Runtime thread count: {error}"
            ))
        })?
        .commit_from_file(path)
        .map_err(|error| {
            EngineError::Model(format!(
                "could not load {model_label} model {}: {error}",
                path.display()
            ))
        })?;
    Ok((session, threads))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_session_reports_a_missing_model_path() {
        let error = load_session("Test", Path::new("/definitely/missing-timbre.onnx"), 0)
            .expect_err("a missing model path should fail");
        let message = error.to_string();
        assert!(message.contains("could not load Test model"), "{message}");
        assert!(message.contains("missing-timbre.onnx"), "{message}");
    }
}
