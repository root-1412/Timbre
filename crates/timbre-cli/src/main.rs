use std::path::PathBuf;
use std::str::FromStr;

use anyhow::{Context, Result, anyhow};
use clap::{Parser, Subcommand};
use timbre_core::catalog::{ModelCatalog, ModelEntry, Task};
use timbre_core::hardware::{HardwareProfile, PlatformKey, current_platform_key};
use timbre_core::modelstore::ModelStore;
use timbre_core::recommend::{Recommendation, Recommender};
use timbre_core::update::{UpdateAsset, UpdateManifest, verified_update_asset, verify_asset_hash};
use timbre_engine::pipeline::{SeparationOptions, separate_file};

#[derive(Parser, Debug)]
#[command(
    name = "timbre",
    version,
    about = "Timbre core: hardware doctor, model catalog and update checks"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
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
enum ModelsCommand {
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
enum UpdateCommand {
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

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::Doctor { json, task } => doctor(json, task),
        Command::Catalog { json, task } => catalog(json, task),
        Command::Models { command } => models(command),
        Command::Update { command } => update(command),
        Command::Separate {
            model,
            input,
            out,
            threads,
            chunk_seconds,
            overlap_seconds,
        } => separate(model, input, out, threads, chunk_seconds, overlap_seconds),
    }
}

fn doctor(json: bool, task: Option<String>) -> Result<()> {
    let hardware = HardwareProfile::detect();
    let catalog = ModelCatalog::builtin().context("bundled catalog is invalid")?;

    let tasks: Vec<Task> = match task {
        Some(value) => vec![parse_task(&value)?],
        None => catalog.tasks(),
    };

    let results: Vec<(Task, Vec<Recommendation>)> = tasks
        .into_iter()
        .map(|task| (task, Recommender::evaluate(&catalog, &hardware, task)))
        .collect();

    if json {
        let payload = serde_json::json!({
            "hardware": hardware,
            "recommendations": results.iter().map(|(task, recommendations)| {
                serde_json::json!({ "task": task, "recommendations": recommendations })
            }).collect::<Vec<_>>()
        });
        println!("{}", serde_json::to_string_pretty(&payload)?);
        return Ok(());
    }

    println!("Timbre doctor");
    println!("  Platform   {}", hardware.platform_key());
    println!("  CPU        {}", hardware.cpu_brand);
    println!(
        "  Cores      {} physical / {} logical",
        hardware.physical_cores, hardware.logical_cores
    );
    println!(
        "  Memory     {} MB total, {} MB free{}",
        hardware.total_ram_mb,
        hardware.available_ram_mb,
        if hardware.is_low_ram_device {
            " (low-RAM device)"
        } else {
            ""
        }
    );
    match hardware.free_disk_mb {
        Some(free) => println!("  Disk       {free} MB free"),
        None => println!("  Disk       unknown"),
    }
    println!("  Features   {}", hardware.cpu_features.summary());
    println!();

    for (task, recommendations) in results {
        println!("{}", task.label());
        match recommendations
            .iter()
            .find(|recommendation| recommendation.is_usable())
        {
            Some(best) => print_recommendation_line(best),
            None => println!("  no model in the catalog fits this device"),
        }
        println!();
    }

    Ok(())
}

fn catalog(json: bool, task: Option<String>) -> Result<()> {
    let catalog = ModelCatalog::builtin().context("bundled catalog is invalid")?;
    let task = task.map(|value| parse_task(&value)).transpose()?;

    if json {
        if let Some(task) = task {
            let models: Vec<&ModelEntry> = catalog.for_task(task).collect();
            println!("{}", serde_json::to_string_pretty(&models)?);
        } else {
            println!("{}", serde_json::to_string_pretty(&catalog)?);
        }
        return Ok(());
    }

    println!(
        "{:<26} {:<20} {:<8} {:>9}  NAME",
        "ID", "TASK", "ENGINE", "SIZE"
    );
    for model in catalog
        .models
        .iter()
        .filter(|model| task.is_none_or(|task| model.task == task))
    {
        println!(
            "{:<26} {:<20} {:<8} {:>7} MB  {}",
            model.id,
            model.task.slug(),
            model.engine.to_string(),
            model.total_size_mb(),
            model.name
        );
    }
    Ok(())
}

