//! Timbre core.
//!
//! Platform-independent logic used by the desktop app and the `timbre` CLI:
//!
//! - [`paths`] owns the Timbre app-data and temp directory layout.
//! - [`hardware`] probes the device locally so a fitting model can be suggested.
//! - [`cache`] owns decoded-audio cache paths and pruning.
//! - [`media`] decodes input media through the external FFmpeg executable.
//! - [`catalog`] describes the installable models (task, engine, files, license,
//!   hardware requirements).
//! - [`recommend`] ranks the catalog for a device and task.
//! - [`modelstore`] verifies and stores user-installed model files.
//! - [`hash`] computes file digests shared by model and update verification.
//! - [`preflight`] runs cheap checks before a long job to fail fast.
//! - [`settings`] persists desktop backend settings with typed errors.
//! - [`update`] reads signed update manifests and verifies artifacts.
//!
//! The Android app is native Kotlin and does not link this crate; it shares the
//! bundled catalog JSON (`assets/catalog/models.json`) and mirrors the catalog
//! and recommendation contracts in Kotlin. The audio engine is intentionally
//! independent of this crate.
//!
//! The catalog is compiled into the crate. The only network access is the
//! update-manifest fetch and artifact download in [`update`] when a caller
//! explicitly asks for them.

pub mod cache;
pub mod catalog;
pub mod hardware;
pub mod hash;
pub mod media;

mod atomic;
pub mod modelstore;
pub mod paths;
pub mod preflight;
pub mod recommend;
pub mod settings;
pub mod update;
