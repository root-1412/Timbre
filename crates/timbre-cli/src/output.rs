use std::path::PathBuf;

use anyhow::{Context, Result};
use timbre_core::catalog::ModelEntry;
use timbre_core::catalog::recommend::Recommendation;
use timbre_core::store::modelstore::ModelStore;

pub(crate) fn open_store(path: Option<PathBuf>) -> Result<ModelStore> {
    match path {
        Some(path) => Ok(ModelStore::open(path)),
        None => ModelStore::default_store().context("could not find the user data directory"),
    }
}

pub(crate) fn print_model(model: &ModelEntry) {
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

pub(crate) fn print_recommendation_line(recommendation: &Recommendation) {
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
    fn open_store_uses_the_explicit_root() {
        let root = PathBuf::from("/tmp/timbre-cli-store-test");
        let store = open_store(Some(root.clone())).unwrap();
        assert_eq!(store.root(), root.as_path());
    }
}
