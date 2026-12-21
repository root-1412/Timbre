//! Copy the CrispASR/GGML runtime DLLs next to the Windows release executable.
//!
//! Tauri's Windows webview and the CrispASR bindings look for DLLs beside the
//! executable, while CMake writes them into the Cargo build-script output tree.
//! This helper is compiled and run by `beforeBundleCommand` so the files exist
//! before NSIS packages them. It only uses the standard library so it can run
//! with a plain `rustc` invocation on a fresh Windows runner.

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process;
use std::time::SystemTime;

fn main() {
    let mut args = env::args().skip(1);
    let profile_dir = PathBuf::from(args.next().unwrap_or_else(|| "target/release".into()));
    if args.next().is_some() {
        eprintln!("usage: stage-windows-runtime [profile-dir]");
        process::exit(1);
    }
    if let Err(error) = stage(&profile_dir) {
        eprintln!("error: {error}");
        process::exit(1);
    }
}

fn stage(profile_dir: &Path) -> Result<Vec<PathBuf>, String> {
    let redist = env::var_os("VCToolsRedistDir")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    let system_root = env::var_os("SystemRoot")
        .or_else(|| env::var_os("WINDIR"))
        .map(PathBuf::from);
    stage_with_sources(profile_dir, redist.as_deref(), system_root.as_deref())
}

fn stage_with_sources(
    profile_dir: &Path,
    redist_root: Option<&Path>,
    system_root: Option<&Path>,
) -> Result<Vec<PathBuf>, String> {
    let build_dir = newest_build_dir(profile_dir)?;
    let mut dlls = find_runtime_dlls(&build_dir)?;
    let vcomp = find_vcomp140(redist_root, system_root)?;
    dlls.insert(
        "vcomp140.dll".to_string(),
        ("vcomp140.dll".to_string(), vcomp),
    );
    fs::create_dir_all(profile_dir).map_err(|error| {
        format!(
            "could not create runtime directory {}: {error}",
            profile_dir.display()
        )
    })?;

    let mut staged = Vec::with_capacity(dlls.len());
    for (_, (name, source)) in dlls {
        let destination = profile_dir.join(&name);
        fs::copy(&source, &destination).map_err(|error| {
            format!(
                "could not copy {} to {}: {error}",
                source.display(),
                destination.display()
            )
        })?;
        staged.push(destination);
    }
    println!(
        "staged {} Windows runtime DLLs in {}",
        staged.len(),
        profile_dir.display()
    );
    Ok(staged)
}

/// CrispASR uses the MSVC OpenMP runtime; Tauri's `bundleVCRuntime` only
/// copies the base C/C++ runtime DLLs, so stage x64 `vcomp140.dll` too.
fn find_vcomp140(
    redist_root: Option<&Path>,
    system_root: Option<&Path>,
) -> Result<PathBuf, String> {
    if let Some(root) = redist_root {
        let mut matches = Vec::new();
        collect_vcomp140(root, &mut matches);
        matches.retain(|path| {
            path.components().any(|component| {
                component
                    .as_os_str()
                    .to_string_lossy()
                    .eq_ignore_ascii_case("x64")
            })
        });
        matches.sort();
        if let Some(found) = matches.into_iter().next() {
            return Ok(found);
        }
    }
    if let Some(root) = system_root {
        let candidate = root.join("System32").join("vcomp140.dll");
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    Err(
        "could not find x64 vcomp140.dll in VCToolsRedistDir or System32; install the Visual C++ x64 OpenMP runtime".to_string(),
    )
}

fn collect_vcomp140(dir: &Path, matches: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            collect_vcomp140(&path, matches);
        } else if file_type.is_file()
            && path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.eq_ignore_ascii_case("vcomp140.dll"))
        {
            matches.push(path);
        }
    }
}

