//! Shared runtime staging helpers for the desktop build and bundle scripts.
//!
//! Included by the standalone scripts under `apps/desktop/scripts` so they all
//! agree on the CrispASR library set, build-tree discovery, and ELF metadata
//! handling.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const RUNTIME_LIBRARIES: &[(&str, &str)] = &[
    ("src/libcrispasr.so.1", "libcrispasr.so.1"),
    ("ggml/src/libggml.so.1", "libggml.so.1"),
    ("ggml/src/libggml-base.so.1", "libggml-base.so.1"),
    ("ggml/src/libggml-cpu.so.1", "libggml-cpu.so.1"),
];

/// Pick the most recently built CrispASR tree, not an arbitrary stale one.
pub fn newest_runtime_dir(build_root: &Path) -> Option<PathBuf> {
    newest_runtime_dir_with(build_root, |candidate| {
        fs::metadata(candidate)
            .and_then(|metadata| metadata.modified())
            .unwrap_or(UNIX_EPOCH)
    })
}

/// Pick the CrispASR tree with the newest timestamp from an injectable lookup.
pub fn newest_runtime_dir_with<F>(build_root: &Path, modified: F) -> Option<PathBuf>
where
    F: Fn(&Path) -> SystemTime,
{
    let packages = fs::read_dir(build_root).ok()?;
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
            let modified_time = modified(&candidate);
            if newest
                .as_ref()
                .map(|(current, _)| modified_time > *current)
                .unwrap_or(true)
            {
                newest = Some((modified_time, candidate));
            }
        }
    }

    newest.map(|(_, path)| path)
}

fn to_usize(value: u64) -> Option<usize> {
    if value <= usize::MAX as u64 {
        Some(value as usize)
    } else {
        None
    }
}

fn read_u16(bytes: &[u8], offset: usize) -> Result<u16, String> {
    let end = offset
        .checked_add(2)
        .ok_or_else(|| "truncated ELF header".to_string())?;
    let raw = bytes
        .get(offset..end)
        .ok_or_else(|| "truncated ELF header".to_string())?;
    Ok(u16::from_le_bytes([raw[0], raw[1]]))
}

fn read_u32(bytes: &[u8], offset: usize) -> Result<u32, String> {
    let end = offset
        .checked_add(4)
        .ok_or_else(|| "truncated ELF data".to_string())?;
    let raw = bytes
        .get(offset..end)
        .ok_or_else(|| "truncated ELF data".to_string())?;
    Ok(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]))
}

fn read_u64(bytes: &[u8], offset: usize) -> Result<u64, String> {
    let end = offset
        .checked_add(8)
        .ok_or_else(|| "truncated ELF data".to_string())?;
    let raw = bytes
        .get(offset..end)
        .ok_or_else(|| "truncated ELF data".to_string())?;
    Ok(u64::from_le_bytes([
        raw[0], raw[1], raw[2], raw[3], raw[4], raw[5], raw[6], raw[7],
    ]))
}

struct ElfSection {
    kind: u32,
    address: u64,
    offset: usize,
    size: usize,
}

fn parse_sections(bytes: &[u8]) -> Result<Vec<ElfSection>, String> {
    const ELFCLASS64: u8 = 2;
    const ELFDATA2LSB: u8 = 1;
    if bytes.len() < 64 || &bytes[0..4] != b"\x7fELF" {
        return Err("not an ELF file".to_string());
    }
    if bytes[4] != ELFCLASS64 || bytes[5] != ELFDATA2LSB {
        return Err("not a little-endian ELF64 file".to_string());
    }

    let section_offset =
        to_usize(read_u64(bytes, 0x28)?).ok_or_else(|| "invalid ELF section header".to_string())?;
    let section_size = read_u16(bytes, 0x3A)? as usize;
    let section_count = read_u16(bytes, 0x3C)? as usize;
    if section_size < 64 || section_offset == 0 {
        return Err("invalid ELF section header".to_string());
    }

    let mut sections = Vec::new();
    for index in 0..section_count {
        let base = index
            .checked_mul(section_size)
            .and_then(|delta| section_offset.checked_add(delta))
            .ok_or_else(|| "invalid ELF section header".to_string())?;
        let end = base
            .checked_add(64)
            .ok_or_else(|| "invalid ELF section header".to_string())?;
        if end > bytes.len() {
            return Err("truncated ELF section header".to_string());
        }
        sections.push(ElfSection {
            kind: read_u32(bytes, base + 4)?,
            address: read_u64(bytes, base + 16)?,
            offset: to_usize(read_u64(bytes, base + 24)?)
                .ok_or_else(|| "invalid ELF section header".to_string())?,
            size: to_usize(read_u64(bytes, base + 32)?)
                .ok_or_else(|| "invalid ELF section header".to_string())?,
        });
    }
    Ok(sections)
}

/// Raw dynamic-section metadata shared by the RUNPATH patcher and verifier.
pub struct ElfDynamicLayout {
    pub string_table_offset: usize,
    pub needed_offsets: Vec<usize>,
    pub runpath_offsets: Vec<usize>,
}

