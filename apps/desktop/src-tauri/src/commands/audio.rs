use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager, State};
use timbre_core::cache::{decode_audio_to_cache, new_decoded_audio_temp_path};
use timbre_core::catalog::Task;
use timbre_core::settings::TimbreSettings;
use timbre_core::media::{TemporaryAudio, ffmpeg_executable};
use timbre_engine::bs_roformer::{BsRoformerModel, MUSIC_SAMPLE_RATE, MusicSeparationOptions};
use timbre_engine::edit::{EditOptions, render_edit};
use timbre_engine::mix::MixInput;
use timbre_engine::pipeline::{SAMPLE_RATE as SEPARATION_SAMPLE_RATE, SeparationOptions, separate_file};
use timbre_engine::wav::{read_wav, write_pcm16};

use crate::media::{command_available, probe_duration};
use crate::paths::{app_data_root, new_separation_run_dir};
use crate::state::AppState;

#[derive(Serialize)]
pub(crate) struct PreflightReport {
    ok: bool,
    issues: Vec<timbre_core::preflight::PreflightIssue>,
}

#[derive(Serialize)]
pub(crate) struct SeparationOutcome {
    output_dir: String,
    files: Vec<String>,
    peak_clean: f32,
}

#[derive(Serialize)]
pub(crate) struct MusicStemFile {
    label: String,
    path: String,
    peak: f32,
}

#[derive(Serialize)]
pub(crate) struct MusicSeparationOutcome {
    output_dir: String,
    files: Vec<MusicStemFile>,
    peak: f32,
}

#[derive(Deserialize)]
pub(crate) struct MixStem {
    path: String,
    gain_db: f32,
    pan: f32,
    mute: bool,
    offset_ms: f64,
}

fn create_run_output_dir(
    app: &tauri::AppHandle,
    subdir: &str,
    settings: &TimbreSettings,
    approved: &HashSet<PathBuf>,
) -> Result<PathBuf, String> {
    let output_dir = new_separation_run_dir(subdir, settings, approved)?;
    std::fs::create_dir_all(&output_dir).map_err(|error| error.to_string())?;
    // The asset protocol only serves the app's own storage. A validated custom
    // output folder is outside that scope, so grant just this run's folder.
    app.asset_protocol_scope()
        .allow_directory(&output_dir, false)
        .map_err(|error| format!("could not expose the output folder for playback: {error}"))?;
    Ok(output_dir)
}

fn emit_progress_throttled(
    app: &tauri::AppHandle,
    event: &str,
    last_percent: &mut i32,
    fraction: f32,
    stage: &str,
) {
    let percent = (fraction * 100.0).round() as i32;
    if percent != *last_percent {
        *last_percent = percent;
        let _ = app.emit(
            event,
            serde_json::json!({ "fraction": fraction, "stage": stage }),
        );
    }
}