/// Locate the newest `CrispASR` CMake tree under `<profile>/build`.
fn newest_build_dir(profile_dir: &Path) -> Result<PathBuf, String> {
    let build_root = profile_dir.join("build");
    let packages = fs::read_dir(&build_root).map_err(|error| {
        format!(
            "could not read Cargo build directory {}: {error}",
            build_root.display()
        )
    })?;

    let mut newest: Option<(SystemTime, PathBuf)> = None;
    for package in packages.flatten() {
        let Ok(hashes) = fs::read_dir(package.path()) else {
            continue;
        };
        for hash in hashes.flatten() {
            let candidate = hash.path().join("out").join("crispasr-build");
            if !candidate.is_dir() {
                continue;
            }
            let modified = fs::metadata(&candidate)
                .and_then(|metadata| metadata.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            if newest
                .as_ref()
                .is_none_or(|(current, _)| modified > *current)
            {
                newest = Some((modified, candidate));
            }
        }
    }

    newest.map(|(_, path)| path).ok_or_else(|| {
        format!(
            "no CrispASR build tree found under {}; build on Windows with the MSVC toolchain first",
            build_root.display()
        )
    })
}

/// Find `crispasr.dll` and every `ggml*.dll` in the build tree.
fn find_runtime_dlls(build_dir: &Path) -> Result<BTreeMap<String, (String, PathBuf)>, String> {
    let mut candidates: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
    collect_dlls(build_dir, &mut candidates);

    if candidates.is_empty() {
        return Err(format!(
            "no crispasr.dll or ggml*.dll runtime files found under {}",
            build_dir.display()
        ));
    }

    let has_crisp = candidates.contains_key("crispasr.dll");
    let ggml_count = candidates
        .keys()
        .filter(|name| name.starts_with("ggml") && name.ends_with(".dll"))
        .count();
    if !has_crisp || ggml_count == 0 {
        let names: Vec<&str> = candidates
            .values()
            .filter_map(|paths| paths.first())
            .filter_map(|path| path.file_name().and_then(|name| name.to_str()))
            .collect();
        return Err(format!(
            "incomplete CrispASR runtime under {}: need crispasr.dll and at least one ggml*.dll, found {:?}",
            build_dir.display(),
            names
        ));
    }

    let mut selected = BTreeMap::new();
    for (key, paths) in candidates {
        let source = choose_candidate(paths)?;
        let name = source
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| format!("invalid runtime file name {}", source.display()))?
            .to_string();
        selected.insert(key, (name, source));
    }
    Ok(selected)
}

fn collect_dlls(dir: &Path, candidates: &mut BTreeMap<String, Vec<PathBuf>>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            collect_dlls(&path, candidates);
            continue;
        }
        if !file_type.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let key = name.to_ascii_lowercase();
        if key == "crispasr.dll" || (key.starts_with("ggml") && key.ends_with(".dll")) {
            candidates.entry(key).or_default().push(path);
        }
    }
}

