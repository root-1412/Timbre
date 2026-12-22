use std::path::{Path, PathBuf};

/// Make `asset://` audio work in an installed build.
///
/// Tauri's asset protocol is served by a GStreamer plugin. A `--no-bundle`
/// binary is not marked as packaged, so Tauri never adds the plugin directory
/// to `GST_PLUGIN_PATH`; WebKit then shows every stem as "Error". Bundled
/// deb builds ship the plugin in the Tauri resource directory
/// (`/usr/lib/Timbre/gstreamer-1.0`); AppImage builds with
/// `bundleMediaFramework` place it in `/usr/lib/gstreamer-1.0`.
fn plugin_candidates(
    home: Option<PathBuf>,
    appdir: Option<PathBuf>,
    exe_dir: Option<PathBuf>,
) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(home) = home {
        candidates.push(
            home.join(".local")
                .join("lib")
                .join("Timbre")
                .join("gstreamer-1.0"),
        );
    }
    if let Some(appdir) = appdir {
        candidates.push(
            appdir
                .join("usr")
                .join("lib")
                .join("Timbre")
                .join("gstreamer-1.0"),
        );
        candidates.push(appdir.join("usr").join("lib").join("gstreamer-1.0"));
    }
    if let Some(dir) = exe_dir {
        candidates.push(dir.join("gstreamer-1.0"));
        candidates.push(
            dir.join("..")
                .join("lib")
                .join("Timbre")
                .join("gstreamer-1.0"),
        );
        candidates.push(dir.join("..").join("lib").join("gstreamer-1.0"));
    }
    candidates.push(PathBuf::from("/usr/lib/Timbre").join("gstreamer-1.0"));
    candidates
}

pub(crate) fn setup_asset_media_plugin() {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let appdir = std::env::var_os("APPDIR").map(PathBuf::from);
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    let candidates = plugin_candidates(home, appdir, exe_dir);

    let Some(plugin_dir) = candidates.into_iter().find(|path| path.is_dir()) else {
        return;
    };

    let mut paths = vec![plugin_dir];
    if let Some(existing) = std::env::var_os("GST_PLUGIN_PATH") {
        paths.extend(std::env::split_paths(&existing));
    }
    if let Ok(joined) = std::env::join_paths(paths) {
        std::env::set_var("GST_PLUGIN_PATH", joined);
    }
    if std::env::var_os("WEBKIT_GST_ALLOWED_URI_PROTOCOLS").is_none() {
        std::env::set_var("WEBKIT_GST_ALLOWED_URI_PROTOCOLS", "asset");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_candidates_follow_home_appdir_exe_and_system_order() {
        let system = PathBuf::from("/usr/lib/Timbre").join("gstreamer-1.0");
        assert_eq!(plugin_candidates(None, None, None), vec![system.clone()]);
        let home = PathBuf::from("home");
        let appdir = PathBuf::from("app");
        let exe_dir = PathBuf::from("exe");
        let candidates = plugin_candidates(
            Some(home.clone()),
            Some(appdir.clone()),
            Some(exe_dir.clone()),
        );
        assert_eq!(
            candidates.first().unwrap(),
            &home
                .join(".local")
                .join("lib")
                .join("Timbre")
                .join("gstreamer-1.0")
        );
        assert!(candidates.contains(
            &appdir
                .join("usr")
                .join("lib")
                .join("Timbre")
                .join("gstreamer-1.0")
        ));
        assert!(candidates.contains(&exe_dir.join("gstreamer-1.0")));
        assert_eq!(candidates.last().unwrap(), &system);
    }
}
