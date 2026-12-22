use std::path::Path;
use std::sync::Arc;

use tauri::{Emitter, State};
use timbre_asr::{
    LanguageHint, TranscribeModel, TranscribeOptions, Transcript, CHANNELS as TRANSCRIBE_CHANNELS,
    SAMPLE_RATE as TRANSCRIBE_SAMPLE_RATE,
};
use timbre_core::store::settings::TimbreSettings;
use timbre_engine::wav::Audio;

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

#[allow(clippy::too_many_arguments)]
fn run_transcription_pipeline<M, D, L, T, P>(
    model_path: &Path,
    input_path: &str,
    language: Option<String>,
    threads: usize,
    decode: D,
    load: L,
    transcribe: T,
    emit: &mut P,
) -> Result<Transcript, String>
where
    D: FnOnce(&str, u32, u32) -> Result<Audio, String>,
    L: FnOnce(&Path, usize) -> Result<M, String>,
    T: FnOnce(&M, &Audio, &TranscribeOptions) -> Result<Transcript, String>,
    P: FnMut(f32, &str),
{
    // The backend wants 16 kHz mono PCM, so decode the source once into a
    // temporary WAV and read it into memory; timbre-asr validates the format.
    let decoded = decode(input_path, TRANSCRIBE_SAMPLE_RATE, TRANSCRIBE_CHANNELS)?;
    emit(0.05, STAGE_LOADING_MODEL);

    let language = parse_language_option(language)?;
    let model = load(model_path, threads)?;

    emit(0.15, STAGE_TRANSCRIBING);
    let options = TranscribeOptions { language };
    let transcript = transcribe(&model, &decoded, &options)?;
    emit(1.0, STAGE_DONE);
    Ok(transcript)
}

fn finalize_transcription<E>(
    result: Result<Transcript, String>,
    emit: &mut impl FnMut(f32, &str),
) -> std::result::Result<Transcript, E>
where
    E: From<String>,
{
    if let Err(error) = &result {
        emit(0.0, STAGE_FAILED);
        return Err(E::from(error.clone()));
    }
    result.map_err(E::from)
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
    run_transcription_pipeline(
        &model_path,
        input_path,
        language,
        threads,
        decode_to_audio,
        |path, threads| TranscribeModel::load(path, threads).map_err(|error| error.to_string()),
        |model, audio, options| {
            model
                .transcribe(audio, options)
                .map_err(|error| error.to_string())
        },
        &mut |fraction, stage| emit_transcription_progress(app, fraction, stage),
    )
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
        finalize_transcription::<String>(result, &mut |fraction, stage| {
            emit_transcription_progress(&app, fraction, stage)
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use timbre_asr::{TranscriptLanguage, TranscriptSegment};

    fn sample_transcript(text: &str) -> Transcript {
        Transcript {
            language: TranscriptLanguage::Auto,
            segments: vec![TranscriptSegment {
                start: 0.0,
                end: 1.0,
                text: text.to_string(),
            }],
            text: text.to_string(),
        }
    }

    #[test]
    fn transcription_pipeline_emits_progress_and_parses_language_before_model_load() {
        let rate = Cell::new(0);
        let channels = Cell::new(0);
        let threads_seen = Cell::new(0);
        let mut events = Vec::new();
        let transcript = run_transcription_pipeline(
            Path::new("/models/test.gguf"),
            "/tmp/input.wav",
            Some("ar".to_string()),
            4,
            |input, sample_rate, channel_count| {
                assert_eq!(input, "/tmp/input.wav");
                rate.set(sample_rate);
                channels.set(channel_count);
                Audio::from_channels(sample_rate, vec![vec![0.0; 8]])
                    .map_err(|error| error.to_string())
            },
            |path, threads| {
                assert_eq!(path, Path::new("/models/test.gguf"));
                threads_seen.set(threads);
                Ok(())
            },
            |_: &(), _audio, options| {
                assert!(matches!(options.language, LanguageHint::Code(_)));
                Ok(sample_transcript("مرحبا"))
            },
            &mut |fraction, stage| events.push((fraction, stage.to_string())),
        )
        .unwrap();

        assert_eq!(transcript.text, "مرحبا");
        assert_eq!(rate.get(), TRANSCRIBE_SAMPLE_RATE);
        assert_eq!(channels.get(), TRANSCRIBE_CHANNELS);
        assert_eq!(threads_seen.get(), 4);
        assert_eq!(
            events,
            vec![
                (0.05, STAGE_LOADING_MODEL.to_string()),
                (0.15, STAGE_TRANSCRIBING.to_string()),
                (1.0, STAGE_DONE.to_string()),
            ]
        );
    }

    #[test]
    fn transcription_pipeline_reports_decode_and_language_failures_without_success_events() {
        let mut events = Vec::new();
        let result = run_transcription_pipeline(
            Path::new("/models/test.gguf"),
            "/tmp/input.wav",
            None,
            4,
            |_, _, _| Err("decode failed".to_string()),
            |_, _| Ok::<(), String>(()),
            |_: &(), _: &Audio, _: &TranscribeOptions| Ok(sample_transcript("")),
            &mut |fraction, stage| events.push((fraction, stage.to_string())),
        );
        assert_eq!(result.unwrap_err(), "decode failed");
        assert!(events.is_empty());

        let result = run_transcription_pipeline(
            Path::new("/models/test.gguf"),
            "/tmp/input.wav",
            Some("invalid-language".to_string()),
            4,
            |_, rate, _| {
                Audio::from_channels(rate, vec![vec![0.0; 8]]).map_err(|error| error.to_string())
            },
            |_, _| Ok::<(), String>(()),
            |_: &(), _: &Audio, _: &TranscribeOptions| Ok(sample_transcript("")),
            &mut |fraction, stage| events.push((fraction, stage.to_string())),
        );
        assert!(result.unwrap_err().contains("language"));
        assert_eq!(events, vec![(0.05, STAGE_LOADING_MODEL.to_string())]);
    }

    #[test]
    fn transcription_failure_is_emitted_once_and_success_adds_no_failure_event() {
        let mut events = Vec::new();
        let failed = finalize_transcription::<String>(
            Err("model load failed".to_string()),
            &mut |fraction, stage| events.push((fraction, stage.to_string())),
        );
        assert_eq!(failed.unwrap_err(), "model load failed");
        assert_eq!(events, vec![(0.0, STAGE_FAILED.to_string())]);

        let mut events = Vec::new();
        let succeeded = finalize_transcription::<String>(
            Ok(sample_transcript("done")),
            &mut |fraction, stage| events.push((fraction, stage.to_string())),
        );
        assert_eq!(succeeded.unwrap().text, "done");
        assert!(events.is_empty());
    }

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
