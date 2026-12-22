//! Atomic file replacement helpers shared across persistence call sites.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Build a sibling temporary path for `destination` with `suffix` appended.
pub(crate) fn temp_sibling(destination: &Path, suffix: &str) -> PathBuf {
    destination.with_file_name(format!(
        "{}.{suffix}",
        destination
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("file")
    ))
}

/// Replace `destination` with `temporary`.
///
/// Tries a direct rename first. When an atomic rename over an existing file is
/// not supported (for example on Windows), the fallback removes `destination`
/// before retrying the rename; that fallback is not all-or-nothing if the
/// second rename also fails.
pub(crate) fn replace_file(temporary: &Path, destination: &Path) -> io::Result<()> {
    if fs::rename(temporary, destination).is_err() {
        let _ = fs::remove_file(destination);
        fs::rename(temporary, destination)?;
    }
    Ok(())
}

/// Write `contents` to `destination` via a sibling temporary file and rename.
pub(crate) fn write_file_atomic(destination: &Path, contents: impl AsRef<[u8]>) -> io::Result<()> {
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)?;
    }
    let temporary = temp_sibling(destination, "tmp");
    fs::write(&temporary, contents.as_ref())?;
    replace_file(&temporary, destination)
}