fn models(command: ModelsCommand) -> Result<()> {
    let catalog = ModelCatalog::builtin().context("bundled catalog is invalid")?;
    match command {
        ModelsCommand::List { json, store } => {
            let store = open_store(store)?;
            let installed = store.list().context("could not read the model store")?;
            if json {
                println!("{}", serde_json::to_string_pretty(&installed)?);
                return Ok(());
            }
            if installed.is_empty() {
                println!("No models installed in {}", store.root().display());
                return Ok(());
            }
            println!("{:<26} {:<20} {:>8}  INSTALLED", "ID", "TASK", "FILES");
            for model in installed {
                println!(
                    "{:<26} {:<20} {:>8}  {}",
                    model.id,
                    model.task.slug(),
                    model.files.len(),
                    model.name
                );
            }
            Ok(())
        }
        ModelsCommand::Show { id } => {
            let model = catalog
                .find(&id)
                .with_context(|| format!("model `{id}` is not in the catalog"))?;
            print_model(model);
            Ok(())
        }
        ModelsCommand::Recommend { task, json } => {
            let hardware = HardwareProfile::detect();
            let tasks: Vec<Task> = match task {
                Some(value) => vec![parse_task(&value)?],
                None => catalog.tasks(),
            };
            let results: Vec<(Task, Vec<Recommendation>)> = tasks
                .into_iter()
                .map(|task| (task, Recommender::evaluate(&catalog, &hardware, task)))
                .collect();
            if json {
                let payload = results
                    .iter()
                    .map(|(task, recommendations)| {
                        serde_json::json!({ "task": task, "recommendations": recommendations })
                    })
                    .collect::<Vec<_>>();
                println!("{}", serde_json::to_string_pretty(&payload)?);
                return Ok(());
            }
            for (task, recommendations) in results {
                println!("{}", task.label());
                for recommendation in &recommendations {
                    print_recommendation_line(recommendation);
                }
                println!();
            }
            Ok(())
        }
        ModelsCommand::Verify { path, model } => {
            let entry = catalog
                .find(&model)
                .with_context(|| format!("model `{model}` is not in the catalog"))?;
            let files = ModelStore::verify(&path, entry)
                .with_context(|| format!("could not verify {}", path.display()))?;
            println!(
                "{} matches {} file(s) of {}{}",
                path.display(),
                files.len(),
                entry.name,
                if files.len() == entry.files.len() {
                    ""
                } else {
                    " (incomplete)"
                }
            );
            for file in files {
                println!("  {}  {}", file.sha256, file.name);
            }
            Ok(())
        }
        ModelsCommand::Import { path, model, store } => {
            let entry = catalog
                .find(&model)
                .with_context(|| format!("model `{model}` is not in the catalog"))?;
            let store = open_store(store)?;
            let installed = store
                .import(&path, entry)
                .with_context(|| format!("could not import {}", path.display()))?;
            println!(
                "Installed {} ({} file(s)) into {}",
                installed.name,
                installed.files.len(),
                store.models_dir().join(&installed.id).display()
            );
            Ok(())
        }
        ModelsCommand::Remove { id, store } => {
            let store = open_store(store)?;
            store
                .remove(&id)
                .with_context(|| format!("could not remove `{id}`"))?;
            println!("Removed {id}");
            Ok(())
        }
    }
}

fn resolve_update_public_key(flag: Option<String>) -> Result<String> {
    flag
        .or_else(|| option_env!("TIMBRE_UPDATE_PUBLIC_KEY").map(str::to_string))
        .map(|key| key.trim().to_string())
        .filter(|key| !key.is_empty())
        .ok_or_else(|| {
            anyhow!(
                "update verification requires --public-key or TIMBRE_UPDATE_PUBLIC_KEY at build time"
            )
        })
}

fn resolve_platform_key(platform: Option<String>) -> Result<PlatformKey> {
    match platform {
        Some(value) => value
            .parse::<PlatformKey>()
            .with_context(|| format!("invalid platform key `{value}`")),
        None => Ok(current_platform_key()),
    }
}

fn update(command: UpdateCommand) -> Result<()> {
    match command {
        UpdateCommand::Check {
            manifest,
            current,
            platform,
            public_key,
            json,
        } => {
            let manifest = UpdateManifest::fetch(&manifest)
                .with_context(|| format!("could not fetch {manifest}"))?;
            let platform = resolve_platform_key(platform)?;
            let current = current.unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string());
            let newer = manifest.is_newer_than(&current).with_context(|| {
                format!(
                    "could not compare versions {current} and {}",
                    manifest.version
                )
            })?;
            let public_key = resolve_update_public_key(public_key)?;
            let asset = verified_update_asset(&manifest, &platform, &public_key)
                .with_context(|| format!("could not verify manifest for platform {platform}"))?;

            if json {
                let payload = serde_json::json!({
                    "current": current,
                    "latest": manifest.version,
                    "update_available": newer,
                    "platform": platform,
                    "asset": asset,
                    "notes": manifest.notes,
                });
                println!("{}", serde_json::to_string_pretty(&payload)?);
                return Ok(());
            }

            println!("Current  {current}");
            println!("Latest   {}", manifest.version);
            println!("Platform {platform}");
            if newer {
                println!("Update available.");
                match asset {
                    Some(asset) => {
                        println!("  URL    {}", asset.url);
                        println!("  SHA256 {}", asset.sha256);
                        if let Some(size) = asset.size_bytes {
                            println!("  Size   {} MB", size / (1024 * 1024));
                        }
                    }
                    None => println!("  No artifact published for this platform."),
                }
            } else {
                println!("Already up to date.");
            }
            if !manifest.notes.is_empty() {
                println!("\n{}", manifest.notes);
            }
            Ok(())
        }
        UpdateCommand::Verify {
            path,
            manifest,
            platform,
            public_key,
            sha256,
        } => {
            if let Some(manifest_url) = manifest {
                let manifest = UpdateManifest::fetch(&manifest_url)
                    .with_context(|| format!("could not fetch {manifest_url}"))?;
                let platform = resolve_platform_key(platform)?;
                let public_key = resolve_update_public_key(public_key)?;
                let asset = verified_update_asset(&manifest, &platform, &public_key)
                    .with_context(|| format!("could not verify manifest for platform {platform}"))?
                    .ok_or_else(|| {
                        anyhow!("manifest publishes no artifact for platform `{platform}`")
                    })?;
                verify_asset_hash(&path, asset)
                    .with_context(|| format!("could not verify {}", path.display()))?;
                println!(
                    "{} matches the manifest SHA-256 and signature",
                    path.display()
                );
                return Ok(());
            }

            let Some(sha256) = sha256 else {
                return Err(anyhow!("pass --manifest or --sha256"));
            };
            let asset = UpdateAsset {
                url: String::new(),
                sha256,
                size_bytes: None,
                signature: None,
            };
            verify_asset_hash(&path, &asset)
                .with_context(|| format!("could not verify {}", path.display()))?;
            println!("{} matches the expected SHA-256", path.display());
            Ok(())
        }
    }
}

