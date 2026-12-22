//! Timbre audio engine.
//!
//! - [`stft`] implements the Bandit-compatible STFT/iSTFT.
//! - [`wav`] reads and writes WAV files.
//! - [`bandit`] runs Bandit v2 through ONNX Runtime.
//! - [`bs_roformer`] runs BS-RoFormer four-stem music separation.
//! - [`edit`] renders trim, fades, and gain for one track.
//! - [`error`] defines the engine error type.
//! - [`mix`] mixes stems with gain, pan, and offsets.
//! - [`pipeline`] chunked end-to-end separation.

pub mod bandit;
pub mod bs_roformer;
pub mod edit;
pub mod error;
pub mod mix;
mod onnx;
pub mod pipeline;
pub mod stft;
pub mod wav;
