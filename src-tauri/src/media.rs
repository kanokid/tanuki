use serde::Deserialize;
use tauri::State;

#[cfg(target_os = "linux")]
use serde::Serialize;
#[cfg(target_os = "linux")]
use std::sync::Mutex;
#[cfg(target_os = "linux")]
use tauri::{AppHandle, Emitter, Manager};

#[derive(Default)]
pub struct MediaState {
    #[cfg(target_os = "linux")]
    sender: Mutex<Option<tokio::sync::mpsc::UnboundedSender<MediaCommand>>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaMetadataInput {
    title: String,
    artist: String,
}

#[derive(Deserialize)]
pub struct MediaPlaybackInput {
    playing: bool,
}

#[derive(Deserialize)]
pub struct MediaVolumeInput {
    volume: f64,
}

#[cfg(target_os = "linux")]
enum MediaCommand {
    Metadata(MediaMetadataInput),
    Playback { playing: bool },
    Volume(f64),
}

#[cfg(target_os = "linux")]
#[derive(Clone, Serialize)]
#[serde(tag = "command", rename_all = "camelCase")]
enum FrontendMediaEvent {
    Play,
    Pause,
    Toggle,
    Stop,
    Next,
    Previous,
    Volume { volume: f64 },
}

impl MediaState {
    #[cfg(target_os = "linux")]
    pub fn initialize(&self, app: &AppHandle) -> Result<(), String> {
        let cache_dir = app
            .path()
            .app_cache_dir()
            .map_err(|error| format!("Could not locate the app cache directory: {error}"))?;
        std::fs::create_dir_all(&cache_dir)
            .map_err(|error| format!("Could not create the app cache directory: {error}"))?;

        let icon_path = cache_dir.join("mpris-cover.png");
        std::fs::write(&icon_path, include_bytes!("../icons/icon.png"))
            .map_err(|error| format!("Could not export the MPRIS cover art: {error}"))?;
        let cover_url = url::Url::from_file_path(&icon_path)
            .map_err(|_| "Could not create a URL for the MPRIS cover art".to_string())?
            .to_string();

        let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
        let app_handle = app.clone();
        std::thread::Builder::new()
            .name("tanuki-mpris".to_string())
            .spawn(move || run_player(receiver, app_handle, cover_url))
            .map_err(|error| format!("Could not start MPRIS: {error}"))?;

        *self
            .sender
            .lock()
            .map_err(|_| "MPRIS state lock is poisoned".to_string())? = Some(sender);
        Ok(())
    }

    #[cfg(target_os = "linux")]
    fn send(&self, command: MediaCommand) -> Result<(), String> {
        let sender = self
            .sender
            .lock()
            .map_err(|_| "MPRIS state lock is poisoned".to_string())?
            .clone();
        if let Some(sender) = sender {
            sender
                .send(command)
                .map_err(|_| "MPRIS is no longer running".to_string())?;
        }
        Ok(())
    }

    fn update_metadata(&self, metadata: MediaMetadataInput) -> Result<(), String> {
        #[cfg(target_os = "linux")]
        return self.send(MediaCommand::Metadata(metadata));

        #[cfg(not(target_os = "linux"))]
        {
            let _ = metadata;
            Ok(())
        }
    }

    fn update_playback(&self, playback: MediaPlaybackInput) -> Result<(), String> {
        #[cfg(target_os = "linux")]
        return self.send(MediaCommand::Playback {
            playing: playback.playing,
        });

        #[cfg(not(target_os = "linux"))]
        {
            let _ = playback;
            Ok(())
        }
    }

    fn update_volume(&self, input: MediaVolumeInput) -> Result<(), String> {
        #[cfg(target_os = "linux")]
        {
            let volume = if input.volume.is_finite() {
                input.volume.clamp(0.0, 1.0)
            } else {
                1.0
            };
            self.send(MediaCommand::Volume(volume))
        }

        #[cfg(not(target_os = "linux"))]
        {
            let _ = input;
            Ok(())
        }
    }
}

#[cfg(target_os = "linux")]
fn run_player(
    mut receiver: tokio::sync::mpsc::UnboundedReceiver<MediaCommand>,
    app: AppHandle,
    cover_url: String,
) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("Could not start the MPRIS runtime: {error}");
            return;
        }
    };

    runtime.block_on(async {
        let local = tokio::task::LocalSet::new();
        local
            .run_until(async move {
                if let Err(error) = run_player_async(&mut receiver, app, cover_url).await {
                    eprintln!("MPRIS is unavailable: {error}");
                }
            })
            .await;
    });
}

