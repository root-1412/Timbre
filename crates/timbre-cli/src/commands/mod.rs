pub(crate) mod catalog;
pub(crate) mod doctor;
pub(crate) mod models;
pub(crate) mod separate;
pub(crate) mod update;

use std::str::FromStr;

use anyhow::{Result, anyhow};
use timbre_core::catalog::Task;

pub(crate) fn parse_task(value: &str) -> Result<Task> {
    Task::from_str(value).map_err(|error| anyhow::anyhow!(error))
}

pub(crate) fn parse_actionable_task(value: &str) -> Result<Task> {
    let task = parse_task(value)?;
    if !task.is_actionable() {
        return Err(anyhow!(
            "task `{}` is not available in this build",
            task.slug()
        ));
    }
    Ok(task)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_task_accepts_aliases_and_rejects_unknown_values() {
        assert_eq!(parse_task("clean").unwrap(), Task::CleanMedia);
        assert_eq!(parse_task("sam").unwrap(), Task::TextPromptSeparation);
        assert!(parse_task("not-a-task").is_err());
    }

    #[test]
    fn parse_actionable_task_rejects_planned_capabilities() {
        assert_eq!(
            parse_actionable_task("transcription").unwrap(),
            Task::Transcription
        );
        let error = parse_actionable_task("denoise").unwrap_err().to_string();
        assert!(error.contains("not available in this build"), "{error}");
    }
}
