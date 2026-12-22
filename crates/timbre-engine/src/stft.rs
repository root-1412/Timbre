//! STFT / iSTFT matching the Bandit v2 PyTorch export contract.
//!
//! 48 kHz, `n_fft = 2048`, `hop = 512`, periodic Hann window, `center=True`
//! reflect padding. [`Stft::new`] creates an orthonormal transform (forward
//! and inverse both scale by `1/sqrt(N)`), while [`Stft::new_unnormalized`]
//! matches `torch.stft(..., normalized=false)`. [`Stft::model_scale`]
//! converts a normalized spectrum to the tensor the ONNX model was exported
//! with.

use std::f64::consts::PI;
use std::sync::Arc;

use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};

use crate::error::{EngineError, Result};

#[derive(Debug, Clone)]
pub struct Spectrum {
    bins: usize,
    frames: usize,
    /// Real part, laid out `[bins][frames]`.
    re: Vec<f32>,
    /// Imaginary part, laid out `[bins][frames]`.
    im: Vec<f32>,
}

impl Spectrum {
    /// Build a spectrum from explicitly shaped real and imaginary buffers.
    ///
    /// # Errors
    /// Returns [`EngineError::InvalidOptions`] unless both buffers contain
    /// exactly `bins * frames` samples.
    pub fn new(bins: usize, frames: usize, re: Vec<f32>, im: Vec<f32>) -> Result<Self> {
        let expected = bins * frames;
        if re.len() != expected || im.len() != expected {
            return Err(EngineError::InvalidOptions(format!(
                "spectrum requires {expected} samples per component (bins={bins}, frames={frames})"
            )));
        }
        Ok(Self {
            bins,
            frames,
            re,
            im,
        })
    }

    pub fn bins(&self) -> usize {
        self.bins
    }

    pub fn frames(&self) -> usize {
        self.frames
    }

    pub fn re(&self) -> &[f32] {
        &self.re
    }

    pub fn im(&self) -> &[f32] {
        &self.im
    }

    #[inline]
    pub fn index(&self, bin: usize, frame: usize) -> usize {
        bin * self.frames + frame
    }
}

pub struct Stft {
    n_fft: usize,
    hop: usize,
    bins: usize,
    window: Vec<f32>,
    model_scale: f32,
    fft_scale: f32,
    inverse_scale: f32,
    forward: Arc<dyn Fft<f32>>,
    inverse: Arc<dyn Fft<f32>>,
}

impl Stft {
    /// Create a normalized STFT plan.
    ///
    /// # Panics
    /// Panics if `n_fft` is not a power of two, or if `hop` is zero or larger
    /// than `n_fft`.
    pub fn new(n_fft: usize, hop: usize) -> Self {
        assert!(n_fft.is_power_of_two(), "n_fft must be a power of two");
        assert!(hop > 0 && hop <= n_fft);

        let mut planner = FftPlanner::<f32>::new();
        let forward = planner.plan_fft_forward(n_fft);
        let inverse = planner.plan_fft_inverse(n_fft);

        let window: Vec<f32> = (0..n_fft)
            .map(|i| (0.5 - 0.5 * (2.0 * PI * i as f64 / n_fft as f64).cos()) as f32)
            .collect();
        let norm = window
            .iter()
            .map(|w| (*w as f64) * (*w as f64))
            .sum::<f64>()
            .sqrt();
        let model_scale = ((n_fft as f64).sqrt() / norm) as f32;
        let fft_scale = (1.0 / (n_fft as f64).sqrt()) as f32;

        Stft {
            n_fft,
            hop,
            bins: n_fft / 2 + 1,
            window,
            model_scale,
            fft_scale,
            inverse_scale: fft_scale,
            forward,
            inverse,
        }
    }

    /// STFT with no `1/sqrt(N)` scaling, matching `torch.stft(..., normalized=False)`.
    ///
    /// # Panics
    /// Panics under the same conditions as [`Stft::new`].
    pub fn new_unnormalized(n_fft: usize, hop: usize) -> Self {
        let mut stft = Self::new(n_fft, hop);
        stft.fft_scale = 1.0;
        stft.inverse_scale = 1.0 / n_fft as f32;
        stft.model_scale = 1.0;
        stft
    }

