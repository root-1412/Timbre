use std::path::PathBuf;

use clap::{Parser, Subcommand};

#[derive(Parser, Debug)]
#[command(
    name = "timbre",
    version,
    about = "Timbre core: hardware doctor, model catalog and update checks"
)]
pub(crate) struct Cli {
    #[command(subcommand)]
    pub(crate) command: Command,
}

#[derive(Subcommand, Debug)]
pub(crate) enum Command {
    /// Detect this device and show the recommended model for each task.
    Doctor {
        #[arg(long)]
        json: bool,
        /// Only show this task (clean-media, music-4stem, denoise, transcription, text-prompt-separation).
        #[arg(long)]
        task: Option<String>,
    },
    /// Inspect the bundled model catalog.
    Catalog {
        #[arg(long)]
        json: bool,
        #[arg(long)]
        task: Option<String>,
    },
    /// Work with installed model files.
    Models {
        #[command(subcommand)]
        command: ModelsCommand,
    },
    /// Check for app updates from a signed manifest.
    Update {
        #[command(subcommand)]
        command: UpdateCommand,
    },
    /// Separate a 48 kHz WAV into dialogue, music and effects with Bandit v2.
    Separate {
        #[arg(long)]
        model: PathBuf,
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[arg(long, default_value_t = 4)]
        threads: usize,
        #[arg(long, default_value_t = 6.0)]
        chunk_seconds: f64,
        #[arg(long, default_value_t = 1.0)]
        overlap_seconds: f64,
    },
}

#[derive(Subcommand, Debug)]
pub(crate) enum ModelsCommand {
    /// List the models installed in the app-owned store.
    List {
        #[arg(long)]
        json: bool,
        #[arg(long)]
        store: Option<PathBuf>,
    },
    /// Show one catalog entry.
    Show { id: String },
    /// Rank models for this device.
    Recommend {
        #[arg(long)]
        task: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Verify a downloaded file or folder without importing it.
    Verify {
        path: PathBuf,
        #[arg(long)]
        model: String,
    },
    /// Verify and copy a model into the app-owned store.
    Import {
        path: PathBuf,
        #[arg(long)]
        model: String,
        #[arg(long)]
        store: Option<PathBuf>,
    },
    /// Remove an installed model.
    Remove {
        id: String,
        #[arg(long)]
        store: Option<PathBuf>,
    },
}

#[derive(Subcommand, Debug)]
pub(crate) enum UpdateCommand {
    /// Fetch a `latest.json` manifest and compare it with the current version.
    Check {
        #[arg(long)]
        manifest: String,
        #[arg(long)]
        current: Option<String>,
        #[arg(long)]
        platform: Option<String>,
        /// Ed25519 public key (hex) for verifying the manifest signature.
        /// Defaults to the build-time TIMBRE_UPDATE_PUBLIC_KEY.
        #[arg(long)]
        public_key: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Verify a downloaded artifact against a manifest (hash and signature)
    /// or an expected SHA-256 (hash only).
    Verify {
        path: PathBuf,
        /// Verify against this manifest's asset for --platform (or this device).
        #[arg(long)]
        manifest: Option<String>,
        /// Platform key used with --manifest (defaults to this device).
        #[arg(long)]
        platform: Option<String>,
        /// Ed25519 public key (hex); defaults to the build-time TIMBRE_UPDATE_PUBLIC_KEY.
        #[arg(long)]
        public_key: Option<String>,
        /// Check only the SHA-256 hash when no manifest is supplied.
        #[arg(long, conflicts_with = "manifest")]
        sha256: Option<String>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_check_accepts_platform_and_public_key_arguments() {
        let cli = Cli::try_parse_from([
            "timbre",
            "update",
            "check",
            "--manifest",
            "https://example.test/latest.json",
            "--platform",
            "android-arm64",
            "--public-key",
            "abc",
            "--json",
        ])
        .expect("the update check arguments should parse");

        match cli.command {
            Command::Update {
                command:
                    UpdateCommand::Check {
                        platform,
                        public_key,
                        json,
                        ..
                    },
            } => {
                assert_eq!(platform.as_deref(), Some("android-arm64"));
                assert_eq!(public_key.as_deref(), Some("abc"));
                assert!(json);
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn update_verify_rejects_manifest_and_sha256_together() {
        let result = Cli::try_parse_from([
            "timbre",
            "update",
            "verify",
            "artifact.bin",
            "--manifest",
            "https://example.test/latest.json",
            "--sha256",
            "abc",
        ]);
        assert!(result.is_err());
    }
}
