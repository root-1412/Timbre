//! Typed error contract for the engine's public fallible APIs.

/// Error type returned by all fallible `timbre-engine` operations.
#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    /// Audio data is empty, has mismatched channel lengths, or otherwise violates
    /// the container invariants.
    #[error("{0}")]
    InvalidAudio(String),
    /// Caller-supplied processing options are invalid for the requested operation.
    #[error("{0}")]
    InvalidOptions(String),
    /// Two inputs that must share a sample rate do not.
    #[error("all stems must share one sample rate (got {expected} Hz and {actual} Hz)")]
    SampleRateMismatch { expected: u32, actual: u32 },
    /// An input does not match the sample rate required by a model.
    #[error(
        "{model} expects {expected_label} audio, got {actual} Hz. Convert the file first (FFmpeg: -ar {expected})."
    )]
    UnsupportedSampleRate {
        model: &'static str,
        expected_label: &'static str,
        expected: u32,
        actual: u32,
    },
    /// A WAV uses an integer bit depth the engine cannot decode.
    #[error("unsupported integer WAV depth: {0}")]
    UnsupportedWavDepth(u16),
    /// A WAV ended before its header promised samples were available.
    #[error("WAV is truncated: expected {expected} samples, got {actual}")]
    TruncatedWav { expected: usize, actual: usize },
    /// WAV container read/write failure.
    #[error(transparent)]
    Wav(#[from] hound::Error),
    /// Filesystem I/O failure.
    #[error(transparent)]
    Io(#[from] std::io::Error),
    /// A model could not be loaded or configured.
    #[error("{0}")]
    Model(String),
    /// Model inference failed or produced an invalid result.
    #[error("{0}")]
    Inference(String),
    /// A cooperative cancellation flag was raised.
    #[error("music separation cancelled")]
    Cancelled,
    /// A lower-level error with additional caller-facing context.
    #[error("{context}: {source}")]
    Context {
        context: String,
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },
}

/// Result alias used by the engine.
pub type Result<T> = std::result::Result<T, EngineError>;

/// Adds human-readable context to an engine error.
pub trait Context<T> {
    fn context(self, context: impl Into<String>) -> Result<T>;
    fn with_context<F, S>(self, context: F) -> Result<T>
    where
        F: FnOnce() -> S,
        S: Into<String>;
}

impl<T, E> Context<T> for std::result::Result<T, E>
where
    E: std::error::Error + Send + Sync + 'static,
{
    fn context(self, context: impl Into<String>) -> Result<T> {
        self.map_err(|source| EngineError::Context {
            context: context.into(),
            source: Box::new(source),
        })
    }

    fn with_context<F, S>(self, context: F) -> Result<T>
    where
        F: FnOnce() -> S,
        S: Into<String>,
    {
        self.map_err(|source| EngineError::Context {
            context: context().into(),
            source: Box::new(source),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_wraps_the_source_and_displays_both_parts() {
        let result: std::result::Result<(), std::io::Error> = Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "missing file",
        ));
        let error = result.context("reading model").unwrap_err();

        assert!(matches!(error, EngineError::Context { .. }));
        assert_eq!(error.to_string(), "reading model: missing file");
        assert!(std::error::Error::source(&error).is_some());
    }

    #[test]
    fn sample_rate_mismatch_names_both_rates() {
        let error = EngineError::SampleRateMismatch {
            expected: 48_000,
            actual: 44_100,
        };
        let message = error.to_string();
        assert!(message.contains("48000"), "{message}");
        assert!(message.contains("44100"), "{message}");
    }
}