/// Fail in a second instead of ten minutes into a separation.
#[tauri::command]
pub(crate) async fn preflight_separation(
    state: State<'_, Arc<AppState>>,
    model_id: String,
    model_path: String,
    input_path: String,
) -> Result<PreflightReport, String> {
    use timbre_core::preflight::{self, PreflightInput, PreflightIssue, Severity};

    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || {
        let catalog = state.catalog()?;
        let entry = catalog
            .find(&model_id)
            .ok_or_else(|| format!("unknown model `{model_id}`"))?;
        let mut issues = Vec::new();

        let input_exists = Path::new(&input_path).is_file();
        if !input_exists {
            issues.push(PreflightIssue {
                severity: Severity::Error,
                message: "The selected input file no longer exists.".to_string(),
            });
        }
        if !Path::new(&model_path).is_file() {
            issues.push(PreflightIssue {
                severity: Severity::Error,
                message:
                    "The selected model file is missing. Import it again from the Models page."
                        .to_string(),
            });
        }

        let ffmpeg = ffmpeg_executable();
        if !command_available(&ffmpeg) {
            issues.push(PreflightIssue {
                severity: Severity::Error,
                message: "FFmpeg was not found. Install it or set TIMBRE_FFMPEG.".to_string(),
            });
        }

        let duration = probe_duration(&input_path);
        if duration.is_none() && input_exists {
            issues.push(preflight::unknown_duration_warning());
        }

        let hardware = state.hardware();
        let duration_secs = duration.unwrap_or(0.0);
        let (workspace, required_ram_mb) = if entry.task == Task::Music4Stem {
            (
                preflight::music_separation_workspace_mb(duration_secs),
                entry
                    .requirements
                    .min_ram_mb
                    .max(preflight::music_separation_ram_mb(duration_secs)),
            )
        } else {
            (
                preflight::separation_workspace_mb(duration_secs),
                entry.requirements.min_ram_mb,
            )
        };
        issues.extend(preflight::check(PreflightInput {
            required_disk_mb: workspace.max(entry.requirements.min_free_disk_mb),
            free_disk_mb: hardware.free_disk_mb,
            required_ram_mb,
            available_ram_mb: hardware.available_ram_mb,
        }));

        Ok(PreflightReport {
            ok: !preflight::has_errors(&issues),
            issues,
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) async fn run_separation(
    app: tauri::AppHandle,
    state: State<'_, Arc<AppState>>,
    model_path: String,
    input_path: String,
) -> Result<SeparationOutcome, String> {
    let approved = state.approved_output_dirs();
    tauri::async_runtime::spawn_blocking(move || {
        let settings = TimbreSettings::load().unwrap_or_default();
        let output_dir = create_run_output_dir(&app, "separations", &settings, &approved)?;

        let temporary = TemporaryAudio::decode_in(
            &output_dir,
            "input-48k.wav",
            &input_path,
            SEPARATION_SAMPLE_RATE,
            2,
        )
        .map_err(|error| error.to_string())?;

        let mut last_percent = -1i32;
        let options = SeparationOptions {
            threads: settings.effective_threads(),
            ..SeparationOptions::default()
        };
        let result = separate_file(
            Path::new(&model_path),
            temporary.path(),
            &output_dir,
            &options,
            &mut |fraction, stage| {
                emit_progress_throttled(
                    &app,
                    "separation-progress",
                    &mut last_percent,
                    fraction,
                    stage,
                );
            },
        );
        drop(temporary);
        let result = result.map_err(|error| error.to_string())?;

        let files = result
            .output_paths()
            .iter()
            .map(|path| path.display().to_string())
            .collect();

        Ok(SeparationOutcome {
            output_dir: result.output_dir.display().to_string(),
            files,
            peak_clean: timbre_engine::wav::peak(&result.clean),
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) async fn run_music_separation(
    app: tauri::AppHandle,
    state: State<'_, Arc<AppState>>,
    model_path: String,
    input_path: String,
) -> Result<MusicSeparationOutcome, String> {
    let approved = state.approved_output_dirs();
    tauri::async_runtime::spawn_blocking(move || {
        let settings = TimbreSettings::load().unwrap_or_default();
        let threads = settings.effective_threads();
        let output_dir = create_run_output_dir(&app, "music-separations", &settings, &approved)?;

        let temporary = TemporaryAudio::decode_at(
            new_decoded_audio_temp_path(&app_data_root()),
            &input_path,
            MUSIC_SAMPLE_RATE,
            2,
        )
        .map_err(|error| error.to_string())?;
        let input = read_wav(temporary.path()).map_err(|error| error.to_string())?;
        drop(temporary);

        let mut model = BsRoformerModel::load(Path::new(&model_path), threads)
            .map_err(|error| error.to_string())?;
        let options = MusicSeparationOptions::default();
        let output_paths = [
            output_dir.join("drums.wav"),
            output_dir.join("bass.wav"),
            output_dir.join("other.wav"),
            output_dir.join("vocals.wav"),
        ];
        let mut last_percent = -1i32;
        let peaks = model
            .separate_to_files(
                &input,
                &options,
                [
                    output_paths[0].as_path(),
                    output_paths[1].as_path(),
                    output_paths[2].as_path(),
                    output_paths[3].as_path(),
                ],
                &mut |fraction, stage| {
                    emit_progress_throttled(
                        &app,
                        "music-separation-progress",
                        &mut last_percent,
                        fraction,
                        stage,
                    );
                },
            )
            .map_err(|error| error.to_string())?;

        let labels = ["Drums", "Bass", "Other", "Vocals"];
        let mut files = Vec::with_capacity(4);
        for (index, (label, path)) in labels.into_iter().zip(output_paths.iter()).enumerate() {
            files.push(MusicStemFile {
                label: label.to_string(),
                path: path.display().to_string(),
                peak: peaks[index],
            });
        }

        let peak = files.iter().map(|file| file.peak).fold(0f32, f32::max);

        Ok(MusicSeparationOutcome {
            output_dir: output_dir.display().to_string(),
            files,
            peak,
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) async fn decode_to_cached_wav(path: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let output = decode_audio_to_cache(
            &app_data_root(),
            &path,
            SEPARATION_SAMPLE_RATE,
            2,
            timbre_core::cache::MAX_DECODED_AUDIO_FILES,
        )
        .map_err(|error| error.to_string())?;
        Ok(output.display().to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) async fn render_mix(
    stems: Vec<MixStem>,
    master_gain_db: f32,
    output_path: String,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut inputs = Vec::new();
        for stem in stems {
            if stem.mute {
                continue;
            }
            let audio = read_wav(Path::new(&stem.path)).map_err(|error| error.to_string())?;
            inputs.push(MixInput {
                audio,
                gain_db: stem.gain_db,
                pan: stem.pan,
                offset_ms: stem.offset_ms,
            });
        }

        if inputs.is_empty() {
            return Err("add at least one audible stem".to_string());
        }

        let mixed =
            timbre_engine::mix::render_mix(&inputs, master_gain_db).map_err(|e| e.to_string())?;
        if let Some(parent) = Path::new(&output_path).parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        write_pcm16(Path::new(&output_path), &mixed, 1.0).map_err(|error| error.to_string())?;
        Ok(output_path)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) async fn render_editor(
    source_path: String,
    output_path: String,
    options: EditOptions,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let audio = read_wav(Path::new(&source_path)).map_err(|error| error.to_string())?;
        let edited = render_edit(&audio, &options).map_err(|error| error.to_string())?;
        if let Some(parent) = Path::new(&output_path).parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        write_pcm16(Path::new(&output_path), &edited, 1.0).map_err(|error| error.to_string())?;
        Ok(output_path)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::scratch_dir;
    use timbre_engine::wav::Audio;

    fn write_source(path: &Path) {
        let audio = Audio::from_channels(48_000, vec![vec![0.25; 480], vec![-0.25; 480]]).unwrap();
        write_pcm16(path, &audio, 1.0).unwrap();
    }

    #[test]
    fn render_mix_writes_output_and_rejects_no_audible_stems() {
        let directory = scratch_dir("render-mix");
        let source = directory.join("stem.wav");
        write_source(&source);
        let output = directory.join("mix.wav");

        let rendered = tauri::async_runtime::block_on(render_mix(
            vec![
                MixStem {
                    path: source.display().to_string(),
                    gain_db: 0.0,
                    pan: 0.0,
                    mute: false,
                    offset_ms: 0.0,
                },
                MixStem {
                    path: source.display().to_string(),
                    gain_db: 0.0,
                    pan: 0.0,
                    mute: true,
                    offset_ms: 0.0,
                },
            ],
            0.0,
            output.display().to_string(),
        ))
        .unwrap();

        assert_eq!(rendered, output.display().to_string());
        let mixed = read_wav(&output).unwrap();
        assert_eq!(mixed.sample_rate(), 48_000);
        assert_eq!(mixed.frame_count(), 480);

        let error = tauri::async_runtime::block_on(render_mix(
            Vec::new(),
            0.0,
            directory.join("empty.wav").display().to_string(),
        ))
        .unwrap_err();
        assert!(error.contains("at least one audible stem"), "{error}");
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn render_editor_trims_source_and_surfaces_missing_input() {
        let directory = scratch_dir("render-editor");
        let source = directory.join("source.wav");
        write_source(&source);
        let output = directory.join("edited.wav");
        let options = EditOptions {
            trim_start: 0.0,
            trim_end: 0.005,
            fade_in: 0.001,
            fade_out: 0.001,
            gain_db: 0.0,
        };

        let rendered = tauri::async_runtime::block_on(render_editor(
            source.display().to_string(),
            output.display().to_string(),
            options,
        ))
        .unwrap();

        assert_eq!(rendered, output.display().to_string());
        let edited = read_wav(&output).unwrap();
        assert_eq!(edited.sample_rate(), 48_000);
        assert_eq!(edited.frame_count(), 240);

        let error = tauri::async_runtime::block_on(render_editor(
            directory.join("missing.wav").display().to_string(),
            directory.join("missing-out.wav").display().to_string(),
            options,
        ))
        .unwrap_err();
        assert!(!error.is_empty());
        let _ = std::fs::remove_dir_all(&directory);
    }
}
