//! BS-RoFormer 4-stem music separation.
//!
//! The exported graph takes an unnormalized 44.1 kHz host STFT in two
//! tensors, `spec_real` and `spec_imag`, each shaped `[1, 2, 1025, 801]`.
//! It returns masked spectra for four stems in the order drums, bass, other,
//! vocals, each shaped `[1, 4, 2, 1025, 801]`.
//!
//! The model works on fixed 8-second windows. We overlap windows by four
//! seconds, reconstruct each stem with the matching host iSTFT, and
//! window-normalize the overlap-add.

use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use ort::session::Session;
use ort::value::Tensor;

use crate::error::{Context, EngineError, Result};
use crate::stft::{Stft, fade_window};
use crate::wav::{Audio, Pcm16Writer};

pub const MUSIC_SAMPLE_RATE: u32 = 44_100;
const N_FFT: usize = 2048;
const HOP: usize = 441;
const BINS: usize = N_FFT / 2 + 1;
const FRAMES: usize = 801;
const CHUNK_SECONDS: f64 = 8.0;
const HOP_SECONDS: f64 = 4.0;
const STEMS: usize = 4;
type StemSpectra = [[Vec<f32>; 2]; STEMS];

#[derive(Debug, Clone, Default)]
pub struct MusicSeparationOptions {
    /// Cooperative cancellation flag checked before each window and during
    /// the final pass.
    pub cancel: Option<Arc<AtomicBool>>,
}

pub struct BsRoformerModel {
    session: Session,
    threads: usize,
}

impl BsRoformerModel {
    /// Load a BS-RoFormer ONNX model for inference.
    ///
    /// # Errors
    /// Returns [`EngineError::Model`] when the ONNX Runtime session cannot be
    /// configured or the model file cannot be loaded.
    pub fn load(path: &Path, threads: usize) -> Result<Self> {
        let (session, threads) = crate::onnx::load_session("BS-RoFormer", path, threads)?;
        Ok(Self { session, threads })
    }

    pub fn threads(&self) -> usize {
        self.threads
    }

    /// Separate `input` into four stem WAV files at `outputs`
    /// (drums, bass, other, vocals). Intermediate audio is streamed through
    /// temporary float files so memory stays bounded by the chunk window
    /// instead of the full track length.
    ///
    /// # Errors
    /// Returns [`EngineError::UnsupportedSampleRate`] for non-44.1 kHz input,
    /// [`EngineError::InvalidAudio`] for empty audio,
    /// [`EngineError::Cancelled`] when cancelled, and
    /// [`EngineError::Inference`] or [`EngineError::Io`] for model and file
    /// failures.
    pub fn separate_to_files<F>(
        &mut self,
        input: &Audio,
        options: &MusicSeparationOptions,
        outputs: [&Path; STEMS],
        progress: &mut F,
    ) -> Result<[f32; STEMS]>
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

        let stereo = input.to_stereo()?;
        if stereo.channels().iter().all(|channel| channel.is_empty()) {
            return Err(EngineError::InvalidAudio("audio input is empty".into()));
        }
        let channels: &[Vec<f32>; 2] = stereo.channels().try_into().map_err(|_| {
            EngineError::InvalidAudio("stereo conversion did not produce two channels".into())
        })?;

        let chunk_samples = (CHUNK_SECONDS * MUSIC_SAMPLE_RATE as f64).round() as usize;
        let hop_samples = (HOP_SECONDS * MUSIC_SAMPLE_RATE as f64).round() as usize;

        let length = channels[0].len();

        let temp_directory = outputs[0]
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let temp_files = TempStemFiles::new(temp_directory);
        let mut writer = TempStemWriter::create(temp_files.paths())?;
        let cancel = options.cancel.as_deref();

        separate_windows(
            channels,
            chunk_samples,
            hop_samples,
            &mut writer,
            cancel,
            progress,
            |specs| self.run_chunk(specs),
        )?;

