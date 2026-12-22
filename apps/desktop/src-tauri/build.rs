#[cfg(target_os = "linux")]
use std::fs;
#[cfg(target_os = "linux")]
use std::path::{Path, PathBuf};

#[cfg(target_os = "linux")]
#[path = "../scripts/runtime_stage.rs"]
#[allow(dead_code)]
mod runtime_stage;

#[cfg(target_os = "linux")]
use runtime_stage::{newest_runtime_dir, patch_elf_runpath};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    #[cfg(target_os = "linux")]
    {
        // The dev binary finds the CrispASR runtime next to itself; bundled
        // Linux packages place the runtime libraries in the Tauri resource
        // directory (`/usr/lib/Timbre` for deb/AppImage).
        println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN");
        println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN/../lib/Timbre");
    }

    tauri_build::build();

    #[cfg(target_os = "linux")]
    {
        // Stage runtime libraries for local dev runs when the dependency build
        // tree is already available. Linux release bundles are staged later by
        // `beforeBundleCommand` (scripts/stage-linux-runtime.rs), after Cargo
        // has definitely finished building CrispASR.
        if let Some(profile_dir) = profile_dir() {
            println!("cargo:rustc-link-search=native={}", profile_dir.display());
            copy_runtime_libraries(&profile_dir, &profile_dir);
        }
    }
}

#[cfg(target_os = "linux")]
fn profile_dir() -> Option<PathBuf> {
    let profile = std::env::var("PROFILE").ok()?;
    std::env::var_os("OUT_DIR")
        .map(PathBuf::from)
        .and_then(|out_dir| {
            out_dir
                .ancestors()
                .find(|path| {
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| name == profile)
                })
                .map(Path::to_path_buf)
        })
}

/// Copy libcrispasr/libggml next to the binary so `$ORIGIN` resolves them.
///
/// Cargo builds dependencies before this build script runs, so the CrispASR
/// build tree already exists when this executes.
#[cfg(target_os = "linux")]
fn copy_runtime_libraries(build_profile_dir: &Path, destination_dir: &Path) {
    let Some(runtime_dir) = newest_runtime_dir(&build_profile_dir.join("build")) else {
        return;
    };

    for relative in ["src", "ggml/src"] {
        let Ok(entries) = fs::read_dir(runtime_dir.join(relative)) else {
            continue;
        };
        for entry in entries.flatten() {
            let source = entry.path();
            let Some(name) = source.file_name().map(|name| name.to_owned()) else {
                continue;
            };
            if !name.to_string_lossy().contains(".so") {
                continue;
            }
            let destination = destination_dir.join(&name);
            if let Err(error) = fs::copy(&source, &destination) {
                println!(
                    "cargo:warning=could not copy {} next to the binary: {error}",
                    source.display()
                );
                continue;
            }
            if let Err(error) = patch_elf_runpath(&destination, "$ORIGIN") {
                println!(
                    "cargo:warning=could not patch the runpath of {}: {error}",
                    destination.display()
                );
            }
        }
    }
}