#[cfg(target_os = "linux")]
async fn run_player_async(
    receiver: &mut tokio::sync::mpsc::UnboundedReceiver<MediaCommand>,
    app: AppHandle,
    cover_url: String,
) -> Result<(), String> {
    use mpris_server::{Metadata, PlaybackStatus, Player, TrackId};

    let player = Player::builder("tanuki")
        .identity("tanuki")
        .desktop_entry("tanuki")
        .can_raise(true)
        .can_quit(true)
        .can_play(true)
        .can_pause(true)
        .can_go_next(true)
        .can_go_previous(true)
        .can_seek(false)
        .build()
        .await
        .map_err(|error| error.to_string())?;

    connect_player_events(&player, &app);
    tokio::task::spawn_local(player.run());

    let mut track_number = 0_u64;
    while let Some(command) = receiver.recv().await {
        match command {
            MediaCommand::Metadata(input) => {
                track_number += 1;
                let track_id = TrackId::try_from(format!("/xyz/hex4/tanuki/track/{track_number}"))
                    .map_err(|error| error.to_string())?;
                // No mpris:length: shells should not show a seek bar for these streams.
                let metadata = Metadata::builder()
                    .trackid(track_id)
                    .title(input.title)
                    .artist([input.artist])
                    .art_url(cover_url.clone())
                    .build();
                player
                    .set_metadata(metadata)
                    .await
                    .map_err(|error| error.to_string())?;
            }
            MediaCommand::Playback { playing } => {
                let status = if playing {
                    PlaybackStatus::Playing
                } else {
                    PlaybackStatus::Paused
                };
                player
                    .set_playback_status(status)
                    .await
                    .map_err(|error| error.to_string())?;
            }
            MediaCommand::Volume(volume) => {
                player
                    .set_volume(volume)
                    .await
                    .map_err(|error| error.to_string())?;
            }
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn connect_player_events(player: &mpris_server::Player, app: &AppHandle) {
    let app_handle = app.clone();
    player.connect_raise(move |_| {
        if let Some(window) = app_handle.get_webview_window("main") {
            if let Err(error) = window.show().and_then(|_| window.set_focus()) {
                eprintln!("Could not raise tanuki from MPRIS: {error}");
            }
        }
    });

    let app_handle = app.clone();
    player.connect_quit(move |_| app_handle.exit(0));

    let app_handle = app.clone();
    player.connect_play(move |_| emit_media_event(&app_handle, FrontendMediaEvent::Play));
    let app_handle = app.clone();
    player.connect_pause(move |_| emit_media_event(&app_handle, FrontendMediaEvent::Pause));
    let app_handle = app.clone();
    player.connect_play_pause(move |_| {
        emit_media_event(&app_handle, FrontendMediaEvent::Toggle);
    });
    let app_handle = app.clone();
    player.connect_stop(move |_| emit_media_event(&app_handle, FrontendMediaEvent::Stop));
    let app_handle = app.clone();
    player.connect_next(move |_| emit_media_event(&app_handle, FrontendMediaEvent::Next));
    let app_handle = app.clone();
    player.connect_previous(move |_| {
        emit_media_event(&app_handle, FrontendMediaEvent::Previous);
    });
    let app_handle = app.clone();
    player.connect_set_volume(move |_, volume| {
        emit_media_event(&app_handle, FrontendMediaEvent::Volume { volume });
    });
}

#[cfg(target_os = "linux")]
fn emit_media_event(app: &AppHandle, event: FrontendMediaEvent) {
    if let Err(error) = app.emit("media-control", event) {
        eprintln!("Could not forward an MPRIS event to tanuki: {error}");
    }
}

#[tauri::command]
pub fn update_media_metadata(
    metadata: MediaMetadataInput,
    state: State<'_, MediaState>,
) -> Result<(), String> {
    state.update_metadata(metadata)
}

#[tauri::command]
pub fn update_media_playback(
    playback: MediaPlaybackInput,
    state: State<'_, MediaState>,
) -> Result<(), String> {
    state.update_playback(playback)
}

#[tauri::command]
pub fn update_media_volume(
    input: MediaVolumeInput,
    state: State<'_, MediaState>,
) -> Result<(), String> {
    state.update_volume(input)
}
