//! Shared Linux runtime staging helpers for the desktop build and bundle scripts.
//!
//! Included by `src-tauri/build.rs` and the standalone scripts under
//! `apps/desktop/scripts` so they all agree on the CrispASR library set and ELF
//! runpath handling.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

pub const RUNTIME_LIBRARIES: &[(&str, &str)] = &[
    ("src/libcrispasr.so.1", "libcrispasr.so.1"),
    ("ggml/src/libggml.so.1", "libggml.so.1"),
    ("ggml/src/libggml-base.so.1", "libggml-base.so.1"),
    ("ggml/src/libggml-cpu.so.1", "libggml-cpu.so.1"),
];

/// Pick the most recently built CrispASR tree, not an arbitrary stale one.
pub fn newest_runtime_dir(build_root: &Path) -> Option<PathBuf> {
    let packages = fs::read_dir(build_root).ok()?;
    let mut newest: Option<(std::time::SystemTime, PathBuf)> = None;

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
                .unwrap_or(UNIX_EPOCH);
            if newest
                .as_ref()
                .map(|(current, _)| modified > *current)
                .unwrap_or(true)
            {
                newest = Some((modified, candidate));
            }
        }
    }

    newest.map(|(_, path)| path)
}

/// Replace the ELF `DT_RUNPATH`/`DT_RPATH` string in place.
///
/// CrispASR's shared libraries carry a RUNPATH pointing into the build tree,
/// which would win over the packaged libraries on another machine. Writing a
/// shorter `$ORIGIN` path into the existing string table keeps the ELF layout
/// untouched and makes the sibling libraries resolve in dev and release.
pub fn patch_elf_runpath(path: &Path, replacement: &str) -> Result<(), String> {
    let mut bytes = fs::read(path).map_err(|error| error.to_string())?;
    const ELFCLASS64: u8 = 2;
    const ELFDATA2LSB: u8 = 1;
    if bytes.len() < 64 || &bytes[0..4] != b"\x7fELF" {
        return Ok(());
    }
    if bytes[4] != ELFCLASS64 || bytes[5] != ELFDATA2LSB {
        return Ok(());
    }

    let read_u16 = |offset: usize| u16::from_le_bytes([bytes[offset], bytes[offset + 1]]);
    let read_u32 = |offset: usize| {
        u32::from_le_bytes([
            bytes[offset],
            bytes[offset + 1],
            bytes[offset + 2],
            bytes[offset + 3],
        ])
    };
    let read_u64 = |offset: usize| {
        let mut raw = [0u8; 8];
        raw.copy_from_slice(&bytes[offset..offset + 8]);
        u64::from_le_bytes(raw)
    };

    let section_offset = read_u64(0x28) as usize;
    let section_size = read_u16(0x3A) as usize;
    let section_count = read_u16(0x3C) as usize;
    if section_size < 64 || section_offset == 0 {
        return Ok(());
    }

    let mut dynamic = None;
    for index in 0..section_count {
        let base = section_offset + index * section_size;
        if base + 64 > bytes.len() {
            break;
        }
        if read_u32(base + 4) == 6 {
            dynamic = Some((read_u64(base + 24) as usize, read_u64(base + 32) as usize));
            break;
        }
    }
    let Some((dynamic_offset, dynamic_size)) = dynamic else {
        return Ok(());
    };

    let mut string_table_addr = None;
    let mut runpath_offsets = Vec::new();
    let mut position = dynamic_offset;
    while position + 16 <= dynamic_offset + dynamic_size && position + 16 <= bytes.len() {
        let tag = read_u64(position);
        let value = read_u64(position + 8);
        match tag {
            0 => break,
            5 => string_table_addr = Some(value),
            15 | 29 => runpath_offsets.push(value as usize),
            _ => {}
        }
        position += 16;
    }

    let Some(string_table_addr) = string_table_addr else {
        return Ok(());
    };

    let mut string_table_offset = None;
    for index in 0..section_count {
        let base = section_offset + index * section_size;
        if base + 64 > bytes.len() {
            break;
        }
        let address = read_u64(base + 16);
        let offset = read_u64(base + 24);
        let size = read_u64(base + 32);
        if address <= string_table_addr && string_table_addr < address.saturating_add(size) {
            string_table_offset = Some(offset as usize + (string_table_addr - address) as usize);
            break;
        }
    }
    let Some(string_table_offset) = string_table_offset else {
        return Ok(());
    };

    for runpath_offset in runpath_offsets {
        let Some(start) = string_table_offset.checked_add(runpath_offset) else {
            continue;
        };
        if start >= bytes.len() {
            continue;
        }
        let Some(end) = bytes[start..]
            .iter()
            .position(|byte| *byte == 0)
            .map(|i| start + i)
        else {
            continue;
        };
        let available = end - start;
        if replacement.len() > available {
            return Err(format!(
                "existing runpath at {start} is only {available} bytes, need {}",
                replacement.len()
            ));
        }
        bytes[start..start + replacement.len()].copy_from_slice(replacement.as_bytes());
        for byte in &mut bytes[start + replacement.len()..end] {
            *byte = 0;
        }
    }

    fs::write(path, bytes).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    fn scratch(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "timbre-runtime-stage-{name}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn synthetic_elf(runpath: &str, replacement: &str) -> Vec<u8> {
        let string_table = format!("\0{runpath}\0");
        let file_len = 320 + string_table.len();
        let mut bytes = vec![0u8; file_len];
        bytes[0..4].copy_from_slice(b"\x7fELF");
        bytes[4] = 2;
        bytes[5] = 1;
        bytes[0x28..0x30].copy_from_slice(&128u64.to_le_bytes());
        bytes[0x3A..0x3C].copy_from_slice(&64u16.to_le_bytes());
        bytes[0x3C..0x3E].copy_from_slice(&3u16.to_le_bytes());

        let put_u32 = |bytes: &mut [u8], offset: usize, value: u32| {
            bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        };
        let put_u64 = |bytes: &mut [u8], offset: usize, value: u64| {
            bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
        };

        // PT_DYNAMIC section header at 192: offset 64, size 48.
        put_u32(&mut bytes, 192 + 4, 6);
        put_u64(&mut bytes, 192 + 24, 64);
        put_u64(&mut bytes, 192 + 32, 48);
        // DT_STRTAB section header at 256: address 0x1000, offset 320.
        put_u32(&mut bytes, 256 + 4, 3);
        put_u64(&mut bytes, 256 + 16, 0x1000);
        put_u64(&mut bytes, 256 + 24, 320);
        put_u64(&mut bytes, 256 + 32, string_table.len() as u64);

        // Dynamic entries: DT_STRTAB, DT_RUNPATH, DT_NULL.
        put_u64(&mut bytes, 64, 5);
        put_u64(&mut bytes, 72, 0x1000);
        put_u64(&mut bytes, 80, 15);
        put_u64(&mut bytes, 88, 1);
        put_u64(&mut bytes, 96, 0);
        put_u64(&mut bytes, 104, 0);

        bytes[320..320 + string_table.len()].copy_from_slice(string_table.as_bytes());
        let _ = replacement;
        bytes
    }

    #[test]
    fn newest_runtime_dir_picks_most_recent_build_tree() {
        let root = scratch("newest");
        let old = root
            .join("package-a/hash-1/out/crispasr-build");
        let new = root
            .join("package-b/hash-2/out/crispasr-build");
        fs::create_dir_all(&old).unwrap();
        fs::create_dir_all(&new).unwrap();
        let old_time = SystemTime::now() - Duration::from_secs(30);
        fs::File::open(&old)
            .unwrap()
            .set_modified(old_time)
            .unwrap();

        assert_eq!(newest_runtime_dir(&root), Some(new.clone()));
        assert_eq!(newest_runtime_dir(&root.join("missing")), None);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn patch_elf_runpath_rewrites_and_zeroes_the_existing_path() {
        let root = scratch("elf");
        let elf = root.join("libtest.so");
        let original = "/a/very/long/build/tree/path/lib";
        let bytes = synthetic_elf(original, "$ORIGIN");
        fs::write(&elf, bytes).unwrap();

        patch_elf_runpath(&elf, "$ORIGIN").unwrap();

        let patched = fs::read(&elf).unwrap();
        assert_eq!(&patched[321..328], b"$ORIGIN");
        assert_eq!(patched[328], 0);
        assert!(!patched.windows(original.len()).any(|window| window == original.as_bytes()));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn patch_elf_runpath_rejects_replacement_longer_than_existing_path() {
        let root = scratch("elf-long");
        let elf = root.join("libtest.so");
        fs::write(&elf, synthetic_elf("/short", "$ORIGIN/../lib")).unwrap();

        let error = patch_elf_runpath(&elf, "$ORIGIN/../lib").unwrap_err();
        assert!(error.contains("only"), "{}", error);
        let _ = fs::remove_dir_all(&root);
    }
}