    pub fn bins(&self) -> usize {
        self.bins
    }

    pub fn hop(&self) -> usize {
        self.hop
    }

    pub fn n_fft(&self) -> usize {
        self.n_fft
    }

    /// Multiply the spectrum by this before feeding a model.
    ///
    /// For normalized plans this converts the orthonormal spectrum to the
    /// model's input scale; unnormalized plans already return `1.0`.
    pub fn model_scale(&self) -> f32 {
        self.model_scale
    }

    /// Compute the STFT of `x` using the plan's configured transform scaling.
    ///
    /// [`Stft::new`] applies `1/sqrt(N)`; [`Stft::new_unnormalized`] leaves
    /// the forward transform unscaled. `x` should be at least `n_fft` samples
    /// long (the pipeline pads short chunks).
    ///
    /// # Panics
    /// Panics if `x.len()` is smaller than `self.n_fft` (and, through the
    /// internal reflect padding, when `x` cannot supply `n_fft / 2` mirrored
    /// samples, which the length check above already prevents for valid
    /// plans).
    pub fn forward(&self, x: &[f32]) -> Spectrum {
        assert!(
            x.len() >= self.n_fft,
            "segment must be at least n_fft samples"
        );

        let frames = 1 + x.len() / self.hop;
        let padded = reflect_pad(x, self.n_fft / 2);
        let mut re = vec![0f32; self.bins * frames];
        let mut im = vec![0f32; self.bins * frames];
        let mut buffer = vec![Complex32::default(); self.n_fft];

        for frame in 0..frames {
            let offset = frame * self.hop;
            for i in 0..self.n_fft {
                buffer[i] = Complex32::new(padded[offset + i] * self.window[i], 0.0);
            }
            self.forward.process(&mut buffer);
            for (bin, value) in buffer.iter().take(self.bins).enumerate() {
                let index = bin * frames + frame;
                re[index] = value.re * self.fft_scale;
                im[index] = value.im * self.fft_scale;
            }
        }

        Spectrum {
            bins: self.bins,
            frames,
            re,
            im,
        }
    }

    /// Apply a complex mask laid out `[bins][frames][2]` and reconstruct
    /// exactly `length` samples.
    ///
    /// # Panics
    /// Panics if `mask.len()` is smaller than `spec.bins * spec.frames * 2`,
    /// or if `length` is smaller than `(spec.frames - 1) * hop`, the span
    /// required to place every spectrum frame in the output buffer.
    pub fn inverse(&self, spec: &Spectrum, mask: &[f32], length: usize) -> Vec<f32> {
        assert!(
            mask.len() >= spec.bins * spec.frames * 2,
            "mask is too small for the spectrum"
        );
        self.inverse_overlap_add(spec, length, |buffer, frame| {
            for (bin, slot) in buffer.iter_mut().take(spec.bins).enumerate() {
                let index = spec.index(bin, frame);
                let m = index * 2;
                let sr = spec.re[index];
                let si = spec.im[index];
                let mr = mask[m];
                let mi = mask[m + 1];
                *slot = Complex32::new(sr * mr - si * mi, sr * mi + si * mr);
            }
            for (bin, slot) in buffer.iter_mut().enumerate().skip(spec.bins) {
                let mirror = self.n_fft - bin;
                let index = spec.index(mirror, frame);
                let m = index * 2;
                let sr = spec.re[index];
                let si = spec.im[index];
                let mr = mask[m];
                let mi = mask[m + 1];
                *slot = Complex32::new(sr * mr - si * mi, -(sr * mi + si * mr));
            }
        })
    }

