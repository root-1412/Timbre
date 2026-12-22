//! Media helpers that shell out to external tools.

use std::path::Path;
use std::process::Command;

#[derive(Debug, thiserror::Error)]
pub enum MediaError {
    #[error("could not create decode output folder `{path}`: {source}")]
    OutputDirectory {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("could not run ffmpeg ({ffmpeg}) to decode `{input}`: {source}")]
    Spawn {
        ffmpeg: String,
        input: String,
        #[source]
        source: std::io::Error,
    },
    #[error("ffmpeg could not decode `{input}` to `{output}`: {detail}")]
    Decode {
        input: String,
        output: String,
        detail: String,
    },
}

/// The FFmpeg executable configured through `TIMBRE_FFMPEG`, or `ffmpeg`.
pub fn ffmpeg_executable() -> String {
    std::env::var("TIMBRE_FFMPEG").unwrap_or_else(|_| "ffmpeg".to_string())
}

/// Decode a media file into a float PCM WAV.
///
/// `channels` is the channel count ffmpeg mixes down to, so callers that only
/// need one track can ask for mono instead of paying for a stereo buffer.
///
/// # Errors
/// Returns [`MediaError`] when the output folder cannot be created, FFmpeg
/// cannot be started, or FFmpeg exits unsuccessfully.
pub fn decode_to_wav(
    input: &str,
    output: &Path,
    sample_rate: u32,
    channels: u32,
) -> Result<(), MediaError> {
    if let Some(parent) = output.parent() {
        std::fs::create_dir_all(parent).map_err(|source| MediaError::OutputDirectory {
            path: parent.display().to_string(),
            source,
        })?;
    }
    let ffmpeg = ffmpeg_executable();
    let result = Command::new(&ffmpeg)
        .arg("-y")
        .arg("-hide_banner")
        .arg("-loglevel")
        .arg("error")
        .arg("-i")
        .arg(input)
        .arg("-vn")
        .arg("-ac")
        .arg(channels.to_string())
        .arg("-ar")
        .arg(sample_rate.to_string())
        .arg("-c:a")
        .arg("pcm_f32le")
        .arg(output)
        .output()
        .map_err(|source| MediaError::Spawn {
            ffmpeg: ffmpeg.clone(),
            input: input.to_string(),
            source,
        })?;
    if !result.status.success() {
        let stderr = String::from_utf8_lossy(&result.stderr);
        let detail = stderr.trim();
        let detail = if detail.is_empty() {
            "no ffmpeg error output"
        } else {
            detail
        };
        return Err(MediaError::Decode {
            input: input.to_string(),
            output: output.display().to_string(),
            detail: detail.to_string(),
        });
    }
    Ok(())
}