        let raw_peaks = writer.finish()?;
        let peaks = write_final_outputs(
            temp_files.paths(),
            raw_peaks,
            length,
            outputs,
            MUSIC_SAMPLE_RATE,
            cancel,
        )?;
        Ok(peaks)
    }

    fn run_chunk(
        &mut self,
        specs: &[crate::stft::Spectrum; 2],
    ) -> Result<(StemSpectra, StemSpectra)> {
        let mut real = Vec::with_capacity(2 * BINS * FRAMES);
        let mut imag = Vec::with_capacity(2 * BINS * FRAMES);
        for spec in specs {
            for bin in 0..BINS {
                for frame in 0..FRAMES {
                    let index = spec.index(bin, frame);
                    // The model card zeroes the DC bin.
                    let (r, i) = if bin == 0 {
                        (0.0, 0.0)
                    } else {
                        (spec.re()[index], spec.im()[index])
                    };
                    real.push(r);
                    imag.push(i);
                }
            }
        }

        let real_tensor =
            Tensor::from_array(([1usize, 2, BINS, FRAMES], real)).map_err(|error| {
                EngineError::Inference(format!("could not build BS-RoFormer real input: {error}"))
            })?;
        let imag_tensor =
            Tensor::from_array(([1usize, 2, BINS, FRAMES], imag)).map_err(|error| {
                EngineError::Inference(format!(
                    "could not build BS-RoFormer imaginary input: {error}"
                ))
            })?;
        let outputs = self
            .session
            .run(ort::inputs!["spec_real" => real_tensor, "spec_imag" => imag_tensor])
            .map_err(|error| {
                EngineError::Inference(format!("BS-RoFormer inference failed: {error}"))
            })?;

        let (real_shape, real_data) = outputs["out_spec_real"]
            .try_extract_tensor::<f32>()
            .map_err(|error| {
                EngineError::Inference(format!(
                    "BS-RoFormer real output is not a float tensor: {error}"
                ))
            })?;
        let (imag_shape, imag_data) = outputs["out_spec_imag"]
            .try_extract_tensor::<f32>()
            .map_err(|error| {
                EngineError::Inference(format!(
                    "BS-RoFormer imaginary output is not a float tensor: {error}"
                ))
            })?;

        let expected = STEMS * 2 * BINS * FRAMES;
        let expected_shape = [1i64, STEMS as i64, 2, BINS as i64, FRAMES as i64];
        let real_dims: &[i64] = real_shape;
        let imag_dims: &[i64] = imag_shape;
        if real_data.len() != expected
            || imag_data.len() != expected
            || real_dims != expected_shape
            || imag_dims != expected_shape
        {
            return Err(EngineError::Inference(format!(
                "BS-RoFormer returned shapes {:?} and {:?}; expected {:?} ({} floats per output)",
                real_shape, imag_shape, expected_shape, expected
            )));
        }

        let split = |data: &[f32]| -> StemSpectra {
            std::array::from_fn(|stem| {
                std::array::from_fn(|channel| {
                    let offset = (stem * 2 + channel) * BINS * FRAMES;
                    data[offset..offset + BINS * FRAMES].to_vec()
                })
            })
        };
        Ok((split(real_data), split(imag_data)))
    }
}

fn check_cancelled(cancel: Option<&AtomicBool>) -> Result<()> {
    if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return Err(EngineError::Cancelled);
    }
    Ok(())
}

