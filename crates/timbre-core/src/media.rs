//! Media helpers that shell out to external tools.

use std::path::{Path, PathBuf};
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
    #[error("could not finalize decoded audio `{path}`: {source}")]
    Finalize {
        path: String,
        #[source]
        source: std::io::Error,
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
    decode_to_wav_with(&ffmpeg_executable(), input, output, sample_rate, channels)
}

fn decode_to_wav_with(
    ffmpeg: &str,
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
    let result = Command::new(ffmpeg)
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
            ffmpeg: ffmpeg.to_string(),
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

/// A decoded WAV file that is removed on drop unless persisted elsewhere.
pub struct TemporaryAudio {
    path: PathBuf,
}

impl TemporaryAudio {
    /// Decode `input` to `path`, removing partial output on any failure.
    ///
    /// # Errors
    /// Returns [`MediaError`] when FFmpeg fails or the directory cannot be
    /// created.
    pub fn decode_at(
        path: PathBuf,
        input: &str,
        sample_rate: u32,
        channels: u32,
    ) -> Result<Self, MediaError> {
        Self::decode_with(&ffmpeg_executable(), path, input, sample_rate, channels)
    }

    fn decode_with(
        ffmpeg: &str,
        path: PathBuf,
        input: &str,
        sample_rate: u32,
        channels: u32,
    ) -> Result<Self, MediaError> {
        let audio = Self { path };
        decode_to_wav_with(ffmpeg, input, &audio.path, sample_rate, channels)?;
        Ok(audio)
    }

    /// Decode `input` to `directory/file_name`, removing partial output on any
    /// failure.
    ///
    /// # Errors
    /// Returns [`MediaError`] when FFmpeg fails or the directory cannot be
    /// created.
    pub fn decode_in(
        directory: &Path,
        file_name: &str,
        input: &str,
        sample_rate: u32,
        channels: u32,
    ) -> Result<Self, MediaError> {
        Self::decode_at(directory.join(file_name), input, sample_rate, channels)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Atomically move the decoded file to `destination`.
    ///
    /// # Errors
    /// Returns [`MediaError::Finalize`] when the rename fails; the temporary
    /// file is still removed on drop.
    pub fn persist(self, destination: &Path) -> Result<(), MediaError> {
        crate::atomic::replace_file(&self.path, destination).map_err(|source| {
            MediaError::Finalize {
                path: destination.display().to_string(),
                source,
            }
        })
    }
}

impl Drop for TemporaryAudio {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temporary_audio_removes_file_on_drop() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("decoded.tmp.wav");
        std::fs::write(&path, b"partial").unwrap();
        {
            let temporary = TemporaryAudio { path: path.clone() };
            assert!(temporary.path().is_file());
        }
        assert!(!path.exists());
    }

    #[test]
    fn persist_failure_removes_temporary_file() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("decoded.tmp.wav");
        std::fs::write(&source, b"decoded").unwrap();
        let blocker = directory.path().join("blocker");
        std::fs::write(&blocker, b"not a directory").unwrap();
        let destination = blocker.join("final.wav");
        let temporary = TemporaryAudio { path: source.clone() };

        let error = temporary.persist(&destination).unwrap_err();

        assert!(matches!(error, MediaError::Finalize { .. }));
        assert!(!source.exists());
    }

    #[cfg(unix)]
    #[test]
    fn failing_ffmpeg_removes_partial_output_and_reports_stderr() {
        use std::os::unix::fs::PermissionsExt;

        let directory = tempfile::tempdir().unwrap();
        let script = directory.path().join("fake-ffmpeg.sh");
        std::fs::write(
            &script,
            "#!/bin/sh\nfor last do :; done\nprintf partial > \"$last\"\necho 'decode boom' >&2\nexit 1\n",
        )
        .unwrap();
        let mut permissions = std::fs::metadata(&script).unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&script, permissions).unwrap();
        let output = directory.path().join("decoded.tmp.wav");

        let error = TemporaryAudio::decode_with(
            script.to_str().unwrap(),
            output.clone(),
            "input.wav",
            48_000,
            2,
        )
        .err()
        .expect("decode should fail");

        assert!(error.to_string().contains("decode boom"), "{error}");
        assert!(!output.exists());
    }
}
