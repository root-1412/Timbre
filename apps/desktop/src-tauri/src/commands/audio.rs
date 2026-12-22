use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager, State};
use timbre_core::catalog::Task;
use timbre_core::media::cache::decode_audio_to_cache;
use timbre_core::media::{command_available, ffmpeg_executable, probe_duration, TemporaryAudio};
use timbre_core::store::paths::app_data_root_or_temp;
use timbre_core::store::settings::TimbreSettings;
use timbre_engine::bs_roformer::{MusicSeparationOptions, MUSIC_SAMPLE_RATE};
use timbre_engine::edit::{render_edit as engine_render_edit, EditOptions};
use timbre_engine::mix::MixInput;
use timbre_engine::pipeline::{
    separate_file, separate_music_file, SeparationOptions, SAMPLE_RATE as SEPARATION_SAMPLE_RATE,
};
use timbre_engine::wav::{read_wav, write_pcm16};

use crate::media::decode_to_audio;
use crate::paths::{new_separation_run_dir, validate_output_file_path};
use crate::state::AppState;

#[derive(Serialize)]
pub(crate) struct PreflightReport {
    ok: bool,
    issues: Vec<timbre_core::catalog::preflight::PreflightIssue>,
}

#[derive(Serialize)]
pub(crate) struct SeparationFile {
    label: String,
    path: String,
    peak: f32,
}

