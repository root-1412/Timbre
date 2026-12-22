//! End-to-end Bandit v2 separation.
//!
//! The pipeline processes stereo audio in overlapping chunks (6 s with 1 s
//! overlap by default), runs the model per channel, reconstructs dialogue,
//! music and effects, and writes WAV files.

use std::path::{Path, PathBuf};

use crate::bandit::BanditModel;
use crate::bs_roformer::{BsRoformerModel, MUSIC_SAMPLE_RATE, MusicSeparationOptions};
use crate::error::{Context, EngineError, Result};
use crate::stft::{Stft, fade_window};
use crate::wav::{self, Audio};

pub const SAMPLE_RATE: u32 = 48_000;

/// Musical stem file names in BS-RoFormer output order: drums, bass, other, vocals.
pub const MUSIC_STEM_FILES: [&str; 4] = ["drums.wav", "bass.wav", "other.wav", "vocals.wav"];

#[derive(Debug)]
pub struct MusicSeparationResult {
    pub output_dir: PathBuf,
    pub output_paths: [PathBuf; 4],
    pub peaks: [f32; 4],
}

/// Separate 44.1 kHz music into drums, bass, other and vocals WAV files.
///
/// This owns model loading, output naming and writing so every shell shares
/// the same music-separation pipeline.
///
/// # Errors
/// Returns [`EngineError`] when the audio is not 44.1 kHz stereo-capable,
/// the model cannot be loaded, inference fails, or the output directory or
/// stems cannot be written.
pub fn separate_music_file<F>(
    model_path: &Path,
    input: &Audio,
    output_dir: &Path,
    threads: usize,
    options: &MusicSeparationOptions,
    progress: &mut F,
) -> Result<MusicSeparationResult>
where
    F: FnMut(f32, &str),
{
    if input.sample_rate() != MUSIC_SAMPLE_RATE {
        return Err(EngineError::UnsupportedSampleRate {
            model: "BS-RoFormer",
            expected_label: "44.1 kHz",
            expected: MUSIC_SAMPLE_RATE,
            actual: input.sample_rate(),
        });
    }
    std::fs::create_dir_all(output_dir)
        .with_context(|| format!("could not create {}", output_dir.display()))?;
    let output_paths: [PathBuf; 4] =
        std::array::from_fn(|index| output_dir.join(MUSIC_STEM_FILES[index]));
    let mut model = BsRoformerModel::load(model_path, threads)?;
    let peaks = model.separate_to_files(
        input,
        options,
        [
            output_paths[0].as_path(),
            output_paths[1].as_path(),
            output_paths[2].as_path(),
            output_paths[3].as_path(),
        ],
        progress,
    )?;
    Ok(MusicSeparationResult {
        output_dir: output_dir.to_path_buf(),
        output_paths,
        peaks,
    })
}

#[derive(Debug, Clone)]
pub struct SeparationOptions {
    pub threads: usize,
    pub chunk_seconds: f64,
    pub overlap_seconds: f64,
}

impl Default for SeparationOptions {
    fn default() -> Self {
        SeparationOptions {
            threads: 4,
            chunk_seconds: 6.0,
            overlap_seconds: 1.0,
        }
    }
}

#[derive(Debug)]
pub struct SeparationResult {
    pub dialogue: Audio,
    pub music: Audio,
    pub effects: Audio,
    pub clean: Audio,
    pub output_dir: PathBuf,
    pub dialogue_path: PathBuf,
    pub music_path: PathBuf,
    pub effects_path: PathBuf,
    pub clean_path: PathBuf,
}

impl SeparationResult {
    /// Written stem paths in dialogue, music, effects, clean order.
    pub fn output_paths(&self) -> [&Path; 4] {
        [
            &self.dialogue_path,
            &self.music_path,
            &self.effects_path,
            &self.clean_path,
        ]
    }
}

