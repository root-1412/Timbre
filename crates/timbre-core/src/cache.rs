use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Maximum number of decoded audio files kept in the cache.
pub const MAX_DECODED_AUDIO_FILES: usize = 64;

/// Directory holding decoded audio files under the app data root.
pub fn decoded_audio_dir(data_root: &Path) -> PathBuf {
    data_root.join("cache").join("audio")
}

/// Allocate a new `decoded-*.wav` path under the app data root.
pub fn new_decoded_audio_path(data_root: &Path) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    decoded_audio_dir(data_root).join(format!("decoded-{nanos}.wav"))
}

fn is_decoded_audio(name: &str) -> bool {
    name.starts_with("decoded-") && name.ends_with(".wav") && !name.ends_with(".tmp.wav")
}

/// Delete the oldest `decoded-*.wav` files until at most `max_files` remain.
///
/// Temporary decode files (`decoded-*.tmp.wav`) and unrelated files are
/// ignored. `keep` is never deleted, even when it pushes the cache above the
/// limit. A missing directory counts as an empty cache.
pub fn prune_audio_cache(
    directory: &Path,
    keep: Option<&Path>,
    max_files: usize,
) -> std::io::Result<usize> {
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(error),
    };

    let keep = keep.map(|path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()));
    let mut candidates: Vec<(SystemTime, PathBuf)> = Vec::new();
    for entry in entries {
        let entry = entry?;
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if !is_decoded_audio(&name) {
            continue;
        }
        let metadata = entry.metadata()?;
        if !metadata.is_file() {
            continue;
        }
        candidates.push((metadata.modified()?, entry.path()));
    }

    candidates.sort_by(|left, right| left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1)));

    let mut remaining = candidates.len();
    let mut deleted = 0;
    for (_, path) in candidates {
        if remaining <= max_files {
            break;
        }
        if let Some(keep) = &keep {
            let resolved = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            if path == *keep || resolved == *keep {
                continue;
            }
        }
        std::fs::remove_file(&path)?;
        remaining -= 1;
        deleted += 1;
    }
    Ok(deleted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::time::{Duration, SystemTime};

    fn write_at(directory: &Path, name: &str, time: SystemTime) -> PathBuf {
        let path = directory.join(name);
        let file = File::create(&path).expect("could not create cache file");
        file.set_modified(time)
            .expect("could not set modified time");
        path
    }

    fn epoch(seconds: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(seconds)
    }

    #[test]
    fn decoded_audio_paths_match_the_pruned_layout() {
        let root = Path::new("/tmp/timbre-test-root");
        let directory = decoded_audio_dir(root);
        assert_eq!(directory, root.join("cache").join("audio"));
        let path = new_decoded_audio_path(root);
        assert!(path.starts_with(&directory));
        let name = path.file_name().unwrap().to_str().unwrap();
        assert!(is_decoded_audio(name), "{name}");
    }

    #[test]
    fn prune_deletes_oldest_decoded_files_above_limit() {
        let dir = tempfile::tempdir().expect("tempdir");
        let oldest = write_at(dir.path(), "decoded-1.wav", epoch(1_000));
        let middle = write_at(dir.path(), "decoded-2.wav", epoch(2_000));
        let newest = write_at(dir.path(), "decoded-3.wav", epoch(3_000));

        let deleted = prune_audio_cache(dir.path(), None, 2).expect("prune");

        assert_eq!(deleted, 1);
        assert!(!oldest.exists());
        assert!(middle.exists());
        assert!(newest.exists());
    }

    #[test]
    fn prune_never_deletes_keep_path() {
        let dir = tempfile::tempdir().expect("tempdir");
        let oldest = write_at(dir.path(), "decoded-1.wav", epoch(1_000));
        let middle = write_at(dir.path(), "decoded-2.wav", epoch(2_000));
        let newest = write_at(dir.path(), "decoded-3.wav", epoch(3_000));

        let deleted = prune_audio_cache(dir.path(), Some(&oldest), 1).expect("prune");

        assert_eq!(deleted, 2);
        assert!(oldest.exists());
        assert!(!middle.exists());
        assert!(!newest.exists());
    }

    #[test]
    fn prune_ignores_non_decoded_files() {
        let dir = tempfile::tempdir().expect("tempdir");
        let old = write_at(dir.path(), "decoded-1.wav", epoch(1_000));
        let new = write_at(dir.path(), "decoded-2.wav", epoch(2_000));
        let unrelated = write_at(dir.path(), "other.wav", epoch(3_000));
        let partial = write_at(dir.path(), "decoded-1.tmp.wav", epoch(4_000));

        let deleted = prune_audio_cache(dir.path(), None, 1).expect("prune");

        assert_eq!(deleted, 1);
        assert!(!old.exists());
        assert!(new.exists());
        assert!(unrelated.exists());
        assert!(partial.exists());
    }

    #[test]
    fn prune_missing_directory_deletes_nothing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let missing = dir.path().join("missing");

        let deleted = prune_audio_cache(&missing, None, 1).expect("prune");

        assert_eq!(deleted, 0);
    }
}
