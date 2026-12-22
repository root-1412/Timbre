use timbre_core::media::cache::new_decoded_audio_temp_path;
use timbre_core::media::TemporaryAudio;
use timbre_core::store::paths::app_data_root_or_temp;
use timbre_engine::wav::{read_wav, Audio};

/// Decode a media file through FFmpeg into one temporary WAV, read it into the
/// engine audio buffer, then remove the temporary file on drop.
pub(crate) fn decode_to_audio(
    input_path: &str,
    sample_rate: u32,
    channels: u32,
) -> Result<Audio, String> {
    let temporary = TemporaryAudio::decode_at(
        new_decoded_audio_temp_path(&app_data_root_or_temp()),
        input_path,
        sample_rate,
        channels,
    )
    .map_err(|error| error.to_string())?;
    read_wav(temporary.path()).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_to_audio_reports_a_missing_input() {
        let error = decode_to_audio("/definitely/missing-timbre-input.wav", 16_000, 1)
            .expect_err("a missing input should fail to decode");
        assert!(!error.is_empty());
    }
}
