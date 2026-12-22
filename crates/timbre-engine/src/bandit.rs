//! Bandit v2 ONNX inference.
//!
//! Input: orthonormal STFT scaled by [`crate::stft::Stft::model_scale`], shape
//! `[1, bins, frames, 2]`. Output: three complex masks (dialogue, music,
//! effects), shape `[1, 3, bins, frames, 2]`.

use std::path::Path;

use ort::session::Session;
use ort::value::Tensor;

use crate::error::{EngineError, Result};
use crate::stft::Spectrum;

pub struct BanditModel {
    session: Session,
    threads: usize,
}

impl BanditModel {
    /// Load a Bandit ONNX model for inference.
    ///
    /// # Errors
    /// Returns [`EngineError::Model`] when the ONNX Runtime session cannot be
    /// configured or the model file cannot be loaded.
    pub fn load(path: &Path, threads: usize) -> Result<Self> {
        let (session, threads) = crate::onnx::load_session("Bandit", path, threads)?;
        Ok(BanditModel { session, threads })
    }

    pub fn threads(&self) -> usize {
        self.threads
    }

    /// Predict the three masks for one chunk, laid out `[3][bins][frames][2]`
    /// (dialogue, music, effects).
    ///
    /// # Errors
    /// Returns [`EngineError::Inference`] when the input tensor cannot be built,
    /// ONNX Runtime fails, or the output shape is not the expected
    /// `[1, 3, bins, frames, 2]`.
    pub fn predict_masks(&mut self, spec: &Spectrum, model_scale: f32) -> Result<Vec<f32>> {
        let bins = spec.bins();
        let frames = spec.frames();

        let input = pack_spectrum(spec, model_scale);
        let tensor = Tensor::from_array(([1usize, bins, frames, 2], input)).map_err(|error| {
            EngineError::Inference(format!("could not build the Bandit input tensor: {error}"))
        })?;
        let outputs = self
            .session
            .run(ort::inputs![tensor])
            .map_err(|error| EngineError::Inference(format!("Bandit inference failed: {error}")))?;

        let output = &outputs[0];
        let (shape, data) = output.try_extract_tensor::<f32>().map_err(|error| {
            EngineError::Inference(format!("Bandit output is not a float tensor: {error}"))
        })?;
        extract_masks(data, shape, bins, frames)
    }
}

fn pack_spectrum(spec: &Spectrum, model_scale: f32) -> Vec<f32> {
    let mut input = Vec::with_capacity(spec.bins() * spec.frames() * 2);
    for bin in 0..spec.bins() {
        for frame in 0..spec.frames() {
            let index = spec.index(bin, frame);
            input.push(spec.re()[index] * model_scale);
            input.push(spec.im()[index] * model_scale);
        }
    }
    input
}

fn extract_masks(data: &[f32], shape: &[i64], bins: usize, frames: usize) -> Result<Vec<f32>> {
    let expected = 3 * bins * frames * 2;
    let expected_shape = [1i64, 3, bins as i64, frames as i64, 2];
    if shape != expected_shape.as_slice() || data.len() != expected {
        return Err(EngineError::Inference(format!(
            "Bandit returned {} floats with shape {:?}; expected {} ([1,3,{}, {},2])",
            data.len(),
            shape,
            expected,
            bins,
            frames
        )));
    }
    Ok(data.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spectrum(bins: usize, frames: usize) -> Spectrum {
        Spectrum::new(
            bins,
            frames,
            (0..bins * frames).map(|i| i as f32).collect(),
            (0..bins * frames).map(|i| -(i as f32) * 0.5).collect(),
        )
        .unwrap()
    }

    #[test]
    fn pack_spectrum_scales_and_interleaves_bins_frames_complex() {
        let spec = spectrum(2, 3);
        let packed = pack_spectrum(&spec, 2.0);
        assert_eq!(packed.len(), 2 * 3 * 2);
        assert_eq!(&packed[0..2], &[0.0, 0.0]);
        let index = spec.index(1, 2);
        let offset = spec.index(1, 2) * 2;
        assert_eq!(packed[offset], spec.re()[index] * 2.0);
        assert_eq!(packed[offset + 1], spec.im()[index] * 2.0);
    }

    #[test]
    fn extract_masks_accepts_expected_size_and_rejects_other_shapes() {
        let masks = extract_masks(&[0.0; 3 * 2 * 4 * 2], &[1, 3, 2, 4, 2], 2, 4).unwrap();
        assert_eq!(masks.len(), 3 * 2 * 4 * 2);
        let error = extract_masks(&[0.0; 3], &[1, 3, 2, 4, 2], 2, 4).unwrap_err();
        assert!(error.to_string().contains("expected"));
        let wrong_shape = extract_masks(&[0.0; 3 * 2 * 4 * 2], &[1, 3, 4, 2, 2], 2, 4).unwrap_err();
        assert!(wrong_shape.to_string().contains("expected"));
    }
}
