//! Timbre core.
//!
//! Platform-independent logic shared by the desktop app, the Android shell and
//! the `timbre` CLI:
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
//! - [`update`] reads signed update manifests and verifies artifacts.
//!
//! Nothing in this crate accesses the network unless explicitly asked to fetch
//! an update manifest or catalog.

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