#[derive(Serialize)]
pub(crate) struct SeparationOutcome {
    output_dir: String,
    files: Vec<SeparationFile>,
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

/// Required disk workspace and RAM for a separation task and duration.
fn preflight_requirements(
    task: Task,
    min_ram_mb: u64,
    min_free_disk_mb: u64,
    duration_secs: f64,
) -> (u64, u64) {
    use timbre_core::catalog::preflight;
    let (workspace, required_ram_mb) = if task == Task::Music4Stem {
        (
            preflight::music_separation_workspace_mb(duration_secs),
            min_ram_mb.max(preflight::music_separation_ram_mb(duration_secs)),
        )
    } else {
        (
            preflight::separation_workspace_mb(duration_secs),
            min_ram_mb.max(preflight::clean_separation_ram_mb(duration_secs)),
        )
    };
    (workspace.max(min_free_disk_mb), required_ram_mb)
}

/// Fail in a second instead of ten minutes into a separation.
#[tauri::command]
pub(crate) async fn preflight_separation(
    state: State<'_, Arc<AppState>>,
    model_id: String,
    input_path: String,
) -> Result<PreflightReport, String> {
    use timbre_core::catalog::preflight::{self, PreflightInput, PreflightIssue, Severity};

    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || {
        let (model_path, entry) = state.installed_model(&model_id)?;
        let mut issues = Vec::new();

        let input_exists = Path::new(&input_path).is_file();
        if !input_exists {
            issues.push(PreflightIssue {
                severity: Severity::Error,
                message: "The selected input file no longer exists.".to_string(),
            });
        }
        if !model_path.is_file() {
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

        let duration = probe_duration(&input_path).ok();
        if duration.is_none() && input_exists {
            issues.push(preflight::unknown_duration_warning());
        }

        let hardware = state.hardware();
        let duration_secs = duration.unwrap_or(0.0);
        let (required_disk_mb, required_ram_mb) = preflight_requirements(
            entry.task,
            entry.requirements.min_ram_mb,
            entry.requirements.min_free_disk_mb,
            duration_secs,
        );
        issues.extend(preflight::check(PreflightInput {
            required_disk_mb,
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
    model_id: String,
    input_path: String,
) -> Result<SeparationOutcome, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || {
        let (model_path, _entry) = state.installed_model(&model_id)?;
        let settings = TimbreSettings::load().unwrap_or_default();
        let approved = state.approved_output_dirs();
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
            &model_path,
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

        let labels = ["Dialogue", "Music", "Effects", "Clean"];
        let peaks = [
            timbre_engine::wav::peak(&result.dialogue),
            timbre_engine::wav::peak(&result.music),
            timbre_engine::wav::peak(&result.effects),
            timbre_engine::wav::peak(&result.clean),
        ];
        let files: Vec<SeparationFile> = labels
            .into_iter()
            .zip(result.output_paths())
            .zip(peaks)
            .map(|((label, path), peak)| SeparationFile {
                label: label.to_string(),
                path: path.display().to_string(),
                peak,
            })
            .collect();
        let peak = files.iter().map(|file| file.peak).fold(0f32, f32::max);

        Ok(SeparationOutcome {
            output_dir: result.output_dir.display().to_string(),
            files,
            peak,
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) async fn run_music_separation(
    app: tauri::AppHandle,
    state: State<'_, Arc<AppState>>,
    model_id: String,
    input_path: String,
) -> Result<SeparationOutcome, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || {
        let (model_path, _entry) = state.installed_model(&model_id)?;
        let settings = TimbreSettings::load().unwrap_or_default();
        let threads = settings.effective_threads();
        let approved = state.approved_output_dirs();
        let output_dir = create_run_output_dir(&app, "music-separations", &settings, &approved)?;

        let input = decode_to_audio(&input_path, MUSIC_SAMPLE_RATE, 2)?;
        let options = MusicSeparationOptions::default();
        let mut last_percent = -1i32;
        let result = separate_music_file(
            &model_path,
            &input,
            &output_dir,
            threads,
            &options,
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

        let timbre_engine::pipeline::MusicSeparationResult {
            output_dir: result_dir,
            output_paths,
            peaks,
        } = result;
        let labels = ["Drums", "Bass", "Other", "Vocals"];
        let files: Vec<SeparationFile> = labels
            .into_iter()
            .zip(output_paths)
            .zip(peaks)
            .map(|((label, path), peak)| SeparationFile {
                label: label.to_string(),
                path: path.display().to_string(),
                peak,
            })
            .collect();
        let peak = files.iter().map(|file| file.peak).fold(0f32, f32::max);

        Ok(SeparationOutcome {
            output_dir: result_dir.display().to_string(),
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
            &app_data_root_or_temp(),
            &path,
            SEPARATION_SAMPLE_RATE,
            2,
            timbre_core::media::cache::MAX_DECODED_AUDIO_FILES,
        )
        .map_err(|error| error.to_string())?;
        Ok(output.display().to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

fn render_mix_sync(
    stems: Vec<MixStem>,
    master_gain_db: f32,
    output_path: &str,
    approved_dirs: &HashSet<PathBuf>,
    approved_files: &HashSet<PathBuf>,
) -> Result<String, String> {
    let target = validate_output_file_path(output_path, approved_dirs, approved_files)?;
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
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    write_pcm16(&target, &mixed, 1.0).map_err(|error| error.to_string())?;
    Ok(target.display().to_string())
}

#[tauri::command]
pub(crate) async fn render_mix(
    state: State<'_, Arc<AppState>>,
    stems: Vec<MixStem>,
    master_gain_db: f32,
    output_path: String,
) -> Result<String, String> {
    let approved_dirs = state.approved_output_dirs();
    let approved_files = state.approved_output_files();
    tauri::async_runtime::spawn_blocking(move || {
        render_mix_sync(
            stems,
            master_gain_db,
            &output_path,
            &approved_dirs,
            &approved_files,
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

fn render_edit_sync(
    source_path: &str,
    output_path: &str,
    options: &EditOptions,
    approved_dirs: &HashSet<PathBuf>,
    approved_files: &HashSet<PathBuf>,
) -> Result<String, String> {
    let target = validate_output_file_path(output_path, approved_dirs, approved_files)?;
    let audio = read_wav(Path::new(source_path)).map_err(|error| error.to_string())?;
    let edited = engine_render_edit(&audio, options).map_err(|error| error.to_string())?;
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    write_pcm16(&target, &edited, 1.0).map_err(|error| error.to_string())?;
    Ok(target.display().to_string())
}

#[tauri::command]
pub(crate) async fn render_edit(
    state: State<'_, Arc<AppState>>,
    source_path: String,
    output_path: String,
    options: EditOptions,
) -> Result<String, String> {
    let approved_dirs = state.approved_output_dirs();
    let approved_files = state.approved_output_files();
    tauri::async_runtime::spawn_blocking(move || {
        render_edit_sync(
            &source_path,
            &output_path,
            &options,
            &approved_dirs,
            &approved_files,
        )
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

    fn approved_dir(dir: &Path) -> HashSet<PathBuf> {
        HashSet::from([std::fs::canonicalize(dir).unwrap()])
    }

    #[test]
    fn preflight_requirements_scale_ram_for_clean_and_music_separations() {
        let (clean_disk, clean_ram) = preflight_requirements(Task::CleanMedia, 2_560, 128, 600.0);
        assert_eq!(clean_disk, 512 + (600.0 * 1.92f64).ceil() as u64);
        assert_eq!(clean_ram, 2_822);

        let (music_disk, music_ram) = preflight_requirements(Task::Music4Stem, 256, 256, 600.0);
        assert_eq!(music_disk, 512 + (600.0 * 2.5f64).ceil() as u64);
        assert_eq!(music_ram, 752);
        let (_, floor_ram) = preflight_requirements(Task::Music4Stem, 4_096, 256, 600.0);
        assert_eq!(floor_ram, 4_096);

        let (_, long_clean_ram) = preflight_requirements(Task::CleanMedia, 2_560, 128, 36_000.0);
        assert!(long_clean_ram > 4_096);
    }

    #[test]
    fn render_mix_writes_output_and_rejects_no_audible_stems() {
        let directory = scratch_dir("render-mix");
        let source = directory.join("stem.wav");
        write_source(&source);
        let output = directory.join("mix.wav");
        let approved = approved_dir(&directory);
        let no_files = HashSet::new();

        let rendered = render_mix_sync(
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
            &output.display().to_string(),
            &approved,
            &no_files,
        )
        .unwrap();

        assert_eq!(rendered, output.display().to_string());
        let mixed = read_wav(&output).unwrap();
        assert_eq!(mixed.sample_rate(), 48_000);
        assert_eq!(mixed.frame_count(), 480);

        let error = render_mix_sync(
            Vec::new(),
            0.0,
            &directory.join("empty.wav").display().to_string(),
            &approved,
            &no_files,
        )
        .unwrap_err();
        assert!(error.contains("at least one audible stem"), "{error}");

        let rejected = render_mix_sync(
            vec![MixStem {
                path: source.display().to_string(),
                gain_db: 0.0,
                pan: 0.0,
                mute: false,
                offset_ms: 0.0,
            }],
            0.0,
            &directory.join("unapproved.wav").display().to_string(),
            &HashSet::new(),
            &no_files,
        )
        .unwrap_err();
        assert!(rejected.contains("refusing to write"), "{rejected}");
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn render_edit_trims_source_and_surfaces_missing_input() {
        let directory = scratch_dir("render-editor");
        let source = directory.join("source.wav");
        write_source(&source);
        let output = directory.join("edited.wav");
        let approved = approved_dir(&directory);
        let no_files = HashSet::new();
        let options = EditOptions {
            trim_start: 0.0,
            trim_end: 0.005,
            fade_in: 0.001,
            fade_out: 0.001,
            gain_db: 0.0,
        };

        let rendered = render_edit_sync(
            &source.display().to_string(),
            &output.display().to_string(),
            &options,
            &approved,
            &no_files,
        )
        .unwrap();

        assert_eq!(rendered, output.display().to_string());
        let edited = read_wav(&output).unwrap();
        assert_eq!(edited.sample_rate(), 48_000);
        assert_eq!(edited.frame_count(), 240);

        let error = render_edit_sync(
            &directory.join("missing.wav").display().to_string(),
            &directory.join("missing-out.wav").display().to_string(),
            &options,
            &approved,
            &no_files,
        )
        .unwrap_err();
        assert!(!error.is_empty());
        let _ = std::fs::remove_dir_all(&directory);
    }
}