/// Prefer the `Release` configuration when CMake generated copies in several
/// configuration folders; otherwise keep the newest file.
fn choose_candidate(mut paths: Vec<PathBuf>) -> Result<PathBuf, String> {
    if paths.len() == 1 {
        return Ok(paths.remove(0));
    }
    paths.sort();
    let release: Vec<PathBuf> = paths
        .iter()
        .filter(|path| {
            path.components()
                .any(|component| component.as_os_str().to_string_lossy() == "Release")
        })
        .cloned()
        .collect();
    let pool = if release.is_empty() { paths } else { release };
    let mut best: Option<(SystemTime, PathBuf)> = None;
    for path in pool {
        let modified = fs::metadata(&path)
            .and_then(|metadata| metadata.modified())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        if best.as_ref().is_none_or(|(current, _)| modified > *current) {
            best = Some((modified, path));
        }
    }
    best.map(|(_, path)| path)
        .ok_or_else(|| "could not choose a CrispASR runtime DLL".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let stamp = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let path = env::temp_dir().join(format!(
                "tafseel-stage-windows-{label}-{}-{stamp}",
                process::id()
            ));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn make_build(profile: &Path, package: &str, hash: &str, age: Duration) -> PathBuf {
        let build = profile
            .join("build")
            .join(package)
            .join(hash)
            .join("out")
            .join("crispasr-build");
        fs::create_dir_all(build.join("bin").join("Release")).unwrap();
        fs::write(build.join("bin/Release/crispasr.dll"), b"crisp").unwrap();
        fs::write(build.join("bin/Release/ggml.dll"), b"ggml").unwrap();
        fs::write(build.join("bin/Release/ggml-base.dll"), b"base").unwrap();
        let now = SystemTime::now();
        let _ = filetime_stamp(&build, now - age);
        build
    }

    fn make_vcomp_redist(root: &Path) -> PathBuf {
        let x64 = root.join("x64").join("Microsoft.VC143.OpenMP");
        fs::create_dir_all(&x64).unwrap();
        fs::write(x64.join("vcomp140.dll"), b"vcomp-x64").unwrap();
        let x86 = root.join("x86").join("Microsoft.VC143.OpenMP");
        fs::create_dir_all(&x86).unwrap();
        fs::write(x86.join("vcomp140.dll"), b"vcomp-x86").unwrap();
        x64
    }

    fn stage_fixture(temp: &TempDir, profile: &Path) -> Result<Vec<PathBuf>, String> {
        let redist = temp.0.join("redist");
        make_vcomp_redist(&redist);
        stage_with_sources(profile, Some(&redist), None)
    }

    fn filetime_stamp(_path: &Path, _time: SystemTime) -> Result<(), String> {
        // Directory mtimes cannot be set with std; test ordering by creating
        // the trees in sequence and sleeping briefly instead.
        Ok(())
    }

    #[test]
    fn stages_nested_release_dlls_next_to_the_executable() {
        let temp = TempDir::new("stage");
        let profile = temp.0.join("target/release");
        let build = make_build(&profile, "crispasr-sys", "hash1", Duration::ZERO);
        fs::write(build.join("bin/Release/ggml-cpu.dll"), b"cpu").unwrap();
        fs::write(build.join("bin/Release/readme.txt"), b"ignore").unwrap();

        let staged = stage_fixture(&temp, &profile).unwrap();
        assert_eq!(staged.len(), 5);
        assert_eq!(fs::read(profile.join("crispasr.dll")).unwrap(), b"crisp");
        assert_eq!(fs::read(profile.join("ggml.dll")).unwrap(), b"ggml");
        assert_eq!(fs::read(profile.join("ggml-base.dll")).unwrap(), b"base");
        assert_eq!(fs::read(profile.join("ggml-cpu.dll")).unwrap(), b"cpu");
        assert!(!profile.join("readme.txt").exists());
    }

    #[test]
    fn selects_the_newest_crispasr_build_tree() {
        let temp = TempDir::new("newest");
        let profile = temp.0.join("target/release");
        let old = make_build(&profile, "crispasr-sys", "old", Duration::ZERO);
        std::thread::sleep(Duration::from_millis(20));
        let new = make_build(&profile, "crispasr-sys", "new", Duration::ZERO);
        fs::write(old.join("bin/Release/ggml.dll"), b"old").unwrap();
        fs::write(new.join("bin/Release/ggml.dll"), b"new").unwrap();
        std::thread::sleep(Duration::from_millis(20));
        // Touch the newest tree so its directory mtime is definitely latest.
        fs::write(new.join("bin/Release/ggml-extra.dll"), b"extra").unwrap();
        let _ = fs::metadata(&new).unwrap().modified().unwrap();

        assert_eq!(newest_build_dir(&profile).unwrap(), new);
    }

    #[test]
    fn prefers_the_release_configuration_when_duplicate_names_exist() {
        let temp = TempDir::new("release");
        let profile = temp.0.join("target/release");
        let build = make_build(&profile, "crispasr-sys", "hash", Duration::ZERO);
        fs::create_dir_all(build.join("bin/Debug")).unwrap();
        fs::write(build.join("bin/Debug/ggml.dll"), b"debug").unwrap();

        stage_fixture(&temp, &profile).unwrap();
        assert_eq!(fs::read(profile.join("ggml.dll")).unwrap(), b"ggml");
    }

    #[test]
    fn rejects_a_tree_missing_crispasr_dll() {
        let temp = TempDir::new("missing");
        let profile = temp.0.join("target/release");
        let build = profile.join("build/crispasr-sys/hash/out/crispasr-build/bin/Release");
        fs::create_dir_all(&build).unwrap();
        fs::write(build.join("ggml.dll"), b"ggml").unwrap();

        let error = stage_fixture(&temp, &profile).unwrap_err();
        assert!(error.contains("need crispasr.dll"));
    }

    #[test]
    fn rejects_an_empty_build_tree() {
        let temp = TempDir::new("empty");
        let profile = temp.0.join("target/release");
        fs::create_dir_all(profile.join("build/crispasr-sys/hash/out/crispasr-build")).unwrap();

        let error = stage_fixture(&temp, &profile).unwrap_err();
        assert!(error.contains("no crispasr.dll or ggml*.dll"));
    }

    #[test]
    fn stages_vcomp140_preferring_the_x64_msvc_redistributable() {
        let temp = TempDir::new("vcomp");
        let profile = temp.0.join("target/release");
        make_build(&profile, "crispasr-sys", "hash", Duration::ZERO);
        let redist = temp.0.join("redist");
        make_vcomp_redist(&redist);

        let staged = stage_with_sources(&profile, Some(&redist), None).unwrap();
        assert_eq!(staged.len(), 4);
        assert_eq!(
            fs::read(profile.join("vcomp140.dll")).unwrap(),
            b"vcomp-x64"
        );
    }

    #[test]
    fn finds_vcomp140_in_system32_when_no_redist_is_configured() {
        let temp = TempDir::new("vcomp-system");
        let system_root = temp.0.join("Windows");
        let system32 = system_root.join("System32");
        fs::create_dir_all(&system32).unwrap();
        fs::write(system32.join("vcomp140.dll"), b"vcomp-system").unwrap();

        let found = find_vcomp140(None, Some(&system_root)).unwrap();
        assert_eq!(found, system32.join("vcomp140.dll"));
    }

    #[test]
    fn rejects_a_missing_vcomp140_runtime() {
        let error = find_vcomp140(None, None).unwrap_err();
        assert!(error.contains("vcomp140.dll"));
    }
}