/// Stream every 8-second window through the model while overlap-adding into
/// the temporary stems. `run_chunk` is called only after the cancellation
/// check so a cancelled job never invokes inference.
fn separate_windows<F>(
    channels: &[Vec<f32>; 2],
    chunk_samples: usize,
    hop_samples: usize,
    writer: &mut TempStemWriter,
    cancel: Option<&AtomicBool>,
    progress: &mut F,
    mut run_chunk: impl FnMut(&[crate::stft::Spectrum; 2]) -> Result<(StemSpectra, StemSpectra)>,
) -> Result<()>
where
    F: FnMut(f32, &str),
{
    let length = channels[0].len();
    let stft = Stft::new_unnormalized(N_FFT, HOP);
    let starts = chunk_starts(length, hop_samples);

    for (chunk_index, start) in starts.iter().copied().enumerate() {
        check_cancelled(cancel)?;
        let end = (start + chunk_samples).min(length);
        let valid = end - start;
        let has_next = start + hop_samples < length;
        let fade_in = if start > 0 { hop_samples } else { 0 };
        let fade_out = if has_next { hop_samples } else { 0 };
        let fade = fade_window(chunk_samples, fade_in, fade_out);
        let specs: [crate::stft::Spectrum; 2] = std::array::from_fn(|channel| {
            let mut segment = vec![0f32; chunk_samples];
            segment[..valid].copy_from_slice(&channels[channel][start..end]);
            stft.forward(&segment)
        });
        let (out_real, out_imag) = run_chunk(&specs)?;

        let mut weighted: [[Vec<f32>; 2]; STEMS] =
            std::array::from_fn(|_| [Vec::new(), Vec::new()]);
        for stem in 0..STEMS {
            for (channel, spec) in specs.iter().enumerate() {
                let samples = stft.inverse_from_spectrum(
                    spec,
                    &out_real[stem][channel],
                    &out_imag[stem][channel],
                    chunk_samples,
                );
                weighted[stem][channel] = (0..valid).map(|i| samples[i] * fade[i]).collect();
            }
        }
        let weighted_refs: [[&[f32]; 2]; STEMS] = std::array::from_fn(|stem| {
            std::array::from_fn(|channel| weighted[stem][channel].as_slice())
        });

        let flush_end = (start + hop_samples).min(length);
        let flush_len = flush_end - start;
        writer.push_chunk(&weighted_refs, &fade[..valid], flush_len)?;

        // The model is offline; report progress after every window.
        let fraction = (chunk_index + 1) as f32 / starts.len() as f32;
        progress(fraction, "Separating music");
    }
    Ok(())
}

const STEM_NAMES: [&str; STEMS] = ["drums", "bass", "other", "vocals"];
static TEMP_RUN_SEQUENCE: AtomicU64 = AtomicU64::new(0);
const FINAL_BLOCK_FRAMES: usize = 4096;

/// Overlap-adds fade-weighted chunk windows while only retaining the
/// unfinalized tail (at most one chunk window per stem/channel).
struct StreamingOverlapAdd {
    samples: [[Vec<f32>; 2]; STEMS],
    weights: Vec<f32>,
}

impl StreamingOverlapAdd {
    fn new() -> Self {
        Self {
            samples: std::array::from_fn(|_| [Vec::new(), Vec::new()]),
            weights: Vec::new(),
        }
    }

    fn push_chunk<F>(
        &mut self,
        weighted: &[[&[f32]; 2]; STEMS],
        chunk_weights: &[f32],
        flush_len: usize,
        mut flush: F,
    ) -> Result<()>
    where
        F: FnMut(&[[&[f32]; 2]; STEMS]) -> Result<()>,
    {
        let chunk_len = chunk_weights.len();
        if chunk_len == 0 {
            return Err(EngineError::InvalidOptions(
                "cannot overlap-add an empty chunk".into(),
            ));
        }
        if flush_len > chunk_len {
            return Err(EngineError::InvalidOptions(
                "cannot finalize more samples than the chunk contains".into(),
            ));
        }
        for (stem, channels) in weighted.iter().enumerate() {
            for (channel, samples) in channels.iter().enumerate() {
                if samples.len() != chunk_len {
                    return Err(EngineError::InvalidOptions(format!(
                        "stem {} channel {} chunk has {} samples, expected {}",
                        stem,
                        channel,
                        samples.len(),
                        chunk_len
                    )));
                }
            }
        }

        let retained_len = self.weights.len().max(chunk_len);
        for (stem_buffers, stem_weighted) in self.samples.iter_mut().zip(weighted.iter()) {
            for (buffer, samples) in stem_buffers.iter_mut().zip(stem_weighted.iter()) {
                buffer.resize(retained_len, 0.0);
                for (slot, &sample) in buffer.iter_mut().zip(samples.iter()) {
                    *slot += sample;
                }
            }
        }
        self.weights.resize(retained_len, 0.0);
        for (weight, &chunk_weight) in self.weights.iter_mut().zip(chunk_weights.iter()) {
            *weight += chunk_weight;
        }

        for i in 0..flush_len {
            let weight = self.weights[i];
            if weight > 1e-8 {
                for channels in &mut self.samples {
                    for buffer in channels {
                        buffer[i] /= weight;
                    }
                }
            }
            if self
                .samples
                .iter()
                .flat_map(|channels| channels.iter())
                .any(|buffer| !buffer[i].is_finite())
            {
                return Err(EngineError::Inference(
                    "BS-RoFormer produced a non-finite sample".into(),
                ));
            }
        }

        let block: [[&[f32]; 2]; STEMS] = std::array::from_fn(|stem| {
            std::array::from_fn(|channel| &self.samples[stem][channel][..flush_len])
        });
        flush(&block)?;

        for channels in &mut self.samples {
            for buffer in channels {
                buffer.drain(..flush_len);
            }
        }
        self.weights.drain(..flush_len);
        Ok(())
    }
}

