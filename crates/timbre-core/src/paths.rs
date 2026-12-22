//! On-disk locations owned by Timbre.

use std::path::PathBuf;

/// Directory name used under the platform data and temp roots.
pub const APP_DIR_NAME: &str = "Timbre";

/// The per-user Timbre data root, if the platform exposes a data directory.
pub fn app_data_root() -> Option<PathBuf> {
    dirs::data_dir().map(|base| base.join(APP_DIR_NAME))
}

/// The per-user Timbre data root, falling back to the temp directory.
pub fn app_data_root_or_temp() -> PathBuf {
    app_data_root().unwrap_or_else(|| std::env::temp_dir().join(APP_DIR_NAME))
}

/// Timbre's scratch root under the system temp directory.
pub fn app_temp_root() -> PathBuf {
    std::env::temp_dir().join(APP_DIR_NAME)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roots_end_with_the_app_directory_name() {
        assert!(app_data_root_or_temp().ends_with(APP_DIR_NAME));
        assert!(app_temp_root().ends_with(APP_DIR_NAME));
    }
}
