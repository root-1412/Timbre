#[cfg(target_os = "linux")]
use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    #[cfg(target_os = "linux")]
    {
        // The dev binary finds the staged CrispASR runtime next to itself;
        // bundled Linux packages place the runtime libraries in the Tauri
        // resource directory (`/usr/lib/Timbre` for deb/AppImage). Staging is
        // handled after Cargo builds CrispASR by scripts/dev-tauri.mjs and
        // scripts/stage-linux-runtime.rs.
        println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN");
        println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN/../lib/Timbre");
        if let Some(profile_dir) = profile_dir() {
            println!("cargo:rustc-link-search=native={}", profile_dir.display());
        }
    }

    tauri_build::build();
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
