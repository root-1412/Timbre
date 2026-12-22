#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod media;
mod paths;
mod platform;
mod state;
#[cfg(test)]
mod test_support;

use std::sync::Arc;

use tauri::Manager;
use timbre_core::cache::{MAX_DECODED_AUDIO_FILES, prune_audio_cache};
use timbre_core::settings::TimbreSettings;

use crate::commands::{
    app_version, check_update, download_update, export_transcript, get_catalog, get_dashboard,
    get_settings, import_model, install_update, list_installed_models, open_download_page,
    open_path, pick_output_folder, preflight_separation, decode_to_cached_wav, probe_hardware,
    recommend_models, remove_model, render_editor, render_mix, restart_app, run_music_separation,
    run_separation, save_settings, transcribe_audio, verify_model,
};
use crate::paths::cache_audio_dir;
use crate::platform::setup_asset_media_plugin;
use crate::state::AppState;

fn main() {
    setup_asset_media_plugin();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(Arc::new(AppState::default()))
        .setup(|app| {
            if let Ok(settings) = TimbreSettings::load() {
                if let Some(output_dir) = settings.output_dir.as_deref() {
                    if let Ok(canonical) = std::fs::canonicalize(output_dir) {
                        if canonical.is_dir() {
                            app.state::<Arc<AppState>>().approve_output_dir(canonical);
                        }
                    }
                }
            }
            let _ = prune_audio_cache(&cache_audio_dir(), None, MAX_DECODED_AUDIO_FILES);
            let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/128x128.png"))?;
            if let Some(window) = app.get_webview_window("main") {
                window.set_icon(icon)?;
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_dashboard,
            probe_hardware,
            preflight_separation,
            get_catalog,
            recommend_models,
            list_installed_models,
            get_settings,
            app_version,
            save_settings,
            pick_output_folder,
            verify_model,
            import_model,
            remove_model,
            check_update,
            download_update,
            install_update,
            restart_app,
            open_download_page,
            run_separation,
            run_music_separation,
            decode_to_cached_wav,
            render_mix,
            render_editor,
            transcribe_audio,
            export_transcript,
            open_path,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Timbre");
}