    /// Reconstruct `length` samples from an already-masked spectrum.
    ///
    /// `re` and `im` are laid out `[bins][frames]`. This is used by models
    /// that return the masked spectrum itself (BS-RoFormer) rather than a mask.
    ///
    /// # Panics
    /// Panics if either `re.len()` or `im.len()` is smaller than
    /// `spec.bins * spec.frames`, or if `length` is smaller than
    /// `(spec.frames - 1) * hop`, the span required to place every spectrum
    /// frame in the output buffer.
    pub fn inverse_from_spectrum(
        &self,
        spec: &Spectrum,
        re: &[f32],
        im: &[f32],
        length: usize,
    ) -> Vec<f32> {
        let expected = spec.bins * spec.frames;
        assert!(
            re.len() >= expected && im.len() >= expected,
            "spectrum is too small for the stated shape"
        );
        self.inverse_overlap_add(spec, length, |buffer, frame| {
            for (bin, slot) in buffer.iter_mut().take(spec.bins).enumerate() {
                let index = spec.index(bin, frame);
                *slot = Complex32::new(re[index], im[index]);
            }
            for (bin, slot) in buffer.iter_mut().enumerate().skip(spec.bins) {
                let mirror = self.n_fft - bin;
                let index = spec.index(mirror, frame);
                *slot = Complex32::new(re[index], -im[index]);
            }
        })
    }

    fn inverse_overlap_add(
        &self,
        spec: &Spectrum,
        length: usize,
        mut fill_frame: impl FnMut(&mut [Complex32], usize),
    ) -> Vec<f32> {
        let n = self.n_fft;
        let min_length = spec.frames.saturating_sub(1) * self.hop;
        assert!(
            length >= min_length,
            "length must be at least {min_length} samples for {} frames at hop {} (got {length})",
            spec.frames,
            self.hop
        );
        let pad = n / 2;
        let mut out = vec![0f32; length + n];
        let mut weight = vec![0f32; length + n];
        let mut buffer = vec![Complex32::default(); n];

        for frame in 0..spec.frames {
            fill_frame(&mut buffer, frame);
            self.inverse.process(&mut buffer);
            let offset = frame * self.hop;
            for i in 0..n {
                let w = self.window[i];
                out[offset + i] += buffer[i].re * self.inverse_scale * w;
                weight[offset + i] += w * w;
            }
        }

        let mut result = vec![0f32; length];
        for i in 0..length {
            let w = weight[pad + i];
            result[i] = if w > 1e-8 { out[pad + i] / w } else { 0.0 };
        }
        result
    }
}

/// Raised-cosine fade used to stitch overlapping chunks.
///
/// Fade lengths longer than the window are clamped to `n`.
pub fn fade_window(n: usize, fade_in: usize, fade_out: usize) -> Vec<f32> {
    let fade_in = fade_in.min(n);
    let fade_out = fade_out.min(n);
    let mut window = vec![1f32; n];
    if fade_in > 0 {
        for (i, slot) in window.iter_mut().enumerate().take(fade_in) {
            let t = if fade_in == 1 {
                0.0
            } else {
                PI * i as f64 / (fade_in - 1) as f64
            };
            *slot = (0.5 - 0.5 * t.cos()) as f32;
        }
    }
    if fade_out > 0 {
        for i in 0..fade_out {
            let t = if fade_out == 1 {
                0.0
            } else {
                PI * i as f64 / (fade_out - 1) as f64
            };
            window[n - fade_out + i] = (0.5 + 0.5 * t.cos()) as f32;
        }
    }
    window
}

