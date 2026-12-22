//! Stages the CrispASR/GGML shared libraries for Linux bundles.
//!
//! Run from `apps/desktop/src-tauri` by `build.beforeBundleCommand` after the
//! release build has finished. `cargo` may run this crate's build script before
//! the `crispasr-sys` dependency has produced its libraries, so bundling waits
//! until here to copy and patch them.

use std::fs;
use std::path::PathBuf;

#[path = "runtime_stage.rs"]
#[allow(dead_code)]
mod runtime_stage;

use runtime_stage::{newest_runtime_dir, patch_elf_runpath, RUNTIME_LIBRARIES};

fn main() {
    if let Err(error) = run() {
        eprintln!("stage-linux-runtime: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let profile_dir = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("target/release"));
    run_with(profile_dir)
}

fn run_with(profile_dir: PathBuf) -> Result<(), String> {
    fs::create_dir_all(&profile_dir)
        .map_err(|error| format!("could not create {}: {error}", profile_dir.display()))?;

    let runtime_dir = newest_runtime_dir(&profile_dir.join("build")).ok_or_else(|| {
        format!(
            "no CrispASR build tree found under {}",
            profile_dir.join("build").display()
        )
    })?;

    for (relative_source, file_name) in RUNTIME_LIBRARIES {
        let source = runtime_dir.join(relative_source);
        if !source.is_file() {
            return Err(format!(
                "missing runtime library {} in {}",
                relative_source,
                runtime_dir.display()
            ));
        }
        let destination = profile_dir.join(file_name);
        fs::copy(&source, &destination).map_err(|error| {
            format!(
                "could not copy {} to {}: {error}",
                source.display(),
                destination.display()
            )
        })?;
        patch_elf_runpath(&destination, "$ORIGIN").map_err(|error| {
            format!(
                "could not patch the runpath of {}: {error}",
                destination.display()
            )
        })?;
    }

    println!(
        "staged {} runtime libraries in {}",
        RUNTIME_LIBRARIES.len(),
        profile_dir.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_profile_reports_a_missing_build_tree() {
        let directory = std::env::temp_dir().join(format!(
            "timbre-stage-linux-runtime-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&directory);
        fs::create_dir_all(&directory).unwrap();

        let error = run_with(directory.clone()).unwrap_err();
        assert!(error.contains("no CrispASR build tree"), "{}", error);
        assert!(directory.is_dir());
        let _ = fs::remove_dir_all(&directory);
    }
}
