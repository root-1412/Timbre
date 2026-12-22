use std::path::Path;

use tauri::Emitter;
use timbre_core::cache::new_decoded_audio_temp_path;
use timbre_core::media::TemporaryAudio;
use timbre_asr::{CHANNELS as TRANSCRIBE_CHANNELS, SAMPLE_RATE as TRANSCRIBE_SAMPLE_RATE};
use timbre_core::settings::TimbreSettings;

use crate::paths::app_data_root;

/// Progress stages reported with the `transcription-progress` event.
const STAGE_LOADING_MODEL: &str = "Loading model";
const STAGE_TRANSCRIBING: &str = "Transcribing";
const STAGE_DONE: &str = "Done";
const STAGE_FAILED: &str = "Failed";

/// Emit one `transcription-progress` event for the transcribe view.
fn emit_transcription_progress(app: &tauri::AppHandle, fraction: f32, stage: &str) {
    let _ = app.emit(
        "transcription-progress",
        serde_json::json!({ "fraction": fraction, "stage": stage }),
    );
}

/// Transcribe a media file locally and return the timestamped transcript.
///
/// The heavy work runs on a blocking worker so the UI keeps painting: the
/// file is decoded to 16 kHz, mixed down to mono, and handed to the local
/// Cohere model. Progress is reported with the `transcription-progress` event.
#[tauri::command]
pub(crate) async fn transcribe_audio(
    app: tauri::AppHandle,
    model_path: String,
    input_path: String,
    language: Option<String>,
) -> Result<timbre_asr::Transcript, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let settings = TimbreSettings::load().unwrap_or_default();
        let threads = settings.effective_threads();

        // The backend wants 16 kHz mono PCM, so decode the source once into
        // the cache as a single track; timbre-asr validates the format.
        let temporary = match TemporaryAudio::decode_at(
            new_decoded_audio_temp_path(&app_data_root()),
            &input_path,
            TRANSCRIBE_SAMPLE_RATE,
            TRANSCRIBE_CHANNELS,
        ) {
            Ok(audio) => audio,
            Err(error) => {
                emit_transcription_progress(&app, 0.0, STAGE_FAILED);
                return Err(error.to_string());
            }
        };
        let decoded = match timbre_engine::wav::read_wav(temporary.path()) {
            Ok(audio) => audio,
            Err(error) => {
                drop(temporary);
                emit_transcription_progress(&app, 0.0, STAGE_FAILED);
                return Err(error.to_string());
            }
        };
        drop(temporary);
        emit_transcription_progress(&app, 0.05, STAGE_LOADING_MODEL);
        let model = match timbre_asr::TranscribeModel::load(Path::new(&model_path), threads) {
            Ok(model) => model,
            Err(error) => {
                emit_transcription_progress(&app, 0.05, STAGE_FAILED);
                return Err(error.to_string());
            }
        };

        emit_transcription_progress(&app, 0.15, STAGE_TRANSCRIBING);
        let options = timbre_asr::TranscribeOptions {
            // A blank language means "let the model decide", like `None`.
            language: language
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty()),
        };
        match model.transcribe(&decoded, &options) {
            Ok(transcript) => {
                emit_transcription_progress(&app, 1.0, STAGE_DONE);
                Ok(transcript)
            }
            Err(error) => {
                emit_transcription_progress(&app, 0.15, STAGE_FAILED);
                Err(error.to_string())
            }
        }
    })
    .await
    .map_err(|error| error.to_string())?
}
