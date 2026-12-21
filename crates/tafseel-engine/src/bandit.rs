//! Bandit v2 ONNX inference.
//!
//! Input: orthonormal STFT scaled by [`crate::stft::Stft::model_scale`], shape
//! `[1, bins, frames, 2]`. Output: three complex masks (dialogue, music,
//! effects), shape `[1, 3, bins, frames, 2]`.

use std::path::Path;

use anyhow::{Context, Result, bail};
use ort::session::Session;
use ort::value::Tensor;

use crate::stft::Spectrum;

pub struct BanditModel {
    session: Session,
    threads: usize,
}

impl BanditModel {
    pub fn load(path: &Path, threads: usize) -> Result<Self> {
        let threads = threads.max(1);
        let session = Session::builder()
            .context("could not create the ONNX Runtime session builder")?
            .with_intra_threads(threads)
            .context("could not set the ONNX Runtime thread count")?
            .commit_from_file(path)
            .with_context(|| format!("could not load Bandit model {}", path.display()))?;
        Ok(BanditModel { session, threads })
    }

    pub fn threads(&self) -> usize {
        self.threads
    }

    /// Run one chunk and return the three masks laid out
    /// `[3][bins][frames][2]`.
    pub fn run(&mut self, spec: &Spectrum, model_scale: f32) -> Result<Vec<f32>> {
        let bins = spec.bins;
        let frames = spec.frames;

        let mut input = Vec::with_capacity(bins * frames * 2);
        for bin in 0..bins {
            for frame in 0..frames {
                let index = spec.index(bin, frame);
                input.push(spec.re[index] * model_scale);
                input.push(spec.im[index] * model_scale);
            }
        }

        let tensor = Tensor::from_array(([1usize, bins, frames, 2], input))
            .context("could not build the Bandit input tensor")?;
        let outputs = self
            .session
            .run(ort::inputs![tensor])
            .context("Bandit inference failed")?;

        let output = &outputs[0];
        let (shape, data) = output
            .try_extract_tensor::<f32>()
            .context("Bandit output is not a float tensor")?;

        let expected = 3 * bins * frames * 2;
        if data.len() != expected {
            bail!(
                "Bandit returned {} floats with shape {:?}; expected {} ([1,3,{}, {},2])",
                data.len(),
                shape,
                expected,
                bins,
                frames
            );
        }

        Ok(data.to_vec())
    }
}
