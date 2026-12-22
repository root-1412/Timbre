use std::sync::Arc;

use tauri::{Emitter, State};
use timbre_asr::{
    LanguageHint, TranscribeModel, TranscribeOptions, Transcript, CHANNELS as TRANSCRIBE_CHANNELS,
    SAMPLE_RATE as TRANSCRIBE_SAMPLE_RATE,
};
use timbre_core::settings::TimbreSettings;

use crate::media::decode_to_audio;
use crate::state::AppState;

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

fn parse_language_option(language: Option<String>) -> Result<LanguageHint, String> {
    match language.as_deref() {
        Some(value) if !value.trim().is_empty() && !value.trim().eq_ignore_ascii_case("auto") => {
            LanguageHint::parse(value).map_err(|error| error.to_string())
        }
        _ => Ok(LanguageHint::Auto),
    }
}

fn transcribe_inner(
    app: &tauri::AppHandle,
    state: &AppState,
    model_id: &str,
    input_path: &str,
    language: Option<String>,
) -> Result<Transcript, String> {
    let (model_path, _entry) = state.installed_model(model_id)?;
    let settings = TimbreSettings::load().unwrap_or_default();
    let threads = settings.effective_threads();

    // The backend wants 16 kHz mono PCM, so decode the source once into a
    // temporary WAV and read it into memory; timbre-asr validates the format.
    let decoded = decode_to_audio(input_path, TRANSCRIBE_SAMPLE_RATE, TRANSCRIBE_CHANNELS)?;
    emit_transcription_progress(app, 0.05, STAGE_LOADING_MODEL);

    let language = parse_language_option(language)?;
    let model = TranscribeModel::load(&model_path, threads).map_err(|error| error.to_string())?;

    emit_transcription_progress(app, 0.15, STAGE_TRANSCRIBING);
    let options = TranscribeOptions { language };
    let transcript = model
        .transcribe(&decoded, &options)
        .map_err(|error| error.to_string())?;
    emit_transcription_progress(app, 1.0, STAGE_DONE);
    Ok(transcript)
}

/// Transcribe a media file locally and return the timestamped transcript.
///
/// The heavy work runs on a blocking worker so the UI keeps painting: the
/// file is decoded to 16 kHz, mixed down to mono, and handed to the local
/// Cohere model. Progress is reported with the `transcription-progress` event.
#[tauri::command]
pub(crate) async fn transcribe_audio(
    app: tauri::AppHandle,
    state: State<'_, Arc<AppState>>,
    model_id: String,
    input_path: String,
    language: Option<String>,
) -> Result<Transcript, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || {
        let result = transcribe_inner(&app, &state, &model_id, &input_path, language);
        if result.is_err() {
            emit_transcription_progress(&app, 0.0, STAGE_FAILED);
        }
        result
    })
    .await
    .map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_blank_and_auto_languages_mean_auto_detect() {
        assert!(matches!(
            parse_language_option(None).unwrap(),
            LanguageHint::Auto
        ));
        assert!(matches!(
            parse_language_option(Some("  ".to_string())).unwrap(),
            LanguageHint::Auto
        ));
        assert!(matches!(
            parse_language_option(Some("auto".to_string())).unwrap(),
            LanguageHint::Auto
        ));
    }

    #[test]
    fn language_codes_are_parsed_and_invalid_values_rejected() {
        let parsed = parse_language_option(Some("ar".to_string())).unwrap();
        assert!(matches!(parsed, LanguageHint::Code(_)));
        assert!(parse_language_option(Some("not-a-language".to_string())).is_err());
    }
}
