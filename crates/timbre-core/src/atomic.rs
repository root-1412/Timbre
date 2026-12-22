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

/// Replace `destination` with `temporary`, falling back to removing the
/// destination first when an atomic rename is not supported (for example on
/// Windows).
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