fn reflect_pad(x: &[f32], pad: usize) -> Vec<f32> {
    if pad == 0 {
        return x.to_vec();
    }
    assert!(x.len() > pad, "signal is too short for reflect padding");
    let mut out = vec![0f32; x.len() + 2 * pad];
    for i in 0..pad {
        out[i] = x[pad - i];
    }
    out[pad..pad + x.len()].copy_from_slice(x);
    for i in 0..pad {
        out[pad + x.len() + i] = x[x.len() - 2 - i];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_mask_reconstructs_signal() {
        let stft = Stft::new(2048, 512);
        let length = 48_000;
        let mut signal = Vec::with_capacity(length);
        for i in 0..length {
            let t = i as f32 / 48_000.0;
            signal.push(
                0.4 * (2.0 * std::f32::consts::PI * 440.0 * t).sin()
                    + 0.2 * (2.0 * std::f32::consts::PI * 1234.0 * t).sin(),
            );
        }

        let spec = stft.forward(&signal);
        let mut mask = vec![0f32; spec.bins * spec.frames * 2];
        // Identity complex mask: 1 + 0i.
        for pair in mask.chunks_mut(2) {
            pair[0] = 1.0;
            pair[1] = 0.0;
        }

        let rebuilt = stft.inverse(&spec, &mask, length);
        let max_error = signal
            .iter()
            .zip(rebuilt.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0f32, f32::max);
        assert!(max_error < 1e-4, "max reconstruction error {max_error}");
    }

    #[test]
    #[should_panic(expected = "length must be at least")]
    fn inverse_rejects_length_shorter_than_the_spectrum_span() {
        let stft = Stft::new_unnormalized(2048, 441);
        let spec = stft.forward(&vec![0f32; 2048]);
        let mask = vec![0f32; spec.bins * spec.frames * 2];
        let _ = stft.inverse(&spec, &mask, 100);
    }

    #[test]
    #[should_panic(expected = "length must be at least")]
    fn inverse_from_spectrum_rejects_length_shorter_than_the_spectrum_span() {
        let stft = Stft::new_unnormalized(2048, 441);
        let spec = stft.forward(&vec![0f32; 2048]);
        let _ = stft.inverse_from_spectrum(&spec, &spec.re, &spec.im, 100);
    }

    #[test]
    fn fade_window_edges() {
        let fade = fade_window(100, 10, 10);
        assert!(fade[0] < 0.01);
        assert!(fade[50] > 0.99);
        assert!(fade[99] < 0.01);
    }

    #[test]
    fn fade_window_clamps_fades_longer_than_the_window() {
        assert_eq!(fade_window(10, 100, 100), fade_window(10, 10, 10));
        assert_eq!(fade_window(10, 0, 25).len(), 10);
        assert!(fade_window(0, 5, 5).is_empty());
    }

    #[test]
    fn spectrum_shape() {
        let stft = Stft::new(2048, 512);
        let spec = stft.forward(&vec![0f32; 48_000]);
        assert_eq!(spec.bins, 1025);
        assert_eq!(spec.frames, 1 + 48_000 / 512);
    }

    #[test]
    fn unnormalized_round_trip_44100() {
        let stft = Stft::new_unnormalized(2048, 441);
        let length = 352_800;
        let mut signal = Vec::with_capacity(length);
        for i in 0..length {
            let t = i as f32 / 44_100.0;
            signal.push(
                0.4 * (2.0 * std::f32::consts::PI * 440.0 * t).sin()
                    + 0.2 * (2.0 * std::f32::consts::PI * 1234.0 * t).sin(),
            );
        }

        let spec = stft.forward(&signal);
        assert_eq!(spec.bins, 1025);
        assert_eq!(spec.frames, 801);

        let rebuilt = stft.inverse_from_spectrum(&spec, &spec.re, &spec.im, length);
        let max_error = signal
            .iter()
            .zip(rebuilt.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0f32, f32::max);
        assert!(max_error < 1e-4, "max reconstruction error {max_error}");
    }

    #[test]
    fn unnormalized_spectrum_matches_direct_dft() {
        let stft = Stft::new_unnormalized(2048, 441);
        let signal: Vec<f32> = (0..2048)
            .map(|i| {
                let t = i as f32 / 44_100.0;
                0.4 * (2.0 * std::f32::consts::PI * 440.0 * t).sin()
                    + 0.2 * (2.0 * std::f32::consts::PI * 1234.0 * t).sin()
            })
            .collect();
        let spec = stft.forward(&signal);
        let padded = reflect_pad(&signal, stft.n_fft / 2);

        assert_eq!(spec.frames, 1 + signal.len() / stft.hop);
        for frame in [0usize, 2] {
            for bin in [0usize, 1, 10, 100, 512, 1024] {
                let mut re = 0.0f64;
                let mut im = 0.0f64;
                for n in 0..stft.n_fft {
                    let angle = -2.0 * PI * bin as f64 * n as f64 / stft.n_fft as f64;
                    let value = padded[frame * stft.hop + n] * stft.window[n];
                    re += value as f64 * angle.cos();
                    im += value as f64 * angle.sin();
                }
                let index = spec.index(bin, frame);
                assert!(
                    (spec.re[index] as f64 - re).abs() < 1e-3,
                    "real bin {bin} frame {frame}: {} vs {re}",
                    spec.re[index]
                );
                assert!(
                    (spec.im[index] as f64 - im).abs() < 1e-3,
                    "imag bin {bin} frame {frame}: {} vs {im}",
                    spec.im[index]
                );
            }
        }
    }
}
