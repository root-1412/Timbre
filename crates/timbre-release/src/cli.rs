use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};

#[derive(Parser, Debug)]
#[command(
    name = "timbre-release",
    version,
    about = "Timbre release helper: version checks and latest.json manifests"
)]
pub(crate) struct Cli {
    #[command(subcommand)]
    pub(crate) command: Command,
}

#[derive(Subcommand, Debug)]
pub(crate) enum Command {
    /// Generate the `latest.json` update manifest for a GitHub Release.
    Manifest(ManifestArgs),
    /// Print the public key for `TIMBRE_UPDATE_SIGNING_KEY`.
    PublicKey,
    /// Check that a release tag matches the versions in the repository.
    CheckVersion(CheckVersionArgs),
}

#[derive(Args, Debug)]
pub(crate) struct ManifestArgs {
    /// Release version (for example `0.2.0` or `v0.2.0`).
    #[arg(long)]
    pub(crate) version: String,
    /// GitHub release tag used in download URLs (defaults to `v<version>`).
    #[arg(long)]
    pub(crate) tag: Option<String>,
    /// GitHub repository in `OWNER/REPO` form.
    #[arg(long)]
    pub(crate) repository: String,
    /// Release notes included in the manifest.
    #[arg(long, default_value = "")]
    pub(crate) notes: String,
    /// Artifact in `PLATFORM=PATH` form, for example `linux-x86_64=Timbre.AppImage`.
    #[arg(long = "asset", value_name = "PLATFORM=PATH")]
    pub(crate) assets: Vec<String>,
    /// Rollout percentage (0-100).
    #[arg(long, default_value_t = 100)]
    pub(crate) rollout: u8,
    /// RFC 3339 timestamp; defaults to the current UTC time.
    #[arg(long)]
    pub(crate) published_at: Option<String>,
    /// Write the manifest to this path instead of stdout.
    #[arg(long)]
    pub(crate) output: Option<PathBuf>,
}

#[derive(Args, Debug)]
pub(crate) struct CheckVersionArgs {
    /// Release tag (for example `v0.2.0`).
    #[arg(long)]
    pub(crate) tag: String,
    /// Repository root; defaults to the current directory.
    #[arg(long, default_value = ".")]
    pub(crate) root: PathBuf,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_arguments_parse_with_defaults_and_repeated_assets() {
        let cli = Cli::try_parse_from([
            "timbre-release",
            "manifest",
            "--version",
            "1.2.3",
            "--repository",
            "root-1412/Timbre",
            "--asset",
            "linux-x86_64=AppImage",
            "--asset",
            "windows-x86_64=setup.exe",
        ])
        .unwrap();
        let Command::Manifest(args) = cli.command else {
            panic!("expected manifest command");
        };
        assert_eq!(args.version, "1.2.3");
        assert_eq!(args.assets.len(), 2);
        assert_eq!(args.rollout, 100);
        assert!(args.tag.is_none());
    }

    #[test]
    fn check_version_arguments_parse() {
        let cli =
            Cli::try_parse_from(["timbre-release", "check-version", "--tag", "v1.2.3"]).unwrap();
        let Command::CheckVersion(args) = cli.command else {
            panic!("expected check-version command");
        };
        assert_eq!(args.tag, "v1.2.3");
        assert_eq!(args.root, PathBuf::from("."));
    }
}
