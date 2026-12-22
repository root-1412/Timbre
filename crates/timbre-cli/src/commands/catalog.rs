use anyhow::{Context, Result};
use timbre_core::catalog::{ModelCatalog, ModelEntry};

use crate::commands::parse_task;

pub(crate) fn run(json: bool, task: Option<String>) -> Result<()> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_rejects_unknown_task_filters() {
        let error = run(true, Some("not-a-task".to_string()))
            .unwrap_err()
            .to_string();
        assert!(error.contains("unknown task"), "{error}");
    }
}
