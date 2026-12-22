use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

/// A unique scratch directory under the system temp folder.
pub(crate) fn scratch_dir(name: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "timbre-{name}-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("could not create the scratch directory");
    dir
}
