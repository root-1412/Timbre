use anyhow::{Context, Result};
use timbre_core::catalog::recommend::{Recommendation, Recommender};
use timbre_core::catalog::{ModelCatalog, Task};
use timbre_core::hardware::HardwareProfile;

use crate::commands::parse_actionable_task;
use crate::output::print_recommendation_line;

pub(crate) fn run(json: bool, task: Option<String>) -> Result<()> {
    let hardware = HardwareProfile::detect();
    let catalog = ModelCatalog::builtin().context("bundled catalog is invalid")?;

    let tasks: Vec<Task> = match task {
        Some(value) => vec![parse_actionable_task(&value)?],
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doctor_rejects_planned_tasks_before_printing() {
        let error = run(true, Some("denoise".to_string()))
            .unwrap_err()
            .to_string();
        assert!(error.contains("not available in this build"), "{error}");
    }
}
