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

const RUNTIME_LIBS: &[&str] = &[
    "libcrispasr.so.1",
    "libggml.so.1",
    "libggml-base.so.1",
    "libggml-cpu.so.1",
];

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

    let binary = root.join("usr/bin/tafseel-desktop");
    let resource_dir = root.join("usr/lib/Tafseel");
    verify_binary(
        &binary,
        &resource_dir,
        &[resource_dir.join("gstreamer-1.0/libgsttauriasset.so")],
    )?;
    verify_runtime_libs(&resource_dir, &resource_dir)?;
    verify_deb_runpath(&binary)?;
    Ok(())
}

fn verify_deb_runpath(binary: &Path) -> Result<(), String> {
    let info = elf_dynamic(binary)?;
    let runpath = info.runpath.unwrap_or_default();
    if !runpath.split(':').any(|entry| entry == "$ORIGIN/../lib/Tafseel") {
        return Err(format!(
            "{} is missing the packaged resource RUNPATH ($ORIGIN/../lib/Tafseel), found {:?}",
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
    let binary = root.join("usr/bin/tafseel-desktop");
    let resource_dir = root.join("usr/lib/Tafseel");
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
    verify_runtime_libs(&resource_dir, &resource_dir)?;
    verify_runtime_libs(&system_lib_dir, &system_lib_dir)?;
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

fn verify_runtime_libs(lib_dir: &Path, expected_dir: &Path) -> Result<(), String> {
    for name in RUNTIME_LIBS {
        let path = lib_dir.join(name);
        if !path.is_file() {
            return Err(format!(
                "missing runtime library {} (expected in {})",
                path.display(),
                expected_dir.display()
            ));
        }
        let info = elf_dynamic(&path)?;
        let runpath = info.runpath.unwrap_or_default();
        // libggml-base has no bundled dependencies and therefore no RUNPATH.
        let needs_origin = *name != "libggml-base.so.1";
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

struct ElfDynamic {
    needed: Vec<String>,
    runpath: Option<String>,
}

fn elf_dynamic(path: &Path) -> Result<ElfDynamic, String> {
    let bytes = fs::read(path).map_err(|error| format!("could not read {}: {error}", path.display()))?;
    if bytes.len() < 64 || &bytes[0..4] != b"\x7fELF" {
        return Err(format!("{} is not an ELF file", path.display()));
    }
    if bytes[4] != 2 || bytes[5] != 1 {
        return Err(format!(
            "{} is not a little-endian ELF64 file",
            path.display()
        ));
    }

    let u16_at = |offset: usize| -> Result<u16, String> {
        let raw = bytes
            .get(offset..offset + 2)
            .ok_or_else(|| format!("truncated ELF header in {}", path.display()))?;
        Ok(u16::from_le_bytes([raw[0], raw[1]]))
    };
    let u32_at = |offset: usize| -> Result<u32, String> {
        let raw = bytes
            .get(offset..offset + 4)
            .ok_or_else(|| format!("truncated ELF data in {}", path.display()))?;
        Ok(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]))
    };
    let u64_at = |offset: usize| -> Result<u64, String> {
        let raw = bytes
            .get(offset..offset + 8)
            .ok_or_else(|| format!("truncated ELF data in {}", path.display()))?;
        Ok(u64::from_le_bytes([
            raw[0], raw[1], raw[2], raw[3], raw[4], raw[5], raw[6], raw[7],
        ]))
    };

    let section_offset = u64_at(0x28)? as usize;
    let section_size = u16_at(0x3A)? as usize;
    let section_count = u16_at(0x3C)? as usize;
    if section_size < 64 {
        return Err(format!("invalid ELF section header in {}", path.display()));
    }

    let mut dynamic = None;
    let mut sections = Vec::new();
    for index in 0..section_count {
        let base = section_offset + index * section_size;
        if base + 64 > bytes.len() {
            break;
        }
        let section = Section {
            kind: u32_at(base + 4)?,
            address: u64_at(base + 16)?,
            offset: u64_at(base + 24)? as usize,
            size: u64_at(base + 32)? as usize,
        };
        if section.kind == 6 {
            dynamic = Some((section.offset, section.size));
        }
        sections.push(section);
    }
    let (dynamic_offset, dynamic_size) =
        dynamic.ok_or_else(|| format!("{} has no dynamic section", path.display()))?;

    let mut string_table_addr = None;
    let mut needed_offsets = Vec::new();
    let mut runpath_offset = None;
    let end = (dynamic_offset + dynamic_size).min(bytes.len());
    let mut position = dynamic_offset;
    while position + 16 <= end {
        let tag = u64_at(position)?;
        let value = u64_at(position + 8)?;
        match tag {
            0 => break,
            1 => needed_offsets.push(value as usize),
            5 => string_table_addr = Some(value),
            15 | 29 => runpath_offset = Some(value as usize),
            _ => {}
        }
        position += 16;
    }

    let string_table_addr =
        string_table_addr.ok_or_else(|| format!("{} has no dynamic string table", path.display()))?;
    let string_table = sections
        .iter()
        .find(|section| {
            section.address <= string_table_addr
                && string_table_addr < section.address.saturating_add(section.size as u64)
        })
        .map(|section| section.offset + (string_table_addr - section.address) as usize)
        .ok_or_else(|| format!("could not locate dynamic string table in {}", path.display()))?;

    let read_string = |offset: usize| -> Result<String, String> {
        let start = string_table
            .checked_add(offset)
            .ok_or_else(|| format!("invalid dynamic string offset in {}", path.display()))?;
        let tail = bytes
            .get(start..)
            .ok_or_else(|| format!("dynamic string offset out of range in {}", path.display()))?;
        let end = tail
            .iter()
            .position(|byte| *byte == 0)
            .ok_or_else(|| format!("unterminated dynamic string in {}", path.display()))?;
        Ok(String::from_utf8_lossy(&tail[..end]).into_owned())
    };

    let mut needed = Vec::new();
    for offset in needed_offsets {
        needed.push(read_string(offset)?);
    }
    let runpath = match runpath_offset {
        Some(offset) => Some(read_string(offset)?),
        None => None,
    };
    Ok(ElfDynamic { needed, runpath })
}

struct Section {
    kind: u32,
    address: u64,
    offset: usize,
    size: usize,
}

struct TempDir {
    path: PathBuf,
    counter: usize,
}

impl TempDir {
    fn new() -> Result<Self, String> {
        let path = std::env::temp_dir().join(format!(
            "tafseel-verify-linux-bundle-{}",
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
