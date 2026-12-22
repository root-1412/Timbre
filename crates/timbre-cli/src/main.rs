mod cli;
mod commands;
mod output;

use anyhow::Result;
use clap::Parser;

use cli::{Cli, Command};

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::Doctor { json, task } => commands::doctor::run(json, task),
        Command::Catalog { json, task } => commands::catalog::run(json, task),
        Command::Models { command } => commands::models::run(command),
        Command::Update { command } => commands::update::run(command),
        Command::Separate {
            model,
            input,
            out,
            threads,
            chunk_seconds,
            overlap_seconds,
        } => commands::separate::run(model, input, out, threads, chunk_seconds, overlap_seconds),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doctor_subcommand_parses_through_the_binary_cli() {
        let cli = Cli::try_parse_from(["timbre-cli", "doctor", "--json"]).unwrap();
        assert!(matches!(
            cli.command,
            Command::Doctor {
                json: true,
                task: None
            }
        ));
    }
}