/// Separate a 48 kHz WAV into dialogue, music, effects and a clean mix.
///
/// `progress` receives `(fraction, stage)` as work advances.
///
/// # Errors
/// Returns [`EngineError`] if the input is not 48 kHz audio, the separation
/// options are invalid, the model cannot be loaded, inference fails, or the
/// resulting stems cannot be written to `output_dir`.
pub fn separate_file<F>(
    model_path: &Path,
    input_path: &Path,
    output_dir: &Path,
    options: &SeparationOptions,
    progress: &mut F,
) -> Result<SeparationResult>
where
    F: FnMut(f32, &str),
{
    let input = wav::read_wav(input_path)
        .with_context(|| format!("could not read {}", input_path.display()))?;
    if input.sample_rate() != SAMPLE_RATE {
        return Err(EngineError::UnsupportedSampleRate {
            model: "Bandit",
            expected_label: "48 kHz",
            expected: SAMPLE_RATE,
            actual: input.sample_rate(),
        });
    }

    let stereo = input.to_stereo()?;
    let channels = stereo.channel_count();
    let stft = Stft::new(2048, 512);
    let chunk = (options.chunk_seconds * SAMPLE_RATE as f64).round() as usize;
    let overlap = (options.overlap_seconds * SAMPLE_RATE as f64).round() as usize;
    if chunk == 0 || overlap >= chunk {
        return Err(EngineError::InvalidOptions(
            "overlap must be smaller than the chunk size".into(),
        ));
    }

    let mut model = BanditModel::load(model_path, options.threads)?;

    let mut dialogue_channels = Vec::with_capacity(channels);
    let mut music_channels = Vec::with_capacity(channels);
    let mut effects_channels = Vec::with_capacity(channels);

    for (channel_index, source) in stereo.channels().iter().enumerate() {
        let (dialogue, music, effects) = separate_channel(
            &stft,
            source,
            chunk,
            overlap,
            &mut |fraction, stage| {
                let overall = (channel_index as f32 + fraction) / channels as f32;
                progress(overall, stage);
            },
            |spec| model.predict_masks(spec, stft.model_scale()),
        )?;
        dialogue_channels.push(dialogue);
        music_channels.push(music);
        effects_channels.push(effects);
    }

    let dialogue = Audio::from_channels(SAMPLE_RATE, dialogue_channels)?;
    let music = Audio::from_channels(SAMPLE_RATE, music_channels)?;
    let effects = Audio::from_channels(SAMPLE_RATE, effects_channels)?;
    finish_separation(output_dir, dialogue, music, effects)
}

fn finish_separation(
    output_dir: &Path,
    dialogue: Audio,
    music: Audio,
    effects: Audio,
) -> Result<SeparationResult> {
    let clean_channels: Vec<Vec<f32>> = dialogue
        .channels()
        .iter()
        .zip(effects.channels().iter())
        .map(|(dialogue, effects)| {
            dialogue
                .iter()
                .zip(effects.iter())
                .map(|(voice, effects)| voice + effects)
                .collect()
        })
        .collect();
    let clean = Audio::from_channels(SAMPLE_RATE, clean_channels)?;

    std::fs::create_dir_all(output_dir)
        .with_context(|| format!("could not create {}", output_dir.display()))?;
    // Stems keep 6 dB of headroom, like the old app.
    let dialogue_path = output_dir.join("dialogue.wav");
    let music_path = output_dir.join("music.wav");
    let effects_path = output_dir.join("effects.wav");
    let clean_path = output_dir.join("clean.wav");
    wav::write_pcm16(&dialogue_path, &dialogue, 0.5)?;
    wav::write_pcm16(&music_path, &music, 0.5)?;
    wav::write_pcm16(&effects_path, &effects, 0.5)?;
    wav::write_f32(&clean_path, &clean, 1.0)?;

    Ok(SeparationResult {
        dialogue,
        music,
        effects,
        clean,
        output_dir: output_dir.to_path_buf(),
        dialogue_path,
        music_path,
        effects_path,
        clean_path,
    })
}

