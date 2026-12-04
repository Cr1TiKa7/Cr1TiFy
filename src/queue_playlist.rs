//! Playing a list of songs that is too long for one request to Spotify. The list goes into a
//! private playlist of the user ("Cr1TiFy queue (temporary)"), which is made the first time
//! and filled again each time, and the playlist is played from its first song.

use crate::{
    client::Client,
    error::{Error, Result},
    models::PlayTarget,
};

/// How many songs one request to Spotify takes to play directly.
pub const DIRECT_LIMIT: usize = 100;

const NAME: &str = "Cr1TiFy queue (temporary)";
const DESCRIPTION: &str = "Filled by Cr1TiFy each time a long list of songs is played. Safe to delete.";

fn id_file() -> Option<std::path::PathBuf> {
    crate::equalizer::config_dir().map(|d| d.join("queue-playlist.txt"))
}

fn remembered() -> Option<String> {
    let text = std::fs::read_to_string(id_file()?).ok()?;
    Some(text.trim().to_owned()).filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric()))
}

fn remember(id: &str) {
    if cfg!(test) {
        return;
    }
    if let Some(path) = id_file() {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, id);
    }
}

/// Plays `uris` in this order, from the first.
pub async fn play_many(client: &Client, uris: &[String]) -> Result<()> {
    let Some(first) = uris.first() else { return Ok(()) };
    if uris.len() <= DIRECT_LIMIT {
        return client.play(PlayTarget::Uris(uris.to_vec()), None).await;
    }
    let known = remembered();
    let id = fill(client, uris, known.as_deref()).await?;
    if known.as_deref() != Some(id.as_str()) {
        remember(&id);
    }
    client.play(PlayTarget::ContextAt { context_uri: format!("spotify:playlist:{id}"), track_uri: first.clone() }, None).await
}

/// Puts the songs into the playlist of the queue (`known`, if there is one); a playlist the
/// user deleted is made again. Returns the ID of the playlist.
pub async fn fill(client: &Client, uris: &[String], known: Option<&str>) -> Result<String> {
    fill_as(client, NAME, DESCRIPTION, uris, known).await
}

/// The same for any private playlist this app made: `known` is its ID, if it made one before.
/// Only that playlist is ever written, and only tracks of Spotify go into it.
pub async fn fill_as(client: &Client, name: &str, description: &str, uris: &[String], known: Option<&str>) -> Result<String> {
    let uris: Vec<String> = uris.iter().filter(|u| u.starts_with("spotify:track:")).cloned().collect();
    let uris = &uris[..];
    if let Some(id) = known {
        match client.playlist_replace(id, uris).await {
            Ok(()) => return Ok(id.to_owned()),
            Err(Error::Api { status: 403 | 404, .. }) => {}
            Err(e) => return Err(e),
        }
    }
    let list = client.create_playlist(name, false, Some(description)).await?;
    let id = list.id.ok_or_else(|| Error::Auth("Spotify gave no id for the new playlist".into()))?;
    client.playlist_replace(&id, uris).await?;
    Ok(id)
}
