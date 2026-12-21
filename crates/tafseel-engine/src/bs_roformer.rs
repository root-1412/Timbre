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

use std::path::Path;

use anyhow::{Context, Result, bail};
use ort::session::Session;
use ort::value::Tensor;

use crate::stft::{Stft, fade_window};
use crate::wav::Audio;

pub const MUSIC_SAMPLE_RATE: u32 = 44_100;
const N_FFT: usize = 2048;
const HOP: usize = 441;
const BINS: usize = N_FFT / 2 + 1;
const FRAMES: usize = 801;
const CHUNK_SECONDS: f64 = 8.0;
const HOP_SECONDS: f64 = 4.0;
const STEMS: usize = 4;
type StemSpectra = Vec<Vec<Vec<f32>>>;

#[derive(Debug, Clone)]
pub struct MusicSeparationOptions {
    pub threads: usize,
    pub chunk_seconds: f64,
    pub hop_seconds: f64,
}

impl Default for MusicSeparationOptions {
    fn default() -> Self {
        Self {
            threads: 4,
            chunk_seconds: CHUNK_SECONDS,
            hop_seconds: HOP_SECONDS,
        }
    }
}

#[derive(Debug)]
pub struct MusicStems {
    pub drums: Audio,
    pub bass: Audio,
    pub other: Audio,
    pub vocals: Audio,
}

pub struct BsRoformerModel {
    session: Session,
    threads: usize,
}

impl BsRoformerModel {
    pub fn load(path: &Path, threads: usize) -> Result<Self> {
        let threads = threads.max(1);
        let session = Session::builder()
            .context("could not create the ONNX Runtime session builder")?
            .with_intra_threads(threads)
            .context("could not set the ONNX Runtime thread count")?
            .commit_from_file(path)
            .with_context(|| format!("could not load BS-RoFormer model {}", path.display()))?;
        Ok(Self { session, threads })
    }

    pub fn threads(&self) -> usize {
        self.threads
    }

    pub fn separate<F>(
        &mut self,
        input: &Audio,
        options: &MusicSeparationOptions,
        progress: &mut F,
    ) -> Result<MusicStems>
    where
        F: FnMut(f32, &str),
    {
        if input.sample_rate != MUSIC_SAMPLE_RATE {
            bail!(
                "BS-RoFormer expects 44.1 kHz audio, got {} Hz. Convert the file first (FFmpeg: -ar 44100).",
                input.sample_rate
            );
        }

        let stereo = input.stereo()?;
        if stereo.channels.iter().all(|channel| channel.is_empty()) {
            bail!("audio input is empty");
        }

        let chunk_samples = (options.chunk_seconds * MUSIC_SAMPLE_RATE as f64).round() as usize;
        let hop_samples = (options.hop_seconds * MUSIC_SAMPLE_RATE as f64).round() as usize;
        if chunk_samples != 352_800 {
            bail!("BS-RoFormer requires an 8-second chunk");
        }
        if hop_samples == 0 || hop_samples >= chunk_samples {
            bail!("music overlap must be smaller than the chunk size");
        }

        let length = stereo.channels[0].len();
        let stft = Stft::new_unnormalized(N_FFT, HOP);
        let starts = chunk_starts(length, hop_samples);
        let mut drums = vec![vec![0f32; length]; 2];
        let mut bass = vec![vec![0f32; length]; 2];
        let mut other = vec![vec![0f32; length]; 2];
        let mut vocals = vec![vec![0f32; length]; 2];
        let mut weights = vec![0f32; length];

        for (chunk_index, start) in starts.iter().copied().enumerate() {
            let end = (start + chunk_samples).min(length);
            let valid = end - start;
            let fade_in = if start > 0 { hop_samples } else { 0 };
            let fade_out = if end < length { hop_samples } else { 0 };
            let fade = fade_window(chunk_samples, fade_in, fade_out);
            let mut segments = Vec::with_capacity(2);
            for samples in stereo.channels.iter().take(2) {
                let mut segment = vec![0f32; chunk_samples];
                segment[..valid].copy_from_slice(&samples[start..end]);
                segments.push(segment);
            }

            let specs: Vec<_> = segments
                .iter()
                .map(|segment| stft.forward(segment))
                .collect();
            let (out_real, out_imag) = self.run_chunk(&specs)?;

            for stem in 0..STEMS {
                for channel in 0..2 {
                    let target = match stem {
                        0 => &mut drums[channel],
                        1 => &mut bass[channel],
                        2 => &mut other[channel],
                        _ => &mut vocals[channel],
                    };
                    let samples = stft.inverse_from_spectrum(
                        &specs[channel],
                        &out_real[stem][channel],
                        &out_imag[stem][channel],
                        chunk_samples,
                    );
                    for i in 0..valid {
                        target[start + i] += samples[i] * fade[i];
                    }
                }
            }

            for i in 0..valid {
                weights[start + i] += fade[i];
            }

            // The model is offline; report progress after every window.
            let fraction = (chunk_index + 1) as f32 / starts.len() as f32;
            progress(fraction, "Separating music");
        }

        for i in 0..length {
            let weight = weights[i];
            if weight > 1e-8 {
                for stem in [&mut drums, &mut bass, &mut other, &mut vocals] {
                    stem[0][i] /= weight;
                    stem[1][i] /= weight;
                }
            }
        }

        let mut stems = [
            Audio::from_channels(MUSIC_SAMPLE_RATE, drums)?,
            Audio::from_channels(MUSIC_SAMPLE_RATE, bass)?,
            Audio::from_channels(MUSIC_SAMPLE_RATE, other)?,
            Audio::from_channels(MUSIC_SAMPLE_RATE, vocals)?,
        ];
        limit_common_peak(&mut stems);
        for stem in &stems {
            for channel in &stem.channels {
                if channel.iter().any(|sample| !sample.is_finite()) {
                    bail!("BS-RoFormer produced a non-finite sample");
                }
            }
        }

        let [drums, bass, other, vocals] = stems;
        Ok(MusicStems {
            drums,
            bass,
            other,
            vocals,
        })
    }

