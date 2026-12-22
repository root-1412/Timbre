//! Timbre core.
//!
//! Platform-independent logic shared by the desktop app, the Android shell and
//! the `timbre` CLI:
//!
//! - [`hardware`] probes the device locally so a fitting model can be suggested.
//! - [`cache`] prunes decoded audio files from the cache directory.
//! - [`catalog`] describes the installable models (task, engine, files, license,
//!   hardware requirements).
//! - [`recommend`] ranks the catalog for a device and task.
//! - [`modelstore`] verifies and stores user-installed model files.
//! - [`preflight`] runs cheap checks before a long job to fail fast.
//! - [`update`] reads signed update manifests and verifies artifacts.
//!
//! Nothing in this crate accesses the network unless explicitly asked to fetch
//! an update manifest or catalog.

pub mod cache;
pub mod catalog;
pub mod hardware;

mod atomic;
pub mod modelstore;
pub mod preflight;
pub mod recommend;
pub mod settings;
pub mod update;

pub use catalog::{Engine, ModelCatalog, ModelEntry, ModelFile, Requirements, Task};
pub use hardware::{CpuFeatures, HardwareProfile, current_platform_key};
pub use modelstore::{InstalledModel, ModelStore, ModelStoreError};
pub use recommend::{Recommendation, Recommender, Verdict};
pub use settings::{SettingsError, TimbreSettings};
pub use update::{UpdateAsset, UpdateError, UpdateManifest, download_asset};