struct TempStemFiles {
    paths: [PathBuf; STEMS],
}

impl TempStemFiles {
    fn new(directory: &Path) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let sequence = TEMP_RUN_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let prefix = format!(".timbre-stems-{}-{nanos}-{sequence}", std::process::id());
        Self {
            paths: STEM_NAMES.map(|name| directory.join(format!("{prefix}-{name}.f32"))),
        }
    }

    fn paths(&self) -> &[PathBuf; STEMS] {
        &self.paths
    }
}

impl Drop for TempStemFiles {
    fn drop(&mut self) {
        for path in &self.paths {
            let _ = std::fs::remove_file(path);
        }
    }
}

struct TempStemWriter {
    files: [BufWriter<File>; STEMS],
    overlap: StreamingOverlapAdd,
    peaks: [f32; STEMS],
}

impl TempStemWriter {
    fn create(paths: &[PathBuf; STEMS]) -> Result<Self> {
        let mut files = Vec::with_capacity(STEMS);
        for path in paths {
            let file = File::create(path)
                .with_context(|| format!("could not create temporary stem {}", path.display()))?;
            files.push(BufWriter::new(file));
        }
        let files: [BufWriter<File>; STEMS] = files.try_into().map_err(|_| {
            EngineError::InvalidOptions(format!("expected {STEMS} temporary stem files"))
        })?;
        Ok(Self {
            files,
            overlap: StreamingOverlapAdd::new(),
            peaks: [0.0; STEMS],
        })
    }

    fn push_chunk(
        &mut self,
        weighted: &[[&[f32]; 2]; STEMS],
        chunk_weights: &[f32],
        flush_len: usize,
    ) -> Result<()> {
        let files = &mut self.files;
        let peaks = &mut self.peaks;
        let mut bytes = Vec::with_capacity(flush_len * 2 * std::mem::size_of::<f32>());
        self.overlap
            .push_chunk(weighted, chunk_weights, flush_len, |block| {
                let frames = block[0][0].len();
                for (stem, file) in files.iter_mut().enumerate() {
                    bytes.clear();
                    for frame in 0..frames {
                        let left = block[stem][0][frame];
                        let right = block[stem][1][frame];
                        peaks[stem] = peaks[stem].max(left.abs().max(right.abs()));
                        bytes.extend_from_slice(&left.to_le_bytes());
                        bytes.extend_from_slice(&right.to_le_bytes());
                    }
                    file.write_all(&bytes)
                        .with_context(|| format!("could not write temporary stem {stem}"))?;
                }
                Ok(())
            })
    }

    fn finish(mut self) -> Result<[f32; STEMS]> {
        for (stem, file) in self.files.iter_mut().enumerate() {
            file.flush()
                .with_context(|| format!("could not flush temporary stem {stem}"))?;
        }
        Ok(self.peaks)
    }
}

fn common_peak_gain(peaks: &[f32; STEMS]) -> f32 {
    let peak = peaks.iter().copied().fold(0f32, f32::max);
    if peak > 0.99 { 0.99 / peak } else { 1.0 }
}

