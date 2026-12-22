//! Verify the packaged Linux bundles contain the complete runtime.
//!
//! Usage:
//!   rustc apps/desktop/scripts/verify-linux-bundle.rs -o /tmp/verify-linux-bundle
//!   /tmp/verify-linux-bundle [bundle-dir-or-deb-or-appimage ...]
//!
//! With no arguments it checks every `.deb` and `.AppImage` under
//! `src-tauri/target/release/bundle` (run from `apps/desktop`).

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[path = "runtime_stage.rs"]
#[allow(dead_code)]
mod runtime_stage;

use runtime_stage::{read_elf_dynamic, ElfDynamic, RUNTIME_LIBRARIES};

fn main() {
    if let Err(error) = run() {
        eprintln!("bundle verification failed: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let arguments: Vec<OsString> = std::env::args_os().skip(1).collect();
    let artifacts = if arguments.is_empty() {
        default_artifacts()?
    } else {
        arguments.into_iter().map(PathBuf::from).collect()
    };
    if artifacts.is_empty() {
        return Err("no Linux bundles found; build with `npm run tauri -- build --bundles deb appimage`".into());
    }

    let mut files = Vec::new();
    for artifact in artifacts {
        collect_artifacts(&artifact, &mut files)?;
    }
    if files.is_empty() {
        return Err("no .deb or .AppImage artifacts were found".into());
    }

    let mut temp = TempDir::new()?;
    for artifact in &files {
        match artifact.extension().and_then(|ext| ext.to_str()) {
            Some("deb") => verify_deb(artifact, &mut temp)?,
            Some("AppImage") => verify_appimage(artifact, &mut temp)?,
            _ => return Err(format!("unsupported bundle path: {}", artifact.display())),
        }
    }
    println!("verified {} Linux bundle(s)", files.len());
    Ok(())
}

fn collect_artifacts(path: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    if path.is_dir() {
        let mut entries: Vec<PathBuf> = fs::read_dir(path)
            .map_err(|error| format!("could not read {}: {error}", path.display()))?
            .flatten()
            .map(|entry| entry.path())
            .collect();
        entries.sort();
        for entry in entries {
            if entry.file_name().and_then(|name| name.to_str()) == Some("tools") {
                continue;
            }
            collect_artifacts(&entry, out)?;
        }
        return Ok(());
    }
    match path.extension().and_then(|ext| ext.to_str()) {
        Some("deb") | Some("AppImage") => out.push(path.to_path_buf()),
        _ => {}
    }
    Ok(())
}

fn default_artifacts() -> Result<Vec<PathBuf>, String> {
    let bundle_dir = PathBuf::from("src-tauri/target/release/bundle");
    if !bundle_dir.is_dir() {
        // Also support running from the repository root or script directory.
        for candidate in [
            PathBuf::from("apps/desktop/src-tauri/target/release/bundle"),
            PathBuf::from("../src-tauri/target/release/bundle"),
        ] {
            if candidate.is_dir() {
                return Ok(vec![candidate]);
            }
        }
        return Err(format!(
            "bundle directory not found: {}",
            bundle_dir.display()
        ));
    }
    Ok(vec![bundle_dir])
}

fn verify_deb(deb: &Path, temp: &mut TempDir) -> Result<(), String> {
    println!("checking deb {}", deb.display());
    let work = temp.child("deb")?;
    let deb = fs::canonicalize(deb)
        .map_err(|error| format!("could not resolve {}: {error}", deb.display()))?;
    run_command(Command::new("ar").arg("x").arg(&deb).current_dir(&work))?;
    let data = fs::read_dir(&work)
        .map_err(|error| format!("could not list {}: {error}", work.display()))?
        .flatten()
        .map(|entry| entry.path())
        .find(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("data.tar"))
        })
        .ok_or_else(|| "deb archive has no data.tar payload".to_string())?;
    let root = work.join("root");
    fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    run_command(Command::new("tar").arg("-xf").arg(&data).arg("-C").arg(&root))?;

    let binary = root.join("usr/bin/timbre-desktop");
    let resource_dir = root.join("usr/lib/Timbre");
    verify_binary(
        &binary,
        &resource_dir,
        &[resource_dir.join("gstreamer-1.0/libgsttauriasset.so")],
    )?;
    verify_runtime_libs(&resource_dir)?;
    verify_deb_runpath(&binary)?;
    Ok(())
}

