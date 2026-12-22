mod cli;
mod format;
mod manifest;
mod version;

use anyhow::Result;
use clap::Parser;

use cli::{Cli, Command};

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::Manifest(args) => manifest::run(args),
        Command::PublicKey => manifest::public_key_command(),
        Command::CheckVersion(args) => version::run(args),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_key_command_parses_through_the_binary_cli() {
        let cli = Cli::try_parse_from(["timbre-release", "public-key"]).unwrap();
        assert!(matches!(cli.command, Command::PublicKey));
    }
}
