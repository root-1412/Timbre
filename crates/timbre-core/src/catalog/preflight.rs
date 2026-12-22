//! Cheap checks that run before a long separation or transcription job.
//!
//! The goal is to fail in a second with an actionable message instead of
//! failing ten minutes into a job: missing input, missing FFmpeg, not enough
//! RAM, or not enough disk for the decoded audio and stems.

use serde::Serialize;

/// How bad an issue is. Errors block the job; warnings do not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
}

/// One problem found by the preflight checks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PreflightIssue {
    pub severity: Severity,
    pub message: String,
}

impl PreflightIssue {
    fn error(message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Error,
            message: message.into(),
        }
    }

    fn warning(message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Warning,
            message: message.into(),
        }
    }
}

/// Raw numbers used by the pure resource check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PreflightInput {
    pub required_disk_mb: u64,
    pub free_disk_mb: Option<u64>,
    pub required_ram_mb: u64,
    pub available_ram_mb: u64,
}

/// Disk needed for the decoded input plus the four output stems.
///
/// Separation decodes the source to 48 kHz stereo f32, then writes one
/// temporary WAV and four stem WAVs: roughly five copies of 384 KB/s, plus
/// half a gigabyte of headroom for the model's scratch files.
pub fn separation_workspace_mb(duration_secs: f64) -> u64 {
    scaled_mb(duration_secs, 1.92, 512)
}

/// Disk needed for BS-RoFormer 4-stem separation: the decoded input, the
/// temporary f32 stems and the four pcm16 output stems, plus headroom.
pub fn music_separation_workspace_mb(duration_secs: f64) -> u64 {
    scaled_mb(duration_secs, 2.5, 512)
}

/// RAM needed to hold the decoded input and the working stems during Clean
/// Media separation. The full-length source and four full-length stems are
/// kept in memory across channels, so this grows linearly with duration.
pub fn clean_separation_ram_mb(duration_secs: f64) -> u64 {
    scaled_mb(duration_secs, 3.85, 512)
}

/// RAM needed to hold the decoded input and the streaming working set during
/// BS-RoFormer 4-stem separation.
pub fn music_separation_ram_mb(duration_secs: f64) -> u64 {
    scaled_mb(duration_secs, 0.4, 512)
}

fn scaled_mb(duration_secs: f64, mb_per_second: f64, headroom_mb: u64) -> u64 {
    if !duration_secs.is_finite() || duration_secs <= 0.0 {
        return headroom_mb;
    }
    (duration_secs * mb_per_second).ceil() as u64 + headroom_mb
}

/// Check the resources a job needs against what the machine has.
pub fn check(input: PreflightInput) -> Vec<PreflightIssue> {
    let mut issues = Vec::new();

    match input.free_disk_mb {
        Some(free_disk_mb) if free_disk_mb < input.required_disk_mb => {
            issues.push(PreflightIssue::error(format!(
                "Not enough free disk space: the job needs about {} MB and only {} MB is free.",
                input.required_disk_mb, free_disk_mb
            )));
        }
        Some(_) => {}
        None => issues.push(unknown_disk_space_warning()),
    }

    if input.available_ram_mb < input.required_ram_mb {
        issues.push(PreflightIssue::error(format!(
            "This model needs at least {} MB of RAM and only {} MB is available right now.",
            input.required_ram_mb, input.available_ram_mb
        )));
    }

    issues
}

/// True when at least one issue blocks the job.
pub fn has_errors(issues: &[PreflightIssue]) -> bool {
    issues.iter().any(|issue| issue.severity == Severity::Error)
}

/// A warning for jobs whose duration could not be measured.
pub fn unknown_duration_warning() -> PreflightIssue {
    PreflightIssue::warning(
        "Could not measure the input duration, so disk space could not be checked.",
    )
}

