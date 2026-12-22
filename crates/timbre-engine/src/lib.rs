//! Timbre audio engine.
//!
//! - [`stft`] implements the Bandit-compatible STFT/iSTFT.
//! - [`wav`] reads and writes WAV files.
//! - [`bandit`] runs Bandit v2 through ONNX Runtime.
//! - [`pipeline`] chunked end-to-end separation.

pub mod bandit;
pub mod bs_roformer;
pub mod edit;
pub mod error;
pub mod mix;
pub mod pipeline;
pub mod stft;
pub mod wav;

pub use bandit::BanditModel;
pub use bs_roformer::{BsRoformerModel, MUSIC_SAMPLE_RATE, MusicSeparationOptions};
pub use edit::{EditOptions, render_edit};
pub use error::{Context, EngineError, Result};
pub use mix::{MixInput, render_mix};
pub use pipeline::{SAMPLE_RATE, SeparationOptions, SeparationResult, separate_file};
pub use stft::{Spectrum, Stft, fade_window};
pub use wav::{Audio, Pcm16Writer, read_wav, write_f32, write_pcm16};
