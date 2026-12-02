//! A terminal UI for the client, built with ratatui.
//!
//! `app` holds the state and key handling, `ui` draws it, and this module runs
//! the event loop: keys go to the app, the actions it returns are executed
//! against the API in background tasks, and their results come back as messages.

pub mod app;
pub mod cover;
pub mod ui;

use std::{sync::Arc, time::Duration};

use ratatui::{
    DefaultTerminal,
    crossterm::event::{self, Event, KeyEventKind},
};
use tokio::{sync::mpsc, time};

use crate::{
    client::Client,
    error::Result,
    models::{Album, SearchType, Track},
};
use app::{Action, App, Msg, Tab};

const REDRAW_EVERY: Duration = Duration::from_millis(250);
/// Playback is re-read from Spotify every this many redraws.
const POLL_EVERY_TICKS: u32 = 12;
/// Spotify needs a moment before the state reflects a command.
const REFRESH_DELAY: Duration = Duration::from_millis(400);
const PAGE: u32 = 50;

/// Runs the UI until the user quits. Restores the terminal on the way out, also on errors.
pub async fn run(client: Client) -> Result<()> {
    let mut terminal = ratatui::init();
    let result = event_loop(&mut terminal, Arc::new(client)).await;
    ratatui::restore();
    result
}

async fn event_loop(terminal: &mut DefaultTerminal, client: Arc<Client>) -> Result<()> {
    let (tx, mut rx) = mpsc::unbounded_channel::<Msg>();
    spawn_input_thread(tx.clone());
    spawn_playback_poll(client.clone(), tx.clone(), Duration::ZERO);

    let mut app = App::new();
    let mut ticker = time::interval(REDRAW_EVERY);
    let mut ticks = 0u32;

    while !app.quit {
        terminal.draw(|f| ui::render(f, &app))?;
        tokio::select! {
            Some(msg) = rx.recv() => match msg {
                Msg::Key(key) => {
                    for action in app.handle_key(key) {
                        dispatch(client.clone(), tx.clone(), action);
                    }
                }
                other => {
                    app.apply(other);
                    if let Some(url) = app.take_cover_request() {
                        spawn_cover_load(client.clone(), tx.clone(), url);
                    }
                }
            },
            _ = ticker.tick() => {
                ticks += 1;
                if ticks.is_multiple_of(POLL_EVERY_TICKS) {
                    spawn_playback_poll(client.clone(), tx.clone(), Duration::ZERO);
                }
            }
        }
    }
    Ok(())
}

