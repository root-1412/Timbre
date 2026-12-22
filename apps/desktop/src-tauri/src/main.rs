#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod media;
mod paths;
mod platform;
mod state;
#[cfg(test)]
mod test_support;

use std::collections::HashSet;
use std::sync::Arc;

use tauri::Manager;
use timbre_core::media::cache::{prune_audio_cache, MAX_DECODED_AUDIO_FILES};
use timbre_core::store::settings::TimbreSettings;

use crate::commands::app::{
    app_version, get_catalog, get_dashboard, get_settings, pick_output_folder, probe_hardware,
    recommend_models, restart_app, save_settings,
};
use crate::commands::audio::{
    decode_to_cached_wav, preflight_separation, render_edit, render_mix, run_music_separation,
    run_separation,
};
use crate::commands::files::{export_transcript, open_download_page, open_path, pick_output_file};
use crate::commands::models::{import_model, list_installed_models, remove_model, verify_model};
use crate::commands::transcription::transcribe_audio;
use crate::commands::update::{check_update, download_update, install_update};
use crate::paths::{cache_audio_dir, validate_output_root};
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
                    let unapproved = HashSet::new();
                    if let Ok(canonical) = validate_output_root(output_dir, &unapproved) {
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
            pick_output_file,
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
            render_edit,
            transcribe_audio,
            export_transcript,
            open_path,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Timbre");
}
