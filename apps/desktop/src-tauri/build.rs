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
    let out_dir = std::env::var_os("OUT_DIR")?;
    profile_dir_from(&profile, Path::new(&out_dir))
}

#[cfg(target_os = "linux")]
fn profile_dir_from(profile: &str, out_dir: &Path) -> Option<PathBuf> {
    out_dir
        .ancestors()
        .find(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name == profile)
        })
        .map(Path::to_path_buf)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn profile_dir_finds_the_profile_ancestor() {
        let out_dir = Path::new("/tmp/target/debug/build/app/out");
        assert_eq!(
            profile_dir_from("debug", out_dir),
            Some(PathBuf::from("/tmp/target/debug"))
        );
        assert_eq!(profile_dir_from("release", out_dir), None);
    }
}