fn verify_deb_runpath(binary: &Path) -> Result<(), String> {
    let info = elf_dynamic(binary)?;
    let runpath = info.runpath.unwrap_or_default();
    if !runpath.split(':').any(|entry| entry == "$ORIGIN/../lib/Timbre") {
        return Err(format!(
            "{} is missing the packaged resource RUNPATH ($ORIGIN/../lib/Timbre), found {:?}",
            binary.display(),
            runpath
        ));
    }
    Ok(())
}

fn verify_appimage(appimage: &Path, temp: &mut TempDir) -> Result<(), String> {
    println!("checking AppImage {}", appimage.display());
    let work = temp.child("appimage")?;
    let appimage = fs::canonicalize(appimage)
        .map_err(|error| format!("could not resolve {}: {error}", appimage.display()))?;
    let output = Command::new(&appimage)
        .arg("--appimage-extract")
        .current_dir(&work)
        .output()
        .map_err(|error| format!("could not extract AppImage: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "AppImage extraction failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let root = work.join("squashfs-root");
    let binary = root.join("usr/bin/timbre-desktop");
    let resource_dir = root.join("usr/lib/Timbre");
    verify_binary(
        &binary,
        &resource_dir,
        &[
            resource_dir.join("gstreamer-1.0/libgsttauriasset.so"),
            root.join("usr/lib/gstreamer-1.0/libgsttauriasset.so"),
        ],
    )?;

    // linuxdeploy copies the NEEDED libraries into usr/lib as well; the app
    // may resolve either copy, so every present copy must be self-contained.
    let system_lib_dir = root.join("usr/lib");
    verify_runtime_libs(&resource_dir)?;
    verify_runtime_libs(&system_lib_dir)?;
    Ok(())
}

fn verify_binary(binary: &Path, resource_dir: &Path, plugins: &[PathBuf]) -> Result<(), String> {
    if !binary.is_file() {
        return Err(format!("missing binary {}", binary.display()));
    }
    if !resource_dir.is_dir() {
        return Err(format!("missing resource directory {}", resource_dir.display()));
    }
    if !plugins.iter().any(|plugin| plugin.is_file()) {
        let expected: Vec<String> = plugins
            .iter()
            .map(|plugin| plugin.display().to_string())
            .collect();
        return Err(format!(
            "missing GStreamer asset plugin (expected one of {})",
            expected.join(", ")
        ));
    }
    let info = elf_dynamic(binary)?;
    if !info.needed.iter().any(|lib| lib == "libcrispasr.so.1") {
        return Err(format!(
            "{} does not link libcrispasr.so.1",
            binary.display()
        ));
    }
    let runpath = info.runpath.unwrap_or_default();
    if !runpath.split(':').any(|entry| entry.starts_with("$ORIGIN")) {
        return Err(format!(
            "{} has no $ORIGIN RUNPATH (found {:?})",
            binary.display(),
            runpath
        ));
    }
    Ok(())
}

fn verify_runtime_libs(lib_dir: &Path) -> Result<(), String> {
    for &(_, name) in RUNTIME_LIBRARIES {
        let path = lib_dir.join(name);
        if !path.is_file() {
            return Err(format!(
                "missing runtime library {} (expected in {})",
                path.display(),
                lib_dir.display()
            ));
        }
        let info = elf_dynamic(&path)?;
        let runpath = info.runpath.unwrap_or_default();
        // libggml-base has no bundled dependencies and therefore no RUNPATH.
        let needs_origin = name != "libggml-base.so.1";
        if runpath.contains('/') || (needs_origin && runpath != "$ORIGIN") {
            return Err(format!(
                "{} must use the $ORIGIN RUNPATH, found {:?}",
                path.display(),
                runpath
            ));
        }
    }

    let crisp = elf_dynamic(&lib_dir.join("libcrispasr.so.1"))?;
    for needed in ["libggml.so.1", "libggml-base.so.1", "libggml-cpu.so.1"] {
        if !crisp.needed.iter().any(|lib| lib == needed) {
            return Err(format!(
                "libcrispasr.so.1 in {} does not depend on {needed}",
                lib_dir.display()
            ));
        }
    }
    Ok(())
}

fn run_command(command: &mut Command) -> Result<(), String> {
    let output = command
        .output()
        .map_err(|error| format!("could not run {:?}: {error}", command))?;
    if !output.status.success() {
        return Err(format!(
            "{:?} failed: {}",
            command,
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(())
}

fn elf_dynamic(path: &Path) -> Result<ElfDynamic, String> {
    let bytes =
        fs::read(path).map_err(|error| format!("could not read {}: {error}", path.display()))?;
    read_elf_dynamic(&bytes).map_err(|error| format!("{}: {error}", path.display()))
}

struct TempDir {
    path: PathBuf,
    counter: usize,
}

impl TempDir {
    fn new() -> Result<Self, String> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
        let id = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "timbre-verify-linux-bundle-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).map_err(|error| error.to_string())?;
        Ok(Self { path, counter: 0 })
    }

    fn child(&mut self, prefix: &str) -> Result<PathBuf, String> {
        self.counter += 1;
        let path = self.path.join(format!("{prefix}-{}", self.counter));
        fs::create_dir_all(&path).map_err(|error| error.to_string())?;
        Ok(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put_u16(bytes: &mut [u8], offset: usize, value: u16) {
        bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
    }

    fn put_u32(bytes: &mut [u8], offset: usize, value: u32) {
        bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn put_u64(bytes: &mut [u8], offset: usize, value: u64) {
        bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }

    /// Build a minimal ELF64 with a dynamic section, optional `DT_NEEDED`
    /// names, and an optional `DT_RUNPATH`.
    fn synthetic_elf_with(
        needed: &[&str],
        runpath: Option<&str>,
        include_dynamic_section: bool,
    ) -> Vec<u8> {
        let mut strings = vec![0u8];
        let mut needed_offsets = Vec::new();
        for name in needed {
            needed_offsets.push(strings.len());
            strings.extend_from_slice(name.as_bytes());
            strings.push(0);
        }
        let runpath_offset = runpath.map(|path| {
            let offset = strings.len();
            strings.extend_from_slice(path.as_bytes());
            strings.push(0);
            offset
        });
        let dynamic_entries =
            1 + needed.len() + if runpath.is_some() { 1 } else { 0 } + 1;
        let section_offset = 64usize;
        let section_size = 64usize;
        let section_count = 3usize;
        let dynamic_offset = section_offset + section_size * section_count;
        let dynamic_size = dynamic_entries * 16;
        let string_table_offset = dynamic_offset + dynamic_size;
        let mut bytes = vec![0u8; string_table_offset + strings.len()];

        bytes[0..4].copy_from_slice(b"\x7fELF");
        bytes[4] = 2;
        bytes[5] = 1;
        put_u64(&mut bytes, 0x28, section_offset as u64);
        put_u16(&mut bytes, 0x3A, section_size as u16);
        put_u16(&mut bytes, 0x3C, section_count as u16);

        // Section header 1: SHT_DYNAMIC at 128.
        if include_dynamic_section {
            put_u32(&mut bytes, 128 + 4, 6);
            put_u64(&mut bytes, 128 + 24, dynamic_offset as u64);
            put_u64(&mut bytes, 128 + 32, dynamic_size as u64);
        }
        // Section header 2: SHT_STRTAB at 192, mapped at address 0x1000.
        put_u32(&mut bytes, 192 + 4, 3);
        put_u64(&mut bytes, 192 + 16, 0x1000);
        put_u64(&mut bytes, 192 + 24, string_table_offset as u64);
        put_u64(&mut bytes, 192 + 32, strings.len() as u64);

        let mut position = dynamic_offset;
        put_u64(&mut bytes, position, 5);
        put_u64(&mut bytes, position + 8, 0x1000);
        position += 16;
        for offset in needed_offsets {
            put_u64(&mut bytes, position, 1);
            put_u64(&mut bytes, position + 8, offset as u64);
            position += 16;
        }
        if let Some(offset) = runpath_offset {
            put_u64(&mut bytes, position, 15);
            put_u64(&mut bytes, position + 8, offset as u64);
            position += 16;
        }
        put_u64(&mut bytes, position, 0);
        put_u64(&mut bytes, position + 8, 0);

        bytes[string_table_offset..].copy_from_slice(&strings);
        bytes
    }

    fn synthetic_elf(needed: &[&str], runpath: Option<&str>) -> Vec<u8> {
        synthetic_elf_with(needed, runpath, true)
    }

    fn write_elf(path: &Path, needed: &[&str], runpath: Option<&str>) {
        fs::write(path, synthetic_elf(needed, runpath)).unwrap();
    }

    #[test]
    fn elf_dynamic_reads_needed_libraries_and_runpath() {
        let mut temp = TempDir::new().unwrap();
        let elf = temp.child("valid").unwrap().join("libtest.so");
        fs::write(
            &elf,
            synthetic_elf(&["libggml.so.1", "libcrispasr.so.1"], Some("$ORIGIN")),
        )
        .unwrap();

        let info = elf_dynamic(&elf).unwrap();
        assert_eq!(info.needed, vec!["libggml.so.1", "libcrispasr.so.1"]);
        assert_eq!(info.runpath.as_deref(), Some("$ORIGIN"));
    }

    #[test]
    fn elf_dynamic_allows_a_file_without_runpath() {
        let mut temp = TempDir::new().unwrap();
        let elf = temp.child("no-runpath").unwrap().join("libggml-base.so.1");
        fs::write(&elf, synthetic_elf(&["libcrispasr.so.1"], None)).unwrap();

        let info = elf_dynamic(&elf).unwrap();
        assert_eq!(info.needed, vec!["libcrispasr.so.1"]);
        assert_eq!(info.runpath, None);
    }

    #[test]
    fn elf_dynamic_rejects_a_missing_dynamic_section() {
        let mut temp = TempDir::new().unwrap();
        let elf = temp.child("no-dynamic").unwrap().join("libtest.so");
        fs::write(&elf, synthetic_elf_with(&[], None, false)).unwrap();

        let error = elf_dynamic(&elf).unwrap_err();
        assert!(error.contains("no dynamic section"), "{}", error);
    }

    #[test]
    fn elf_dynamic_rejects_truncated_section_headers() {
        let mut temp = TempDir::new().unwrap();
        let elf = temp.child("truncated-header").unwrap().join("libtest.so");
        let mut bytes = synthetic_elf(&["libcrispasr.so.1"], Some("$ORIGIN"));
        bytes.truncate(64 + 64 + 10);
        fs::write(&elf, bytes).unwrap();

        let error = elf_dynamic(&elf).unwrap_err();
        assert!(error.contains("truncated ELF"), "{}", error);
    }

    #[test]
    fn elf_dynamic_rejects_a_truncated_string_table() {
        let mut temp = TempDir::new().unwrap();
        let elf = temp.child("truncated-string-table").unwrap().join("libtest.so");
        let mut bytes = synthetic_elf(&["libcrispasr.so.1"], Some("$ORIGIN"));
        let string_table_offset = 64 + 64 * 3 + (1 + 1 + 1 + 1) * 16;
        bytes.truncate(string_table_offset + 3);
        fs::write(&elf, bytes).unwrap();

        let error = elf_dynamic(&elf).unwrap_err();
        assert!(error.contains("dynamic string"), "{}", error);
    }

    #[test]
    fn verify_binary_checks_needed_library_and_origin_runpath() {
        let mut temp = TempDir::new().unwrap();
        let fixture = temp.child("binary").unwrap();
        let resource_dir = fixture.join("resources");
        fs::create_dir_all(&resource_dir).unwrap();
        let plugin = resource_dir.join("libgsttauriasset.so");
        fs::write(&plugin, b"plugin").unwrap();
        let binary = fixture.join("timbre-desktop");
        write_elf(
            &binary,
            &["libcrispasr.so.1"],
            Some("$ORIGIN/../lib/Timbre"),
        );

        verify_binary(&binary, &resource_dir, std::slice::from_ref(&plugin)).unwrap();
        verify_deb_runpath(&binary).unwrap();

        write_elf(&binary, &["libc.so.6"], Some("$ORIGIN"));
        let error = verify_binary(&binary, &resource_dir, std::slice::from_ref(&plugin))
            .unwrap_err();
        assert!(error.contains("does not link libcrispasr.so.1"), "{}", error);

        write_elf(&binary, &["libcrispasr.so.1"], Some("/absolute/path"));
        let error = verify_binary(&binary, &resource_dir, std::slice::from_ref(&plugin))
            .unwrap_err();
        assert!(error.contains("no $ORIGIN RUNPATH"), "{}", error);

        write_elf(&binary, &["libcrispasr.so.1"], Some("$ORIGIN"));
        let error = verify_deb_runpath(&binary).unwrap_err();
        assert!(error.contains("$ORIGIN/../lib/Timbre"), "{}", error);
    }

    #[test]
    fn verify_binary_rejects_a_missing_runpath() {
        let mut temp = TempDir::new().unwrap();
        let fixture = temp.child("binary-no-runpath").unwrap();
        let resource_dir = fixture.join("resources");
        fs::create_dir_all(&resource_dir).unwrap();
        let plugin = resource_dir.join("libgsttauriasset.so");
        fs::write(&plugin, b"plugin").unwrap();
        let binary = fixture.join("timbre-desktop");
        write_elf(&binary, &["libcrispasr.so.1"], None);

        let error =
            verify_binary(&binary, &resource_dir, std::slice::from_ref(&plugin)).unwrap_err();
        assert!(error.contains("no $ORIGIN RUNPATH"), "{}", error);
    }

    #[test]
    fn verify_runtime_libs_accepts_origin_runpaths_and_required_dependencies() {
        let mut temp = TempDir::new().unwrap();
        let lib_dir = temp.child("runtime-libs").unwrap();
        write_elf(
            &lib_dir.join("libcrispasr.so.1"),
            &["libggml.so.1", "libggml-base.so.1", "libggml-cpu.so.1"],
            Some("$ORIGIN"),
        );
        write_elf(&lib_dir.join("libggml.so.1"), &[], Some("$ORIGIN"));
        write_elf(&lib_dir.join("libggml-base.so.1"), &[], None);
        write_elf(&lib_dir.join("libggml-cpu.so.1"), &[], Some("$ORIGIN"));

        verify_runtime_libs(&lib_dir).unwrap();
    }

    #[test]
    fn verify_runtime_libs_rejects_missing_libraries_and_absolute_runpaths() {
        let mut temp = TempDir::new().unwrap();
        let missing_dir = temp.child("missing-runtime-libs").unwrap();
        write_elf(&missing_dir.join("libcrispasr.so.1"), &[], Some("$ORIGIN"));
        let error = verify_runtime_libs(&missing_dir).unwrap_err();
        assert!(error.contains("missing runtime library"), "{}", error);

        let bad_runpath_dir = temp.child("bad-runpath-libs").unwrap();
        write_elf(
            &bad_runpath_dir.join("libcrispasr.so.1"),
            &["libggml.so.1", "libggml-base.so.1", "libggml-cpu.so.1"],
            Some("$ORIGIN"),
        );
        write_elf(&bad_runpath_dir.join("libggml.so.1"), &[], Some("$ORIGIN"));
        write_elf(&bad_runpath_dir.join("libggml-base.so.1"), &[], None);
        write_elf(
            &bad_runpath_dir.join("libggml-cpu.so.1"),
            &[],
            Some("/absolute/lib"),
        );
        let error = verify_runtime_libs(&bad_runpath_dir).unwrap_err();
        assert!(error.contains("$ORIGIN RUNPATH"), "{}", error);
    }
}