/// Parse the ELF section table, dynamic entries, and string-table location.
pub fn parse_elf_dynamic_layout(bytes: &[u8]) -> Result<ElfDynamicLayout, String> {
    let sections = parse_sections(bytes)?;
    let dynamic = sections
        .iter()
        .find(|section| section.kind == 6)
        .ok_or_else(|| "no dynamic section".to_string())?;
    let dynamic_end = dynamic
        .offset
        .checked_add(dynamic.size)
        .ok_or_else(|| "truncated ELF dynamic section".to_string())?;
    if dynamic.offset > bytes.len() || dynamic_end > bytes.len() {
        return Err("truncated ELF dynamic section".to_string());
    }

    let mut string_table_addr = None;
    let mut needed_offsets = Vec::new();
    let mut runpath_offsets = Vec::new();
    let mut position = dynamic.offset;
    while position + 16 <= dynamic_end {
        let tag = read_u64(bytes, position)?;
        let value = read_u64(bytes, position + 8)?;
        match tag {
            0 => break,
            1 => needed_offsets
                .push(to_usize(value).ok_or_else(|| "invalid dynamic string offset".to_string())?),
            5 => string_table_addr = Some(value),
            15 | 29 => runpath_offsets
                .push(to_usize(value).ok_or_else(|| "invalid dynamic string offset".to_string())?),
            _ => {}
        }
        position += 16;
    }

    let string_table_addr =
        string_table_addr.ok_or_else(|| "no dynamic string table".to_string())?;
    let string_table_offset = sections
        .iter()
        .find_map(|section| {
            let end = section.address.saturating_add(section.size as u64);
            if section.address <= string_table_addr && string_table_addr < end {
                let delta = to_usize(string_table_addr - section.address)?;
                section.offset.checked_add(delta)
            } else {
                None
            }
        })
        .ok_or_else(|| "could not locate dynamic string table".to_string())?;

    Ok(ElfDynamicLayout {
        string_table_offset,
        needed_offsets,
        runpath_offsets,
    })
}

fn read_elf_string(
    bytes: &[u8],
    string_table_offset: usize,
    offset: usize,
) -> Result<String, String> {
    let start = string_table_offset
        .checked_add(offset)
        .ok_or_else(|| "invalid dynamic string offset".to_string())?;
    let tail = bytes
        .get(start..)
        .ok_or_else(|| "dynamic string offset out of range".to_string())?;
    let end = tail
        .iter()
        .position(|byte| *byte == 0)
        .ok_or_else(|| "unterminated dynamic string".to_string())?;
    Ok(String::from_utf8_lossy(&tail[..end]).into_owned())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElfDynamic {
    pub needed: Vec<String>,
    pub runpath: Option<String>,
}

/// Read `DT_NEEDED` names and the effective `DT_RUNPATH`/`DT_RPATH` string.
pub fn read_elf_dynamic(bytes: &[u8]) -> Result<ElfDynamic, String> {
    let layout = parse_elf_dynamic_layout(bytes)?;
    let mut needed = Vec::with_capacity(layout.needed_offsets.len());
    for &offset in &layout.needed_offsets {
        needed.push(read_elf_string(bytes, layout.string_table_offset, offset)?);
    }
    let runpath = match layout.runpath_offsets.last() {
        Some(&offset) => Some(read_elf_string(bytes, layout.string_table_offset, offset)?),
        None => None,
    };
    Ok(ElfDynamic { needed, runpath })
}

/// Replace the ELF `DT_RUNPATH`/`DT_RPATH` string in place.
///
/// CrispASR's shared libraries carry a RUNPATH pointing into the build tree,
/// which would win over the packaged libraries on another machine. Writing a
/// shorter `$ORIGIN` path into the existing string table keeps the ELF layout
/// untouched and makes the sibling libraries resolve in dev and release.
pub fn patch_elf_runpath(path: &Path, replacement: &str) -> Result<(), String> {
    let mut bytes = fs::read(path).map_err(|error| error.to_string())?;
    let layout = match parse_elf_dynamic_layout(&bytes) {
        Ok(layout) => layout,
        Err(_) => return Ok(()),
    };

    for runpath_offset in layout.runpath_offsets {
        let Some(start) = layout.string_table_offset.checked_add(runpath_offset) else {
            continue;
        };
        if start >= bytes.len() {
            continue;
        }
        let Some(end) = bytes[start..]
            .iter()
            .position(|byte| *byte == 0)
            .map(|index| start + index)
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
    use std::time::Duration;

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
        let old = root.join("package-a/hash-1/out/crispasr-build");
        let new = root.join("package-b/hash-2/out/crispasr-build");
        fs::create_dir_all(&old).unwrap();
        fs::create_dir_all(&new).unwrap();
        let modified = |path: &Path| {
            if path == old {
                UNIX_EPOCH + Duration::from_secs(10)
            } else {
                UNIX_EPOCH + Duration::from_secs(20)
            }
        };

        assert_eq!(newest_runtime_dir_with(&root, modified), Some(new.clone()));
        assert_eq!(
            newest_runtime_dir_with(&root.join("missing"), modified),
            None
        );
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
        assert!(!patched
            .windows(original.len())
            .any(|window| window == original.as_bytes()));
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
