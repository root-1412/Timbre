use anyhow::{Context, Result};
use timbre_core::catalog::recommend::{Recommendation, Recommender};
use timbre_core::catalog::{ModelCatalog, Task};
use timbre_core::hardware::HardwareProfile;
use timbre_core::store::modelstore::ModelStore;

use crate::cli::ModelsCommand;
use crate::commands::parse_actionable_task;
use crate::output::{open_store, print_model, print_recommendation_line};

pub(crate) fn run(command: ModelsCommand) -> Result<()> {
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
                Some(value) => vec![parse_actionable_task(&value)?],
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn show_rejects_unknown_catalog_models() {
        let error = run(ModelsCommand::Show {
            id: "missing-model".to_string(),
        })
        .unwrap_err()
        .to_string();
        assert!(error.contains("is not in the catalog"), "{error}");
    }
}