fn write_final_outputs(
    temp_paths: &[PathBuf; STEMS],
    raw_peaks: [f32; STEMS],
    frames: usize,
    outputs: [&Path; STEMS],
    sample_rate: u32,
    cancel: Option<&AtomicBool>,
) -> Result<[f32; STEMS]> {
    let gain = common_peak_gain(&raw_peaks);
    let mut bytes = vec![0u8; FINAL_BLOCK_FRAMES * 2 * std::mem::size_of::<f32>()];
    let mut samples = Vec::with_capacity(FINAL_BLOCK_FRAMES * 2);
    check_cancelled(cancel)?;
    for stem in 0..STEMS {
        check_cancelled(cancel)?;
        let source = File::open(&temp_paths[stem]).with_context(|| {
            format!(
                "could not open temporary stem {}",
                temp_paths[stem].display()
            )
        })?;
        let mut reader = BufReader::new(source);
        let mut writer = Pcm16Writer::create(outputs[stem], 2, sample_rate)?;
        let mut remaining = frames;
        while remaining > 0 {
            check_cancelled(cancel)?;
            let block_frames = remaining.min(FINAL_BLOCK_FRAMES);
            let byte_count = block_frames * 2 * std::mem::size_of::<f32>();
            reader
                .read_exact(&mut bytes[..byte_count])
                .with_context(|| {
                    format!("temporary stem {} ended early", temp_paths[stem].display())
                })?;
            samples.clear();
            for sample_bytes in bytes[..byte_count].chunks_exact(4) {
                let sample = f32::from_le_bytes([
                    sample_bytes[0],
                    sample_bytes[1],
                    sample_bytes[2],
                    sample_bytes[3],
                ]);
                if !sample.is_finite() {
                    return Err(EngineError::Inference(
                        "BS-RoFormer produced a non-finite sample".into(),
                    ));
                }
                samples.push(sample);
            }
            writer
                .write_interleaved(&samples, gain)
                .with_context(|| format!("could not write {}", outputs[stem].display()))?;
            remaining -= block_frames;
        }
        writer
            .finish()
            .with_context(|| format!("could not finish {}", outputs[stem].display()))?;
    }
    Ok(raw_peaks.map(|peak| peak * gain))
}