fn separate_channel(
    stft: &Stft,
    source: &[f32],
    chunk: usize,
    overlap: usize,
    progress: &mut dyn FnMut(f32, &str),
    mut run_model: impl FnMut(&crate::stft::Spectrum) -> Result<Vec<f32>>,
) -> Result<(Vec<f32>, Vec<f32>, Vec<f32>)> {
    let n = source.len();
    if n == 0 {
        return Err(EngineError::InvalidAudio("audio channel is empty".into()));
    }

    let hop = chunk - overlap;
    let chunk_count = n.div_ceil(hop).max(1);

    let mut dialogue = vec![0f32; n];
    let mut music = vec![0f32; n];
    let mut effects = vec![0f32; n];
    let mut weight = vec![0f32; n];

    let mut start = 0usize;
    let mut index = 0usize;
    while start < n {
        let end = (start + chunk).min(n);
        let length = end - start;
        let padded_length = length.max(stft.n_fft());
        let has_next = start + hop < n;
        let fade_in = if start > 0 { overlap.min(length) } else { 0 };
        // Fade across exactly the samples shared with the next chunk so its
        // fade-in and this fade-out sum to one.
        let fade_out = if has_next {
            overlap.min(length - hop)
        } else {
            0
        };
        let fade = fade_window(length, fade_in, fade_out);

        let mut segment = vec![0f32; padded_length];
        segment[..length].copy_from_slice(&source[start..end]);

        let spec = stft.forward(&segment);
        let masks = run_model(&spec)?;
        let mask_len = spec.bins() * spec.frames() * 2;
        let expected_masks = 3 * mask_len;
        if masks.len() != expected_masks {
            return Err(EngineError::Inference(format!(
                "Bandit returned {} mask values; expected {expected_masks} for a {}x{} spectrum",
                masks.len(),
                spec.bins(),
                spec.frames()
            )));
        }

        for stem in 0..3 {
            let offset = stem * mask_len;
            let mask = &masks[offset..offset + mask_len];
            let samples = stft.inverse(&spec, mask, padded_length);
            let target = match stem {
                0 => &mut dialogue,
                1 => &mut music,
                _ => &mut effects,
            };
            for i in 0..length {
                target[start + i] += samples[i] * fade[i];
            }
        }

        for i in 0..length {
            weight[start + i] += fade[i];
        }

        index += 1;
        progress(
            index as f32 / chunk_count as f32,
            &format!("chunk {index} of {chunk_count}"),
        );
        start += hop;
    }

    for i in 0..n {
        let w = weight[i];
        if w > 1e-8 {
            dialogue[i] /= w;
            music[i] /= w;
            effects[i] /= w;
        }
    }

    Ok((dialogue, music, effects))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity_masks(spec: &crate::stft::Spectrum) -> Vec<f32> {
        let mut masks = vec![0f32; 3 * spec.bins() * spec.frames() * 2];
        for index in (0..masks.len()).step_by(2) {
            masks[index] = 1.0;
        }
        masks
    }

    fn scaled_masks(spec: &crate::stft::Spectrum, gain: f32) -> Vec<f32> {
        let mut masks = vec![0f32; 3 * spec.bins() * spec.frames() * 2];
        for index in (0..masks.len()).step_by(2) {
            masks[index] = gain;
        }
        masks
    }

    #[test]
    fn separate_channel_reconstructs_overlap_added_chunks_and_reports_progress() {
        let stft = Stft::new_unnormalized(64, 16);
        let source: Vec<f32> = (0..128)
            .map(|index| (index as f32 / 128.0 * std::f32::consts::TAU).sin())
            .collect();
        let mut fractions = Vec::new();

        let (dialogue, music, effects) = separate_channel(
            &stft,
            &source,
            64,
            16,
            &mut |fraction, _| fractions.push(fraction),
            |spec| Ok(identity_masks(spec)),
        )
        .unwrap();

        assert_eq!(dialogue.len(), source.len());
        assert_eq!(music.len(), source.len());
        assert_eq!(effects.len(), source.len());
        for index in 0..source.len() {
            assert!((dialogue[index] - source[index]).abs() < 1e-3);
            assert!((music[index] - source[index]).abs() < 1e-3);
            assert!((effects[index] - source[index]).abs() < 1e-3);
        }
        assert_eq!(fractions.len(), 3);
        assert!((fractions[0] - 1.0 / 3.0).abs() < 1e-5);
        assert!((fractions[1] - 2.0 / 3.0).abs() < 1e-5);
        assert!((fractions[2] - 1.0).abs() < 1e-5);
    }

    #[test]
    fn separate_channel_rejects_short_mask_output_without_panicking() {
        let stft = Stft::new_unnormalized(64, 16);
        let source = vec![0.0f32; 64];
        let error = separate_channel(&stft, &source, 64, 16, &mut |_, _| {}, |_| Ok(vec![0.0; 3]))
            .unwrap_err();
        assert!(error.to_string().contains("mask values"), "{error}");
        assert!(matches!(error, EngineError::Inference(_)));
    }

    #[test]
    fn separate_channel_fades_out_a_chunk_that_still_overlaps_the_next() {
        let stft = Stft::new_unnormalized(64, 16);
        // chunk=16, overlap=4 -> hop=12; length 14 means chunk 0 reaches the
        // input end while chunk 1 still overlaps its last two samples.
        let source: Vec<f32> = (0..14)
            .map(|index| (index as f32 / 14.0 * std::f32::consts::TAU).sin())
            .collect();
        let mut chunk = 0usize;

        let (dialogue, _, _) = separate_channel(&stft, &source, 16, 4, &mut |_, _| {}, |spec| {
            let gain = if chunk == 0 { 1.0 } else { 2.0 };
            chunk += 1;
            Ok(scaled_masks(spec, gain))
        })
        .unwrap();

        // In the final two samples, chunk 1 has full weight and chunk 0 fades
        // to zero, so the overlap normalizes to chunk 1's output.
        assert!((dialogue[12] - source[12]).abs() < 1e-3);
        assert!((dialogue[13] - 2.0 * source[13]).abs() < 1e-3);
    }

    #[test]
    fn finish_separation_combines_clean_and_writes_all_stems() {
        let directory = tempfile::tempdir().unwrap();
        let dialogue =
            Audio::from_channels(SAMPLE_RATE, vec![vec![0.25; 8], vec![0.5; 8]]).unwrap();
        let music = Audio::from_channels(SAMPLE_RATE, vec![vec![0.1; 8], vec![-0.1; 8]]).unwrap();
        let effects =
            Audio::from_channels(SAMPLE_RATE, vec![vec![0.75; 8], vec![0.25; 8]]).unwrap();

        let result = finish_separation(
            directory.path(),
            dialogue.clone(),
            music.clone(),
            effects.clone(),
        )
        .unwrap();

        assert_eq!(result.clean.channels()[0], vec![1.0; 8]);
        assert_eq!(result.clean.channels()[1], vec![0.75; 8]);
        let paths = result.output_paths();
        assert_eq!(paths.len(), 4);
        for path in paths {
            assert!(path.is_file(), "missing {}", path.display());
        }
        assert_eq!(
            paths.map(|path| path.file_name().unwrap().to_str().unwrap()),
            ["dialogue.wav", "music.wav", "effects.wav", "clean.wav"]
        );
    }

    #[test]
    fn rejects_non_48k_input() {
        let directory = tempfile::tempdir().unwrap();
        let input = directory.path().join("44k.wav");
        let audio = Audio::from_channels(44_100, vec![vec![0f32; 4800]]).unwrap();
        wav::write_pcm16(&input, &audio, 1.0).unwrap();

        let result = separate_file(
            Path::new("missing.onnx"),
            &input,
            directory.path(),
            &SeparationOptions::default(),
            &mut |_, _| {},
        );
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("48 kHz"));
    }
}