/// A warning for systems whose free disk space could not be probed.
pub fn unknown_disk_space_warning() -> PreflightIssue {
    PreflightIssue::warning("Could not measure free disk space, so disk space was not checked.")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(disk: u64, free: u64, ram: u64, available: u64) -> PreflightInput {
        PreflightInput {
            required_disk_mb: disk,
            free_disk_mb: Some(free),
            required_ram_mb: ram,
            available_ram_mb: available,
        }
    }

    #[test]
    fn plenty_of_resources_has_no_issues() {
        let issues = check(input(2_000, 50_000, 4_096, 8_000));
        assert!(issues.is_empty());
    }

    #[test]
    fn insufficient_disk_space_is_an_error() {
        let issues = check(input(2_000, 500, 4_096, 8_000));
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].severity, Severity::Error);
        assert!(issues[0].message.to_lowercase().contains("disk"));
        assert!(issues[0].message.contains("2000"));
        assert!(issues[0].message.contains("500"));
        assert!(has_errors(&issues));
    }

    #[test]
    fn unknown_disk_space_is_a_warning_not_an_error() {
        let mut input = input(2_000, 0, 4_096, 8_000);
        input.free_disk_mb = None;
        let issues = check(input);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].severity, Severity::Warning);
        assert!(issues[0].message.to_lowercase().contains("disk"));
        assert!(!has_errors(&issues));
    }

    #[test]
    fn insufficient_ram_is_an_error() {
        let issues = check(input(2_000, 50_000, 8_192, 4_000));
        assert_eq!(issues.len(), 1);
        assert!(issues[0].message.to_lowercase().contains("ram"));
        assert!(has_errors(&issues));
    }

    #[test]
    fn exact_disk_requirement_passes() {
        let issues = check(input(2_000, 2_000, 4_096, 8_000));
        assert!(issues.is_empty());
    }

    #[test]
    fn both_short_reports_two_errors() {
        let issues = check(input(2_000, 500, 8_192, 4_000));
        assert_eq!(issues.len(), 2);
        assert!(issues.iter().all(|issue| issue.severity == Severity::Error));
        assert!(has_errors(&issues));
    }

    #[test]
    fn workspace_scales_with_duration() {
        assert_eq!(separation_workspace_mb(600.0), 1_664);
        assert_eq!(separation_workspace_mb(0.0), 512);
        assert_eq!(separation_workspace_mb(-5.0), 512);
        assert_eq!(separation_workspace_mb(f64::NAN), 512);
    }

    #[test]
    fn music_workspace_scales_with_duration() {
        assert_eq!(music_separation_workspace_mb(600.0), 2_012);
        assert_eq!(music_separation_workspace_mb(0.0), 512);
        assert_eq!(music_separation_workspace_mb(-5.0), 512);
        assert_eq!(music_separation_workspace_mb(f64::NAN), 512);
    }

    #[test]
    fn clean_ram_scales_with_duration() {
        assert_eq!(clean_separation_ram_mb(600.0), 2_822);
        assert_eq!(clean_separation_ram_mb(0.0), 512);
        assert_eq!(clean_separation_ram_mb(-5.0), 512);
        assert_eq!(clean_separation_ram_mb(f64::NAN), 512);
        assert!(clean_separation_ram_mb(36_000.0) > 4_096);
    }

    #[test]
    fn music_ram_scales_with_duration() {
        assert_eq!(music_separation_ram_mb(600.0), 752);
        assert_eq!(music_separation_ram_mb(0.0), 512);
        assert_eq!(music_separation_ram_mb(-5.0), 512);
        assert_eq!(music_separation_ram_mb(f64::NAN), 512);
    }

    #[test]
    fn music_preflight_is_more_restrictive_than_clean_for_long_files() {
        const LONG_SECONDS: f64 = 36_000.0;
        assert_eq!(separation_workspace_mb(LONG_SECONDS), 69_632);
        assert_eq!(music_separation_workspace_mb(LONG_SECONDS), 90_512);
        assert!(
            music_separation_workspace_mb(LONG_SECONDS) > separation_workspace_mb(LONG_SECONDS)
        );
        assert_eq!(music_separation_ram_mb(LONG_SECONDS), 14_912);
        assert!(music_separation_ram_mb(LONG_SECONDS) > 4_096);
    }
}