/// Reads terminal events on a plain thread and forwards key presses.
/// It ends by itself once the receiver is gone.
fn spawn_input_thread(tx: mpsc::UnboundedSender<Msg>) {
    std::thread::spawn(move || {
        loop {
            match event::poll(Duration::from_millis(100)) {
                Ok(true) => {
                    if let Ok(Event::Key(key)) = event::read()
                        && key.kind == KeyEventKind::Press
                        && tx.send(Msg::Key(key)).is_err()
                    {
                        break;
                    }
                }
                Ok(false) => {
                    if tx.is_closed() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });
}

/// Downloads and decodes a cover in the background. A failure is reported as `image: None`.
pub fn spawn_cover_load(client: Arc<Client>, tx: mpsc::UnboundedSender<Msg>, url: String) {
    tokio::spawn(async move {
        let image = match client.download_image(&url).await {
            Ok(bytes) => tokio::task::spawn_blocking(move || cover::decode(&bytes))
                .await
                .ok()
                .flatten(),
            Err(_) => None,
        };
        let _ = tx.send(Msg::Cover { url, image });
    });
}

pub fn spawn_playback_poll(client: Arc<Client>, tx: mpsc::UnboundedSender<Msg>, delay: Duration) {
    tokio::spawn(async move {
        if !delay.is_zero() {
            time::sleep(delay).await;
        }
        let msg = match client.playback_state().await {
            Ok(state) => Msg::Playback(state),
            Err(e) => Msg::Error(short_error(&e)),
        };
        let _ = tx.send(msg);
    });
}

pub fn dispatch(client: Arc<Client>, tx: mpsc::UnboundedSender<Msg>, action: Action) {
    tokio::spawn(async move {
        let refresh = action.changes_playback();
        match execute(&client, action).await {
            Ok(Some(msg)) => {
                let _ = tx.send(msg);
            }
            Ok(None) => {}
            Err(e) => {
                let _ = tx.send(Msg::Error(short_error(&e)));
            }
        }
        if refresh {
            spawn_playback_poll(client, tx, REFRESH_DELAY);
        }
    });
}

/// The releases of the last weeks of the (up to 50) followed artists. One request per
/// artist, one after the other, in the background.
async fn load_radar(client: &Client) -> Result<Vec<Album>> {
    let artists = client.followed_artists(PAGE, None).await?.items;
    let mut albums = Vec::new();
    for id in artists.into_iter().filter_map(|a| a.id) {
        // One artist failing must not hide the others.
        if let Ok(page) = client.artist_albums(&id, 10).await {
            albums.extend(page.items);
        }
    }
    Ok(crate::release_radar::recent(albums, crate::release_radar::today()))
}

/// Performs one action. Loads return the data as a message, commands return nothing.
async fn execute(client: &Client, action: Action) -> Result<Option<Msg>> {
    match action {
        Action::Play(target) => client.play(target, None).await?,
        Action::Pause => client.pause(None).await?,
        Action::Next => client.next(None).await?,
        Action::Previous => client.previous(None).await?,
        Action::SetVolume(v) => client.set_volume(v, None).await?,
        Action::Seek(ms) => client.seek(ms, None).await?,
        Action::SetShuffle(on) => client.set_shuffle(on, None).await?,
        Action::SetRepeat(mode) => client.set_repeat(mode, None).await?,
        Action::LoadPlaylists => {
            let page = client.my_playlists(PAGE, 0).await?;
            return Ok(Some(Msg::Playlists(page.items)));
        }
        Action::LoadPlaylist { id, name, uri, offset } => {
            let page = client.playlist_items(&id, PAGE, offset).await?;
            let (total, next_offset) = (page.total, next_offset(offset, page.next.is_some(), page.total));
            // Unavailable entries have no track and are skipped.
            let tracks: Vec<Track> = page.items.into_iter().filter_map(|i| i.item).collect();
            return Ok(Some(Msg::DetailTracks {
                tab: Tab::Playlists,
                name,
                uri,
                tracks,
                total,
                offset: next_offset,
                append: offset > 0,
            }));
        }
        Action::LoadAlbums { offset } => {
            let page = client.saved_albums(PAGE, offset).await?;
            let (total, next) = (page.total, next_offset(offset, page.next.is_some(), page.total));
            let albums = page.items.into_iter().map(|s| s.album).collect();
            return Ok(Some(Msg::Albums { albums, total, offset: next, append: offset > 0 }));
        }
        Action::LoadAlbum { id, name, uri, offset } => {
            let page = client.album_tracks(&id, PAGE, offset).await?;
            let (total, next) = (page.total, next_offset(offset, page.next.is_some(), page.total));
            return Ok(Some(Msg::DetailTracks {
                tab: Tab::Albums,
                name,
                uri,
                tracks: page.items,
                total,
                offset: next,
                append: offset > 0,
            }));
        }
        Action::LoadArtists { after } => {
            let append = after.is_some();
            let page = client.followed_artists(PAGE, after.as_deref()).await?;
            let next = page.next_cursor().map(str::to_owned);
            return Ok(Some(Msg::Artists { total: page.total, artists: page.items, next, append }));
        }
        Action::LoadLiked { offset } => {
            let page = client.saved_tracks(PAGE, offset).await?;
            let (total, next_offset) = (page.total, next_offset(offset, page.next.is_some(), page.total));
            let tracks: Vec<Track> = page.items.into_iter().map(|s| s.track).collect();
            return Ok(Some(Msg::Liked {
                tracks,
                total,
                offset: next_offset,
                append: offset > 0,
            }));
        }
        Action::LoadDevices => return Ok(Some(Msg::Devices(client.devices().await?))),
        Action::Transfer { id, name } => {
            // Keep playing if something was playing, the device list may show the old state.
            let was_playing = client.playback_state().await?.is_some_and(|s| s.is_playing);
            client.transfer_playback(&id, was_playing).await?;
            return Ok(Some(Msg::Notice(format!("Playback moved to {name}"))));
        }
        Action::AddToQueue(uri) => {
            client.add_to_queue(&uri, None).await?;
            return Ok(Some(Msg::Notice("Added to the queue".into())));
        }
        Action::Like(uri) => {
            client.save_to_library(&[uri]).await?;
            return Ok(Some(Msg::Notice("Added to Liked Songs".into())));
        }
        Action::Unlike(uri) => {
            client.remove_from_library(&[uri]).await?;
            return Ok(Some(Msg::Notice("Removed from Liked Songs".into())));
        }
        Action::LoadQueue => return Ok(Some(Msg::Queue(client.queue().await?))),
        Action::LoadRadar => return Ok(Some(Msg::Radar(load_radar(client).await?))),
        Action::CheckLiked(uri) => {
            let liked = client.in_library(std::slice::from_ref(&uri)).await?.first().copied().unwrap_or(false);
            return Ok(Some(Msg::LikedState { uri, liked }));
        }
        Action::LoadMe => {
            let me = client.me().await?;
            return Ok(Some(Msg::Me(me.display_name.unwrap_or(me.id))));
        }
        Action::Search(query) => {
            let res = client.search(&query, &[SearchType::Track], 10).await?;
            let tracks = res.tracks.map(|p| p.items).unwrap_or_default();
            return Ok(Some(Msg::SearchResults(tracks)));
        }
    }
    Ok(None)
}

/// Offset of the page after the one at `offset`. Counted in raw entries, not in the items kept,
/// because null entries are dropped while parsing and would shift later pages.
fn next_offset(offset: u32, has_next: bool, total: u32) -> u32 {
    if has_next { offset + PAGE } else { total.max(offset) }
}

/// One line, so a long HTML error body cannot wreck the layout.
fn short_error(e: &crate::error::Error) -> String {
    let text = e.to_string();
    let line = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("error");
    line.chars().take(200).collect()
}
