use std::path::Path;
use std::process::Command;

pub(crate) fn command_available(name: &str) -> bool {
    Command::new(name)
        .arg("-version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

pub(crate) fn probe_duration(input: &str) -> Option<f64> {
    let ffprobe = std::env::var("TIMBRE_FFPROBE").unwrap_or_else(|_| "ffprobe".to_string());
    let output = Command::new(ffprobe)
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "default=noprint_wrappers=1:nokey=1",
        ])
        .arg(input)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|duration| *duration > 0.0)
}

/// Decode a media file into a float PCM WAV.
///
/// `channels` is the channel count ffmpeg mixes down to, so callers that only
/// need one track can ask for mono instead of paying for a stereo buffer.
pub(crate) fn decode_to_wav(
    input: &str,
    output: &Path,
    sample_rate: u32,
    channels: u32,
) -> Result<(), String> {
    if let Some(parent) = output.parent() {
        std::fs::create_dir_all(parent).map_err(|error| {
            format!(
                "could not create decode output folder `{}`: {error}",
                parent.display()
            )
        })?;
    }
    let ffmpeg = std::env::var("TIMBRE_FFMPEG").unwrap_or_else(|_| "ffmpeg".to_string());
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
        .map_err(|error| {
            format!("could not run ffmpeg ({ffmpeg}) to decode `{input}`: {error}")
        })?;
    if !result.status.success() {
        let stderr = String::from_utf8_lossy(&result.stderr);
        let detail = stderr.trim();
        let detail = if detail.is_empty() {
            "no ffmpeg error output"
        } else {
            detail
        };
        return Err(format!(
            "ffmpeg could not decode `{input}` to `{}`: {detail}",
            output.display()
        ));
    }
    Ok(())
}