    fn run_chunk(&mut self, specs: &[crate::stft::Spectrum]) -> Result<(StemSpectra, StemSpectra)> {
        let mut real = Vec::with_capacity(2 * BINS * FRAMES);
        let mut imag = Vec::with_capacity(2 * BINS * FRAMES);
        for spec in specs.iter().take(2) {
            for bin in 0..BINS {
                for frame in 0..FRAMES {
                    let index = spec.index(bin, frame);
                    // The model card zeroes the DC bin.
                    let (r, i) = if bin == 0 {
                        (0.0, 0.0)
                    } else {
                        (spec.re[index], spec.im[index])
                    };
                    real.push(r);
                    imag.push(i);
                }
            }
        }

        let real_tensor = Tensor::from_array(([1usize, 2, BINS, FRAMES], real))
            .context("could not build BS-RoFormer real input")?;
        let imag_tensor = Tensor::from_array(([1usize, 2, BINS, FRAMES], imag))
            .context("could not build BS-RoFormer imaginary input")?;
        let outputs = self
            .session
            .run(ort::inputs!["spec_real" => real_tensor, "spec_imag" => imag_tensor])
            .context("BS-RoFormer inference failed")?;

        let (shape, real_data) = outputs["out_spec_real"]
            .try_extract_tensor::<f32>()
            .context("BS-RoFormer real output is not a float tensor")?;
        let (_, imag_data) = outputs["out_spec_imag"]
            .try_extract_tensor::<f32>()
            .context("BS-RoFormer imaginary output is not a float tensor")?;

        let expected = STEMS * 2 * BINS * FRAMES;
        if real_data.len() != expected || imag_data.len() != expected {
            bail!(
                "BS-RoFormer returned shapes {:?}; expected {} floats per output",
                shape,
                expected
            );
        }

        let mut out_real = vec![vec![Vec::new(); 2]; STEMS];
        let mut out_imag = vec![vec![Vec::new(); 2]; STEMS];
        for stem in 0..STEMS {
            for channel in 0..2 {
                let offset = (stem * 2 + channel) * BINS * FRAMES;
                out_real[stem][channel] = real_data[offset..offset + BINS * FRAMES].to_vec();
                out_imag[stem][channel] = imag_data[offset..offset + BINS * FRAMES].to_vec();
            }
        }
        Ok((out_real, out_imag))
    }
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

fn limit_common_peak(stems: &mut [Audio]) {
    let peak = stems
        .iter()
        .flat_map(|stem| stem.channels.iter())
        .flat_map(|channel| channel.iter())
        .fold(0f32, |peak, sample| peak.max(sample.abs()));
    if peak > 0.99 {
        let gain = 0.99 / peak;
        for stem in stems {
            for channel in &mut stem.channels {
                for sample in channel {
                    *sample *= gain;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunk_starts_cover_with_four_second_hop() {
        assert_eq!(
            chunk_starts(705_600, 176_400),
            vec![0, 176_400, 352_800, 529_200]
        );
        assert_eq!(chunk_starts(100, 176_400), vec![0]);
    }

    #[test]
    fn common_peak_preserves_relative_levels() {
        let drums = Audio::from_channels(44_100, vec![vec![2.0, -1.0]]).unwrap();
        let vocals = Audio::from_channels(44_100, vec![vec![0.5, -0.25]]).unwrap();
        let mut stems = [drums, vocals];
        limit_common_peak(&mut stems);
        assert!((stems[0].channels[0][0] - 0.99).abs() < 1e-6);
        assert!((stems[1].channels[0][0] - 0.2475).abs() < 1e-6);
    }
}