fn separate(
    model: PathBuf,
    input: PathBuf,
    out: PathBuf,
    threads: usize,
    chunk_seconds: f64,
    overlap_seconds: f64,
) -> Result<()> {
    let options = SeparationOptions {
        threads,
        chunk_seconds,
        overlap_seconds,
    };
    let mut last_percent = -1i32;
    let result = separate_file(&model, &input, &out, &options, &mut |fraction, stage| {
        let percent = (fraction * 100.0).round() as i32;
        if percent != last_percent {
            eprint!("\r{percent:3}%  {stage:<36}");
            last_percent = percent;
        }
    })
    .with_context(|| format!("could not separate {}", input.display()))?;
    eprintln!("\r100%  done                                ");
    println!("Stems written to {}", result.output_dir.display());
    for path in result.output_paths() {
        println!("  {}", path.display());
    }
    println!(
        "Peak clean {:.3}, RMS {:.1} dBFS",
        timbre_engine::wav::peak(&result.clean),
        timbre_engine::wav::rms_db(&result.clean)
    );
    Ok(())
}

fn open_store(path: Option<PathBuf>) -> Result<ModelStore> {
    match path {
        Some(path) => Ok(ModelStore::open(path)),
        None => ModelStore::default_store().context("could not find the user data directory"),
    }
}

fn parse_task(value: &str) -> Result<Task> {
    Task::from_str(value).map_err(|error| anyhow::anyhow!(error))
}

fn print_model(model: &ModelEntry) {
    println!("{} ({})", model.name, model.id);
    println!("  Task      {}", model.task.label());
    println!("  Engine    {}", model.engine.label());
    println!("  Version   {}", model.version);
    println!("  License   {}", model.license);
    println!("  Size      {} MB", model.total_size_mb());
    println!("  Download  {}", model.download_page);
    println!("  Stems     {}", model.requirements.stems.join(", "));
    println!(
        "  Memory    {} MB minimum, {} MB recommended",
        model.requirements.min_ram_mb, model.requirements.recommended_ram_mb
    );
    println!(
        "  Platforms {}",
        if model.requirements.platforms.is_empty() {
            "any".to_string()
        } else {
            model
                .requirements
                .platforms
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        }
    );
    println!("  {}", model.description);
    println!("  Files:");
    for file in &model.files {
        println!(
            "    {:<32} {:>7} MB  {}",
            file.name,
            file.size_bytes / (1024 * 1024),
            file.sha256
        );
    }
}

fn print_recommendation_line(recommendation: &Recommendation) {
    let model = &recommendation.model;
    println!(
        "  [{}] {} — {} MB, {}",
        recommendation.verdict.label(),
        model.name,
        model.total_size_mb(),
        model.license
    );
    for reason in &recommendation.reasons {
        println!("      • {reason}");
    }
    for warning in &recommendation.warnings {
        println!("      ! {warning}");
    }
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

    #[test]
    fn update_public_key_flag_is_trimmed_and_empty_is_rejected() {
        assert_eq!(
            resolve_update_public_key(Some("  abc123  ".to_string())).unwrap(),
            "abc123"
        );
        assert!(resolve_update_public_key(Some("   ".to_string())).is_err());
    }

    #[test]
    fn platform_resolution_uses_override_or_current_device() {
        let override_key = resolve_platform_key(Some("Windows-AMD64".to_string())).unwrap();
        assert_eq!(override_key.as_str(), "windows-x86_64");
        assert_eq!(resolve_platform_key(None).unwrap(), current_platform_key());
        assert!(resolve_platform_key(Some("linux".to_string())).is_err());
    }
}
