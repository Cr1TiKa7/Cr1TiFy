//! The built-in player: Cr1TiFy as a Spotify Connect device that plays the audio itself,
//! so the app works without the official Spotify app (librespot does the streaming).
//!
//! It needs a Spotify Premium account. The first start asks for a login in the browser,
//! after that the credentials are cached in `<config dir>/cr1tify/player`. Once the device
//! shows up in the account it is registered as the fallback device of the [`Client`], so
//! "play" works even when no other device is active. The Web API stays the remote control:
//! everything else in the app (lists, queue, volume, seek) talks to the device like to any other.

use std::{path::PathBuf, sync::Arc, time::Duration};

use librespot_connect::{ConnectConfig, Spirc};
use librespot_core::{Session, SessionConfig, authentication::Credentials, cache::Cache, config::DeviceType};
use librespot_oauth::OAuthClientBuilder;
use librespot_playback::{
    audio_backend,
    config::{AudioFormat, PlayerConfig},
    mixer::{self, MixerConfig},
    player::Player,
};

use crate::{
    client::Client,
    error::{Error, Result},
};

/// The name of the device in the Spotify device list.
pub const DEVICE_NAME: &str = "Cr1TiFy";
/// The public client ID of librespot, registered for the loopback address below.
const OAUTH_CLIENT_ID: &str = "65b708073fc0480ea92a077233ca87bd";
const OAUTH_REDIRECT: &str = "http://127.0.0.1:8898/login";
const LOGIN_PAGE: &str = "<!doctype html><html><body style=\"font-family:sans-serif\">\
    <h1>Cr1TiFy</h1><p>The built-in player is logged in. You can close this tab.</p></body></html>";
/// How long to wait for the device to show up in the account.
const DEVICE_WAIT: Duration = Duration::from_secs(60);

/// What the player tells the window while it starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    Info(String),
    Error(String),
}

/// The folder for the cached player credentials.
pub fn cache_dir() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("cr1tify").join("player"))
}

fn player_error(e: impl std::fmt::Display) -> Error {
    Error::Player(e.to_string())
}

/// Starts the player in the background. Progress and problems go to `notify`. The task ends
/// when the connection is lost, which is reported as a notice too.
pub fn spawn(client: Arc<Client>, notify: impl Fn(Notice) + Send + Sync + 'static) {
    tokio::spawn(async move {
        notify(Notice::Info("Starting the built-in player...".into()));
        if let Err(e) = run(client, &notify).await {
            notify(Notice::Error(e.to_string()));
        }
    });
}

async fn run(client: Arc<Client>, notify: &(impl Fn(Notice) + Send + Sync)) -> Result<()> {
    let dir = cache_dir().ok_or_else(|| player_error("no config directory"))?;
    let cache = Cache::new(Some(dir.join("credentials")), Some(dir.join("volume")), None, None)
        .map_err(player_error)?;

    let credentials = match cache.credentials() {
        Some(c) => c,
        None => {
            notify(Notice::Info("Log in to Spotify in the browser to enable the built-in player".into()));
            let oauth = OAuthClientBuilder::new(OAUTH_CLIENT_ID, OAUTH_REDIRECT, vec!["streaming"])
                .open_in_browser()
                .with_custom_message(LOGIN_PAGE)
                .build()
                .map_err(player_error)?;
            let token = oauth.get_access_token_async().await.map_err(player_error)?;
            Credentials::with_access_token(token.access_token)
        }
    };

    let session = Session::new(SessionConfig::default(), Some(cache));
    let backend = audio_backend::find(None).ok_or_else(|| player_error("no audio backend"))?;
    let mixer = mixer::find(None).ok_or_else(|| player_error("no mixer"))?(MixerConfig::default())
        .map_err(player_error)?;
    let player = Player::new(PlayerConfig::default(), session.clone(), mixer.get_soft_volume(), move || {
        backend(None, AudioFormat::default())
    });
    let config = ConnectConfig {
        name: DEVICE_NAME.to_owned(),
        device_type: DeviceType::Computer,
        ..Default::default()
    };
    let (spirc, task) = Spirc::new(config, session, credentials, player, mixer)
        .await
        .map_err(player_error)?;
    // The device is only there while the task runs, keep it alive on its own task.
    let connection = tokio::spawn(task);

    match wait_for_device(&client).await {
        Some(id) => {
            client.set_fallback_device(Some(id));
            notify(Notice::Info(format!("Built-in player ready as \"{DEVICE_NAME}\"")));
        }
        None => notify(Notice::Error("The built-in player did not show up in your devices".into())),
    }

    let _ = connection.await;
    client.set_fallback_device(None);
    let _ = spirc.shutdown();
    Err(player_error("connection lost, restart the app to start it again"))
}

/// Polls the device list until the player shows up. Returns its ID.
async fn wait_for_device(client: &Client) -> Option<String> {
    let deadline = tokio::time::Instant::now() + DEVICE_WAIT;
    while tokio::time::Instant::now() < deadline {
        if let Ok(devices) = client.devices().await
            && let Some(id) = devices.into_iter().find(|d| d.name == DEVICE_NAME).and_then(|d| d.id)
        {
            return Some(id);
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    None
}
