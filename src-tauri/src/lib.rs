mod media;

#[cfg(target_os = "linux")]
use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_store::Builder::new().build())
        .plugin(tauri_plugin_opener::init())
        .manage(media::MediaState::default())
        .setup(|app| {
            #[cfg(target_os = "linux")]
            if let Err(error) = app.state::<media::MediaState>().initialize(app.handle()) {
                eprintln!("MPRIS is unavailable: {error}");
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            media::update_media_metadata,
            media::update_media_playback,
            media::update_media_volume,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