fn chunk_starts(length: usize, hop: usize) -> Vec<usize> {
    let mut starts = Vec::new();
    let mut start = 0;
    while start < length {
        starts.push(start);
        start += hop;
    }
    if starts.is_empty() {
        starts.push(0);
    }
    starts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temp_stem_paths_are_unique_per_run() {
        let directory = tempfile::tempdir().unwrap();
        let first = TempStemFiles::new(directory.path());
        let second = TempStemFiles::new(directory.path());
        for stem in 0..STEMS {
            assert_ne!(first.paths()[stem], second.paths()[stem]);
        }
    }

    #[test]
    fn chunk_starts_cover_with_four_second_hop() {
        assert_eq!(
            chunk_starts(705_600, 176_400),
            vec![0, 176_400, 352_800, 529_200]
        );
        assert_eq!(chunk_starts(100, 176_400), vec![0]);
    }

    #[test]
    fn overlap_fades_out_when_previous_chunk_reaches_input_end() {
        let directory = tempfile::tempdir().unwrap();
        let temp_files = TempStemFiles::new(directory.path());
        let mut writer = TempStemWriter::create(temp_files.paths()).unwrap();
        let chunk_samples = (CHUNK_SECONDS * MUSIC_SAMPLE_RATE as f64).round() as usize;
        let hop_samples = (HOP_SECONDS * MUSIC_SAMPLE_RATE as f64).round() as usize;
        // Longer than the hop but shorter than a full chunk: the first window
        // reaches the input end while the second window still overlaps it.
        let length = hop_samples + hop_samples / 2;
        let channels = [vec![1.0f32; length], vec![1.0f32; length]];
        let mut calls = 0usize;

        separate_windows(
            &channels,
            chunk_samples,
            hop_samples,
            &mut writer,
            None,
            &mut |_, _| {},
            |specs| {
                let factor = if calls == 0 { 1.0 } else { 2.0 };
                calls += 1;
                let real: StemSpectra = std::array::from_fn(|_| {
                    std::array::from_fn(|channel| {
                        specs[channel]
                            .re()
                            .iter()
                            .map(|value| value * factor)
                            .collect()
                    })
                });
                let imag: StemSpectra = std::array::from_fn(|_| {
                    std::array::from_fn(|channel| {
                        specs[channel]
                            .im()
                            .iter()
                            .map(|value| value * factor)
                            .collect()
                    })
                });
                Ok((real, imag))
            },
        )
        .unwrap();
        writer.finish().unwrap();
        assert_eq!(calls, 2);

        let bytes = std::fs::read(&temp_files.paths()[0]).unwrap();
        let frame = hop_samples + hop_samples / 4;
        let offset = frame * 2 * std::mem::size_of::<f32>();
        let sample = f32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
        let fade = fade_window(chunk_samples, hop_samples, 0)[frame - hop_samples];
        let expected = (1.0 - fade) + fade * 2.0;
        assert!(
            (sample - expected).abs() < 2e-3,
            "overlap sample {sample}, expected {expected} (fade {fade})"
        );
    }

    #[test]
    fn streaming_overlap_add_matches_in_memory_reference() {
        const CHUNK: usize = 8;
        const HOP: usize = 4;
        const LENGTH: usize = 12;

        let starts = chunk_starts(LENGTH, HOP);
        assert_eq!(starts, vec![0, 4, 8]);

        let mut reference: [[Vec<f32>; 2]; STEMS] =
            std::array::from_fn(|_| [vec![0.0; LENGTH], vec![0.0; LENGTH]]);
        let mut reference_weights = [0.0f32; LENGTH];

        struct Chunk {
            start: usize,
            fade: Vec<f32>,
            weighted: [[Vec<f32>; 2]; STEMS],
        }

        let mut chunks = Vec::new();
        for (chunk_index, start) in starts.iter().copied().enumerate() {
            let end = (start + CHUNK).min(LENGTH);
            let valid = end - start;
            let fade_in = if start > 0 { HOP } else { 0 };
            let fade_out = if end < LENGTH { HOP } else { 0 };
            let window = fade_window(CHUNK, fade_in, fade_out);

            let mut weighted: [[Vec<f32>; 2]; STEMS] =
                std::array::from_fn(|_| [Vec::new(), Vec::new()]);
            for stem in 0..STEMS {
                for channel in 0..2 {
                    for (i, &window_sample) in window.iter().enumerate().take(valid) {
                        let raw =
                            ((chunk_index * 100 + stem * 10 + channel) as f32) + i as f32 * 0.25;
                        let sample = raw * window_sample;
                        reference[stem][channel][start + i] += sample;
                        weighted[stem][channel].push(sample);
                    }
                }
            }
            for i in 0..valid {
                reference_weights[start + i] += window[i];
            }
            chunks.push(Chunk {
                start,
                fade: window[..valid].to_vec(),
                weighted,
            });
        }

        for (i, weight) in reference_weights.iter().copied().enumerate() {
            if weight > 1e-8 {
                for channels in &mut reference {
                    for channel in channels {
                        channel[i] /= weight;
                    }
                }
            }
        }

        let mut streamed: [[Vec<f32>; 2]; STEMS] =
            std::array::from_fn(|_| [vec![0.0; LENGTH], vec![0.0; LENGTH]]);
        let mut overlap = StreamingOverlapAdd::new();

        for chunk in &chunks {
            let weighted: [[&[f32]; 2]; STEMS] = std::array::from_fn(|stem| {
                std::array::from_fn(|channel| chunk.weighted[stem][channel].as_slice())
            });
            let flush_len = (chunk.start + HOP).min(LENGTH) - chunk.start;
            let mut offset = chunk.start;
            overlap
                .push_chunk(&weighted, &chunk.fade, flush_len, |block| {
                    for stem in 0..STEMS {
                        for channel in 0..2 {
                            assert_eq!(block[stem][channel].len(), flush_len);
                            for (i, sample) in block[stem][channel].iter().enumerate() {
                                streamed[stem][channel][offset + i] = *sample;
                            }
                        }
                    }
                    offset += flush_len;
                    Ok(())
                })
                .unwrap();
        }

        assert_eq!(chunks.len(), 3);
        assert!(overlap.weights.is_empty());
        for stem in 0..STEMS {
            for channel in 0..2 {
                for i in 0..LENGTH {
                    assert!(
                        (streamed[stem][channel][i] - reference[stem][channel][i]).abs() < 1e-5,
                        "mismatch stem {stem} channel {channel} frame {i}: {} vs {}",
                        streamed[stem][channel][i],
                        reference[stem][channel][i]
                    );
                }
            }
        }
    }

    #[test]
    fn cancelled_separation_stops_before_inference_and_cleans_temp_files() {
        let directory = tempfile::tempdir().unwrap();
        let cancel = Arc::new(AtomicBool::new(true));
        let channels = [vec![0.0f32; 44_100 * 8], vec![0.0f32; 44_100 * 8]];

        let temp_paths = {
            let temp_files = TempStemFiles::new(directory.path());
            let paths = temp_files.paths().clone();
            let result = (|| -> Result<()> {
                let mut writer = TempStemWriter::create(temp_files.paths())?;
                for path in temp_files.paths() {
                    assert!(path.exists());
                }
                separate_windows(
                    &channels,
                    (CHUNK_SECONDS * MUSIC_SAMPLE_RATE as f64) as usize,
                    (HOP_SECONDS * MUSIC_SAMPLE_RATE as f64) as usize,
                    &mut writer,
                    Some(cancel.as_ref()),
                    &mut |_, _| {},
                    |_| {
                        Err(EngineError::InvalidOptions(
                            "inference ran despite cancellation".into(),
                        ))
                    },
                )
            })();
            let error = result.unwrap_err().to_string();
            assert!(error.contains("music separation cancelled"), "{error}");
            paths
        };

        for path in &temp_paths {
            assert!(!path.exists(), "temp file remained: {}", path.display());
        }
    }

    #[test]
    fn cancelled_final_pass_stops_before_writing_outputs_and_cleans_temp_files() {
        let directory = tempfile::tempdir().unwrap();
        let outputs = [
            directory.path().join("drums.wav"),
            directory.path().join("bass.wav"),
            directory.path().join("other.wav"),
            directory.path().join("vocals.wav"),
        ];
        let output_refs = [
            outputs[0].as_path(),
            outputs[1].as_path(),
            outputs[2].as_path(),
            outputs[3].as_path(),
        ];
        let cancel = AtomicBool::new(true);

        let temp_paths = {
            let temp_files = TempStemFiles::new(directory.path());
            let paths = temp_files.paths().clone();
            let result = (|| -> Result<[f32; 4]> {
                let mut writer = TempStemWriter::create(temp_files.paths())?;
                let weighted_data: [[Vec<f32>; 2]; STEMS] =
                    std::array::from_fn(|_| [vec![0.25; 4], vec![0.25; 4]]);
                let weighted: [[&[f32]; 2]; STEMS] = std::array::from_fn(|stem| {
                    std::array::from_fn(|channel| weighted_data[stem][channel].as_slice())
                });
                writer.push_chunk(&weighted, &[1.0; 4], 4)?;
                let peaks = writer.finish()?;
                write_final_outputs(
                    temp_files.paths(),
                    peaks,
                    4,
                    output_refs,
                    MUSIC_SAMPLE_RATE,
                    Some(&cancel),
                )
            })();
            let error = result.unwrap_err().to_string();
            assert!(error.contains("music separation cancelled"), "{error}");
            paths
        };

        for path in &temp_paths {
            assert!(!path.exists(), "temp file remained: {}", path.display());
        }
        for output in &outputs {
            assert!(!output.exists(), "output was created: {}", output.display());
        }
    }

    #[test]
    fn streaming_output_rejects_non_finite_and_cleans_temp() {
        let directory = tempfile::tempdir().unwrap();
        let outputs = [
            directory.path().join("drums.wav"),
            directory.path().join("bass.wav"),
            directory.path().join("other.wav"),
            directory.path().join("vocals.wav"),
        ];
        let output_refs = [
            outputs[0].as_path(),
            outputs[1].as_path(),
            outputs[2].as_path(),
            outputs[3].as_path(),
        ];

        let temp_paths = {
            let temp_files = TempStemFiles::new(directory.path());
            let paths = temp_files.paths().clone();
            let result = (|| -> Result<[f32; 4]> {
                let mut writer = TempStemWriter::create(temp_files.paths())?;
                for path in temp_files.paths() {
                    assert!(path.exists());
                }
                let mut weighted_data: [[Vec<f32>; 2]; STEMS] =
                    std::array::from_fn(|_| [vec![0.25; 4], vec![0.25; 4]]);
                weighted_data[2][1][2] = f32::NAN;
                let weighted: [[&[f32]; 2]; STEMS] = std::array::from_fn(|stem| {
                    std::array::from_fn(|channel| weighted_data[stem][channel].as_slice())
                });
                writer.push_chunk(&weighted, &[1.0; 4], 4)?;
                let peaks = writer.finish()?;
                write_final_outputs(
                    temp_files.paths(),
                    peaks,
                    4,
                    output_refs,
                    MUSIC_SAMPLE_RATE,
                    None,
                )
            })();
            let error = result.unwrap_err().to_string();
            assert!(error.contains("non-finite"), "{error}");
            paths
        };

        for path in &temp_paths {
            assert!(!path.exists(), "temp file remained: {}", path.display());
        }
        for output in &outputs {
            assert!(!output.exists(), "output was created: {}", output.display());
        }
    }

    #[test]
    fn common_peak_scaling_preserves_relative_levels() {
        let directory = tempfile::tempdir().unwrap();
        let outputs = [
            directory.path().join("drums.wav"),
            directory.path().join("bass.wav"),
            directory.path().join("other.wav"),
            directory.path().join("vocals.wav"),
        ];
        let output_refs = [
            outputs[0].as_path(),
            outputs[1].as_path(),
            outputs[2].as_path(),
            outputs[3].as_path(),
        ];

        let (peaks, temp_paths) = {
            let temp_files = TempStemFiles::new(directory.path());
            let temp_paths = temp_files.paths().clone();
            let mut writer = TempStemWriter::create(temp_files.paths()).unwrap();
            let weighted_data: [[Vec<f32>; 2]; STEMS] = [
                [vec![2.0, -1.0], vec![-2.0, 1.0]],
                [vec![0.5, -0.25], vec![0.5, -0.25]],
                [vec![0.0, 0.0], vec![0.0, 0.0]],
                [vec![1.0, -0.5], vec![1.0, -0.5]],
            ];
            let weighted: [[&[f32]; 2]; STEMS] = std::array::from_fn(|stem| {
                std::array::from_fn(|channel| weighted_data[stem][channel].as_slice())
            });
            writer.push_chunk(&weighted, &[1.0, 1.0], 2).unwrap();
            let raw_peaks = writer.finish().unwrap();
            let peaks = write_final_outputs(
                temp_files.paths(),
                raw_peaks,
                2,
                output_refs,
                MUSIC_SAMPLE_RATE,
                None,
            )
            .unwrap();
            (peaks, temp_paths)
        };

        for path in &temp_paths {
            assert!(!path.exists(), "temp file remained: {}", path.display());
        }

        let gain = 0.99 / 2.0;
        assert!((peaks[0] - 0.99).abs() < 1e-6);
        assert!((peaks[1] - 0.5 * gain).abs() < 1e-6);
        assert!((peaks[2]).abs() < 1e-6);
        assert!((peaks[3] - gain).abs() < 1e-6);

        let drums = crate::wav::read_wav(&outputs[0]).unwrap();
        let bass = crate::wav::read_wav(&outputs[1]).unwrap();
        let other = crate::wav::read_wav(&outputs[2]).unwrap();
        let vocals = crate::wav::read_wav(&outputs[3]).unwrap();
        assert!((drums.channels()[0][0] - 2.0 * gain).abs() < 1e-3);
        assert!((bass.channels()[0][0] - 0.5 * gain).abs() < 1e-3);
        assert!(other.channels()[0][0].abs() < 1e-4);
        assert!((vocals.channels()[0][0] - gain).abs() < 1e-3);
        assert!((drums.channels()[0][0] / bass.channels()[0][0] - 4.0).abs() < 1e-2);
    }
}
