use std::time::Duration;

use reqwest::{
    Method, StatusCode,
    header::{CONTENT_LENGTH, RETRY_AFTER},
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::json;
use tokio::sync::Mutex;

use crate::{
    auth::{self, Session, SessionStore, TOKEN_URL},
    error::{Error, Result},
    models::{
        Album, Artist, CursorPage, Device, Episode, FollowedArtists, Page, PlayTarget, PlaybackState, Playlist,
        PlaylistItem, Queue, RepeatMode, SavedAlbum, SavedShow, SavedTrack, SearchResults, SearchType,
        Track,
        User,
    },
};

pub const API_BASE: &str = "https://api.spotify.com/v1";
/// Refresh the access token this many seconds before it actually expires.
const REFRESH_MARGIN_SECS: u64 = 60;
/// Spotify accepts at most 40 URIs per library call and 100 per playlist call.
const LIBRARY_CHUNK: usize = 40;
/// How many pages of ten a search-based artist page reads.
const SEARCH_PAGES: u32 = 3;
const PLAYLIST_CHUNK: usize = 100;

pub struct Client {
    http: reqwest::Client,
    api_base: String,
    token_url: String,
    session: Mutex<Session>,
    store: Option<SessionStore>,
    /// A device to target when a play command finds no active device.
    fallback_device: std::sync::Mutex<Option<String>>,
}

#[derive(Deserialize)]
struct ApiErrorBody {
    error: ApiErrorInner,
}

#[derive(Deserialize)]
struct ApiErrorInner {
    #[serde(default)]
    message: String,
}

#[derive(Deserialize)]
struct DevicesBody {
    #[serde(default)]
    devices: Vec<Device>,
}

impl Client {
    /// Builds a client from a session. If a store is given, refreshed tokens are saved to it.
    pub fn new(session: Session, store: Option<SessionStore>) -> Self {
        Self {
            http: reqwest::Client::new(),
            api_base: API_BASE.to_owned(),
            token_url: TOKEN_URL.to_owned(),
            session: Mutex::new(session),
            store,
            fallback_device: std::sync::Mutex::new(None),
        }
    }

    /// Sets the device that `play` falls back to when Spotify reports no active device
    /// (for example the built-in player, which is idle until something is played on it).
    pub fn set_fallback_device(&self, device_id: Option<String>) {
        *self.fallback_device.lock().unwrap_or_else(|e| e.into_inner()) = device_id;
    }

    /// Whether a fallback device is set (the built-in player is up).
    pub fn has_fallback_device(&self) -> bool {
        self.fallback_device().is_some()
    }

    /// The id of the built-in player's device, once it is up.
    pub fn fallback_device_id(&self) -> Option<String> {
        self.fallback_device()
    }

    fn fallback_device(&self) -> Option<String> {
        self.fallback_device.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Loads the saved session from the default location.
    pub fn from_default_store() -> Result<Self> {
        let store = SessionStore::open_default()?;
        let session = store.load()?;
        Ok(Self::new(session, Some(store)))
    }

    /// Where the session of this client is saved, if it is saved at all.
    pub fn store(&self) -> Option<&SessionStore> {
        self.store.as_ref()
    }

    /// Overrides the API and token endpoints, useful for tests.
    pub fn with_base_urls(mut self, api_base: impl Into<String>, token_url: impl Into<String>) -> Self {
        self.api_base = api_base.into();
        self.token_url = token_url.into();
        self
    }

    /// A valid access token, refreshed when it is about to expire. The web player of the
    /// window uses it to play audio on this device.
    pub async fn token(&self) -> Result<String> {
        self.access_token(false).await
    }

    async fn access_token(&self, force_refresh: bool) -> Result<String> {
        let mut session = self.session.lock().await;
        if force_refresh || session.token.is_expiring(REFRESH_MARGIN_SECS) {
            let refresh = session
                .token
                .refresh_token
                .clone()
                .ok_or_else(|| Error::Auth("token expired and no refresh token, log in again".into()))?;
            session.token =
                auth::refresh_token(&self.http, &self.token_url, &session.client_id, &refresh).await?;
            if let Some(store) = &self.store {
                store.save(&session)?;
            }
        }
        Ok(session.token.access_token.clone())
    }

    /// Sends a request and returns the raw body (empty for 204). A 401 triggers one token refresh and retry.
    async fn send(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, String)],
        body: Option<serde_json::Value>,
    ) -> Result<String> {
        let url = format!("{}{}", self.api_base, path);
        let mut attempt = 0;
        loop {
            let token = self.access_token(attempt > 0).await?;
            let mut req = self.http.request(method.clone(), &url).bearer_auth(token).query(query);
            req = match &body {
                Some(b) => req.json(b),
                // Spotify's front end answers 411 without an explicit Content-Length, and
                // reqwest omits the header for an empty body.
                None if method != Method::GET => req.header(CONTENT_LENGTH, 0),
                None => req,
            };
            let resp = req.send().await?;
            let status = resp.status();

            if status == StatusCode::UNAUTHORIZED && attempt == 0 {
                attempt += 1;
                continue;
            }
            if status == StatusCode::TOO_MANY_REQUESTS {
                let secs = resp
                    .headers()
                    .get(RETRY_AFTER)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(1);
                return Err(Error::RateLimited(Duration::from_secs(secs)));
            }
            let text = resp.text().await?;
            if !status.is_success() {
                let mut message = serde_json::from_str::<ApiErrorBody>(&text)
                    .map(|b| b.error.message)
                    .unwrap_or_else(|_| text.clone());
                if status == StatusCode::FORBIDDEN && message.contains("Insufficient client scope") {
                    message.push_str(" (run `cr1tify login` again to grant the new permission)");
                }
                return Err(Error::Api {
                    status: status.as_u16(),
                    message,
                });
            }
            return Ok(text);
        }
    }

    async fn get<T: DeserializeOwned>(&self, path: &str, query: &[(&str, String)]) -> Result<T> {
        let text = self.send(Method::GET, path, query, None).await?;
        Ok(serde_json::from_str(&text)?)
    }

    // ---- profile ----

    pub async fn me(&self) -> Result<User> {
        self.get("/me", &[]).await
    }

    // ---- search ----

    pub async fn search(&self, query: &str, types: &[SearchType], limit: u32) -> Result<SearchResults> {
        let types = types.iter().map(|t| t.as_str()).collect::<Vec<_>>().join(",");
        self.get(
            "/search",
            &[("q", query.to_owned()), ("type", types), ("limit", limit.to_string())],
        )
        .await
    }

    // ---- library ----

    pub async fn my_playlists(&self, limit: u32, offset: u32) -> Result<Page<Playlist>> {
        self.get(
            "/me/playlists",
            &[("limit", limit.to_string()), ("offset", offset.to_string())],
        )
        .await
    }

    /// Your most listened tracks of a time range (`short_term`, `medium_term`, `long_term`).
    /// Needs the `user-top-read` scope.
    pub async fn top_tracks(&self, range: &str, limit: u32) -> Result<Page<Track>> {
        self.get("/me/top/tracks", &[("time_range", range.to_owned()), ("limit", limit.to_string())]).await
    }

    /// Your most listened artists of a time range. Needs the `user-top-read` scope.
    pub async fn top_artists(&self, range: &str, limit: u32) -> Result<Page<Artist>> {
        self.get("/me/top/artists", &[("time_range", range.to_owned()), ("limit", limit.to_string())]).await
    }

    /// The tracks played last, newest first (Spotify keeps at most 50).
    /// Needs the `user-read-recently-played` scope.
    pub async fn recently_played(&self, limit: u32) -> Result<Vec<crate::stats::Played>> {
        let body: crate::stats::RecentBody = self.get("/me/player/recently-played", &[("limit", limit.to_string())]).await?;
        Ok(body.into_played())
    }

    /// Logs in again in the browser, with all permissions the app uses today, and keeps the
    /// new session. For when a feature needs a permission the old login did not ask for.
    pub async fn relogin(&self, on_url: impl FnOnce(&str)) -> Result<()> {
        let (client_id, redirect_uri) = {
            let session = self.session.lock().await;
            (session.client_id.clone(), session.redirect_uri.clone())
        };
        let session = auth::login(&self.http, &client_id, &redirect_uri, auth::DEFAULT_SCOPES, on_url).await?;
        if let Some(store) = &self.store {
            store.save(&session)?;
        }
        *self.session.lock().await = session;
        Ok(())
    }

    /// Saved ("liked") tracks. Needs the `user-library-read` scope.
    pub async fn saved_tracks(&self, limit: u32, offset: u32) -> Result<Page<SavedTrack>> {
        self.get(
            "/me/tracks",
            &[("limit", limit.to_string()), ("offset", offset.to_string())],
        )
        .await
    }

    /// Saved albums. Needs the `user-library-read` scope.
    pub async fn saved_albums(&self, limit: u32, offset: u32) -> Result<Page<SavedAlbum>> {
        self.get(
            "/me/albums",
            &[("limit", limit.to_string()), ("offset", offset.to_string())],
        )
        .await
    }

    /// Downloads an image such as cover art. The URL is a public CDN link, so no token is sent.
    /// Refuses anything larger than 5 MB.
    pub async fn download_image(&self, url: &str) -> Result<Vec<u8>> {
        const MAX_BYTES: u64 = 5 * 1024 * 1024;
        let resp = self.http.get(url).send().await?;
        let status = resp.status();
        if !status.is_success() {
            return Err(Error::Api {
                status: status.as_u16(),
                message: "image download failed".into(),
            });
        }
        if resp.content_length().is_some_and(|n| n > MAX_BYTES) {
            return Err(Error::InvalidInput("image is larger than 5 MB".into()));
        }
        let bytes = resp.bytes().await?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(Error::InvalidInput("image is larger than 5 MB".into()));
        }
        Ok(bytes.to_vec())
    }

    /// Saved podcast shows. Needs the `user-library-read` scope.
    pub async fn saved_shows(&self, limit: u32, offset: u32) -> Result<Page<SavedShow>> {
        self.get(
            "/me/shows",
            &[("limit", limit.to_string()), ("offset", offset.to_string())],
        )
        .await
    }

    /// The episodes of a show (bare show ID), newest first.
    pub async fn show_episodes(&self, show_id: &str, limit: u32, offset: u32) -> Result<Page<Episode>> {
        self.get(
            &format!("/shows/{show_id}/episodes"),
            &[("limit", limit.to_string()), ("offset", offset.to_string())],
        )
        .await
    }

    /// The tracks of an album (bare album ID).
    pub async fn album_tracks(&self, album_id: &str, limit: u32, offset: u32) -> Result<Page<Track>> {
        self.get(
            &format!("/albums/{album_id}/tracks"),
            &[("limit", limit.to_string()), ("offset", offset.to_string())],
        )
        .await
    }

    /// The albums and singles of an artist, newest first.
    pub async fn artist_albums(&self, artist_id: &str, limit: u32) -> Result<Page<Album>> {
        self.artist_albums_page(artist_id, limit, 0).await
    }

    /// One page of the albums and singles of an artist (Spotify allows at most 10 per page).
    pub async fn artist_albums_page(&self, artist_id: &str, limit: u32, offset: u32) -> Result<Page<Album>> {
        self.get(
            &format!("/artists/{artist_id}/albums"),
            &[("include_groups", "album,single".to_owned()), ("limit", limit.to_string()), ("offset", offset.to_string())],
        )
        .await
    }

    /// The best known songs of an artist. Spotify has taken the top tracks endpoint away from
    /// new apps in some regions, so when it answers nothing the songs of the artist that a
    /// search finds are used instead.
    pub async fn artist_top_tracks(&self, artist_id: &str, name: &str) -> Result<Vec<Track>> {
        #[derive(serde::Deserialize)]
        struct Body {
            #[serde(default)]
            tracks: Vec<Track>,
        }
        // The endpoint is gone for many apps and answers late, so do not wait long for it.
        let top: Result<Body> = match tokio::time::timeout(
            Duration::from_secs(4),
            self.get(&format!("/artists/{artist_id}/top-tracks"), &[("market", "from_token".to_owned())]),
        )
        .await
        {
            Ok(r) => r,
            Err(_) => Err(Error::InvalidInput("top tracks timed out".into())),
        };
        if let Ok(body) = top
            && !body.tracks.is_empty()
        {
            return Ok(body.tracks);
        }
        // A search returns few songs per page (about five), so read a few pages and keep the
        // songs of this artist, each title once.
        let query = format!("artist:\"{}\"", name.replace('"', ""));
        let mut songs: Vec<Track> = Vec::new();
        let mut last_error = None;
        for page in 0..SEARCH_PAGES {
            match self.search_page(&query, SearchType::Track, page * 10).await {
                Ok(found) => {
                    let items = found.tracks.map(|p| p.items).unwrap_or_default();
                    let empty = items.is_empty();
                    for t in items.into_iter().filter(|t| t.artists.iter().any(|a| a.id.as_deref() == Some(artist_id))) {
                        if !songs.iter().any(|s| s.name.eq_ignore_ascii_case(&t.name)) {
                            songs.push(t);
                        }
                    }
                    if empty {
                        break;
                    }
                }
                Err(e) => {
                    last_error = Some(e);
                    break;
                }
            }
        }
        match (songs.is_empty(), last_error) {
            (true, Some(e)) => Err(e),
            _ => Ok(songs),
        }
    }

    /// The releases of an artist found by a search, for when the albums endpoint refuses the
    /// app (Spotify limits it hard). Only releases the artist is on, newest first, each once.
    pub async fn artist_albums_by_search(&self, artist_id: &str, name: &str) -> Result<Vec<Album>> {
        let query = format!("artist:\"{}\"", name.replace('"', ""));
        let mut albums: Vec<Album> = Vec::new();
        for page in 0..SEARCH_PAGES {
            let found = self.search_page(&query, SearchType::Album, page * 10).await;
            let items = match found {
                Ok(f) => f.albums.map(|p| p.items).unwrap_or_default(),
                Err(e) if albums.is_empty() => return Err(e),
                Err(_) => break,
            };
            let full = items.len() >= 10;
            for a in items.into_iter().filter(|a| a.artists.iter().any(|x| x.id.as_deref() == Some(artist_id))) {
                // The same release often shows up twice (other editions): list its title once.
                if !albums.iter().any(|x| x.id == a.id || (x.name.eq_ignore_ascii_case(&a.name) && x.album_type == a.album_type)) {
                    albums.push(a);
                }
            }
            if !full {
                break;
            }
        }
        albums.sort_by(|a, b| b.release_date.cmp(&a.release_date));
        Ok(albums)
    }

    /// The newest releases of an artist found by search, for the years `from` to `to`. One
    /// request: the way to ask for many artists when the album endpoint limits the app.
    pub async fn artist_recent_by_search(&self, artist_id: &str, name: &str, from: i64, to: i64) -> Result<Vec<Album>> {
        let query = format!("artist:\"{}\" year:{from}-{to}", name.replace('"', ""));
        let found = self.search_page(&query, SearchType::Album, 0).await?;
        let mut albums: Vec<Album> = found.albums.map(|p| p.items).unwrap_or_default();
        albums.retain(|a| a.artists.iter().any(|x| x.id.as_deref() == Some(artist_id)));
        Ok(albums)
    }

    async fn search_page(&self, query: &str, kind: SearchType, offset: u32) -> Result<SearchResults> {
        self.get(
            "/search",
            &[("q", query.to_owned()), ("type", kind.as_str().to_owned()), ("limit", "10".to_owned()), ("offset", offset.to_string())],
        )
        .await
    }

    /// Artists you follow. Pass the cursor of the previous page to continue.
    /// Needs the `user-follow-read` scope.
    pub async fn followed_artists(&self, limit: u32, after: Option<&str>) -> Result<CursorPage<Artist>> {
        let mut query = vec![("type", "artist".to_owned()), ("limit", limit.to_string())];
        if let Some(a) = after {
            query.push(("after", a.to_owned()));
        }
        let body: FollowedArtists = self.get("/me/following", &query).await?;
        Ok(body.artists)
    }

    /// Saves tracks (or other items) to "Liked Songs"/the library. Needs `user-library-modify`.
    pub async fn save_to_library(&self, uris: &[String]) -> Result<()> {
        for chunk in uris.chunks(LIBRARY_CHUNK) {
            let query = [("uris", chunk.join(","))];
            self.send(Method::PUT, "/me/library", &query, None).await?;
        }
        Ok(())
    }

    pub async fn remove_from_library(&self, uris: &[String]) -> Result<()> {
        for chunk in uris.chunks(LIBRARY_CHUNK) {
            let query = [("uris", chunk.join(","))];
            self.send(Method::DELETE, "/me/library", &query, None).await?;
        }
        Ok(())
    }

    /// For each URI, whether it is in the library. The result has the same order as `uris`.
    pub async fn in_library(&self, uris: &[String]) -> Result<Vec<bool>> {
        let mut out = Vec::with_capacity(uris.len());
        for chunk in uris.chunks(LIBRARY_CHUNK) {
            let found: Vec<bool> = self
                .get("/me/library/contains", &[("uris", chunk.join(","))])
                .await?;
            out.extend(found);
        }
        Ok(out)
    }

    /// Creates a playlist for the logged in user. Needs `playlist-modify-private`
    /// (and `playlist-modify-public` for public playlists).
    pub async fn create_playlist(
        &self,
        name: &str,
        public: bool,
        description: Option<&str>,
    ) -> Result<Playlist> {
        let mut body = json!({ "name": name, "public": public });
        if let Some(d) = description {
            body["description"] = json!(d);
        }
        let text = self.send(Method::POST, "/me/playlists", &[], Some(body)).await?;
        Ok(serde_json::from_str(&text)?)
    }

    /// "Deletes" a playlist: removes it from your library (unfollows it). Others who follow it keep it.
    pub async fn delete_playlist(&self, playlist_id: &str) -> Result<()> {
        self.remove_from_library(&[format!("spotify:playlist:{playlist_id}")])
            .await
    }

    /// Sets the cover of a playlist you own from a JPEG. Needs `ugc-image-upload`.
    pub async fn set_playlist_cover(&self, playlist_id: &str, jpeg: &[u8]) -> Result<()> {
        use base64::Engine as _;
        let url = format!("{}/playlists/{playlist_id}/images", self.api_base);
        let body = base64::engine::general_purpose::STANDARD.encode(jpeg);
        let mut attempt = 0;
        loop {
            let token = self.access_token(attempt > 0).await?;
            let resp = self.http.put(&url).bearer_auth(token).header("Content-Type", "image/jpeg").body(body.clone()).send().await?;
            let status = resp.status();
            if status == StatusCode::UNAUTHORIZED && attempt == 0 {
                attempt += 1;
                continue;
            }
            if status.is_success() {
                return Ok(());
            }
            let text = resp.text().await?;
            let message = serde_json::from_str::<ApiErrorBody>(&text).map(|b| b.error.message).unwrap_or(text);
            return Err(Error::Api { status: status.as_u16(), message });
        }
    }

    /// Appends tracks to the end of a playlist you own or collaborate on.
    pub async fn playlist_add(&self, playlist_id: &str, uris: &[String]) -> Result<()> {
        for chunk in uris.chunks(PLAYLIST_CHUNK) {
            self.send(
                Method::POST,
                &format!("/playlists/{playlist_id}/items"),
                &[],
                Some(json!({ "uris": chunk })),
            )
            .await?;
        }
        Ok(())
    }

    /// Replaces the whole content of a playlist with these tracks, in this order. The first
    /// 100 go in one call that clears the playlist, the rest is added behind them (each add
    /// is tried twice, a track that gets lost here would be gone from the playlist).
    pub async fn playlist_replace(&self, playlist_id: &str, uris: &[String]) -> Result<()> {
        let first = uris.len().min(PLAYLIST_CHUNK);
        self.send(Method::PUT, &format!("/playlists/{playlist_id}/items"), &[], Some(json!({ "uris": &uris[..first] }))).await?;
        for chunk in uris[first..].chunks(PLAYLIST_CHUNK) {
            if self.playlist_add(playlist_id, chunk).await.is_err() {
                self.playlist_add(playlist_id, chunk).await?;
            }
        }
        Ok(())
    }

    /// Puts one track into a playlist at a 0-based place.
    pub async fn playlist_add_at(&self, playlist_id: &str, uri: &str, position: usize) -> Result<()> {
        self.send(
            Method::POST,
            &format!("/playlists/{playlist_id}/items"),
            &[],
            Some(json!({ "uris": [uri], "position": position })),
        )
        .await
        .map(drop)
    }

    /// Moves one entry within a playlist. Both positions are 0-based; `to` is the
    /// position the entry has afterwards.
    pub async fn playlist_move(&self, playlist_id: &str, from: u32, to: u32) -> Result<()> {
        if from == to {
            return Ok(());
        }
        // `insert_before` counts positions before the move, so moving down needs one more.
        let insert_before = if to > from { to + 1 } else { to };
        self.send(
            Method::PUT,
            &format!("/playlists/{playlist_id}/items"),
            &[],
            Some(json!({ "range_start": from, "insert_before": insert_before, "range_length": 1 })),
        )
        .await
        .map(drop)
    }

    /// Changes name, description or visibility of a playlist you own. `None` leaves a field as it is.
    pub async fn update_playlist(
        &self,
        playlist_id: &str,
        name: Option<&str>,
        description: Option<&str>,
        public: Option<bool>,
    ) -> Result<()> {
        let mut body = serde_json::Map::new();
        if let Some(n) = name {
            body.insert("name".into(), json!(n));
        }
        if let Some(d) = description {
            body.insert("description".into(), json!(d));
        }
        if let Some(p) = public {
            body.insert("public".into(), json!(p));
        }
        self.send(
            Method::PUT,
            &format!("/playlists/{playlist_id}"),
            &[],
            Some(serde_json::Value::Object(body)),
        )
        .await
        .map(drop)
    }

    /// Removes all occurrences of the given tracks from a playlist.
    pub async fn playlist_remove(&self, playlist_id: &str, uris: &[String]) -> Result<()> {
        for chunk in uris.chunks(PLAYLIST_CHUNK) {
            let items: Vec<_> = chunk.iter().map(|u| json!({ "uri": u })).collect();
            self.send(
                Method::DELETE,
                &format!("/playlists/{playlist_id}/items"),
                &[],
                Some(json!({ "items": items })),
            )
            .await?;
        }
        Ok(())
    }

    /// Entries of a playlist. `playlist_id` is the bare ID, see [`crate::models::parse_spotify_id`].
    pub async fn playlist_items(
        &self,
        playlist_id: &str,
        limit: u32,
        offset: u32,
    ) -> Result<Page<PlaylistItem>> {
        self.get(
            &format!("/playlists/{playlist_id}/items"),
            &[("limit", limit.to_string()), ("offset", offset.to_string())],
        )
        .await
    }

    // ---- player ----

    pub async fn queue(&self) -> Result<Queue> {
        self.get("/me/player/queue", &[]).await
    }

    /// Adds a track or episode URI to the end of the queue. Spotify cannot remove it again.
    pub async fn add_to_queue(&self, uri: &str, device_id: Option<&str>) -> Result<()> {
        let mut query = vec![("uri", uri.to_owned())];
        query.extend(device_query(device_id));
        self.send(Method::POST, "/me/player/queue", &query, None)
            .await
            .map(drop)
    }

    /// Returns `None` when nothing is playing (Spotify answers 204).
    pub async fn playback_state(&self) -> Result<Option<PlaybackState>> {
        let text = self.send(Method::GET, "/me/player", &[], None).await?;
        if text.trim().is_empty() {
            return Ok(None);
        }
        Ok(Some(serde_json::from_str(&text)?))
    }

    pub async fn devices(&self) -> Result<Vec<Device>> {
        let body: DevicesBody = self.get("/me/player/devices", &[]).await?;
        Ok(body.devices)
    }

    /// Moves playback to another device. `play` starts playback there, otherwise the
    /// current play/pause state is kept.
    pub async fn transfer_playback(&self, device_id: &str, play: bool) -> Result<()> {
        self.send(
            Method::PUT,
            "/me/player",
            &[],
            Some(json!({ "device_ids": [device_id], "play": play })),
        )
        .await
        .map(drop)
    }

    pub async fn play(&self, target: PlayTarget, device_id: Option<&str>) -> Result<()> {
        let body = match target {
            PlayTarget::Resume => None,
            PlayTarget::Uris(uris) => Some(json!({ "uris": uris })),
            PlayTarget::Context(uri) => Some(json!({ "context_uri": uri })),
            PlayTarget::ContextAt {
                context_uri,
                track_uri,
            } => Some(json!({ "context_uri": context_uri, "offset": { "uri": track_uri } })),
        };
        let result = self
            .send(Method::PUT, "/me/player/play", &device_query(device_id), body.clone())
            .await;
        // "No active device" is a 404. With a fallback device, play there instead.
        if let (Err(Error::Api { status: 404, .. }), None, Some(fallback)) =
            (&result, device_id, self.fallback_device())
        {
            return self
                .send(Method::PUT, "/me/player/play", &device_query(Some(&fallback)), body)
                .await
                .map(drop);
        }
        result.map(drop)
    }

    pub async fn pause(&self, device_id: Option<&str>) -> Result<()> {
        self.send(Method::PUT, "/me/player/pause", &device_query(device_id), None)
            .await
            .map(drop)
    }

    pub async fn next(&self, device_id: Option<&str>) -> Result<()> {
        self.send(Method::POST, "/me/player/next", &device_query(device_id), None)
            .await
            .map(drop)
    }

    pub async fn previous(&self, device_id: Option<&str>) -> Result<()> {
        self.send(Method::POST, "/me/player/previous", &device_query(device_id), None)
            .await
            .map(drop)
    }

    /// Sets the volume, `percent` is clamped to 0..=100.
    pub async fn set_volume(&self, percent: u8, device_id: Option<&str>) -> Result<()> {
        let mut query = vec![("volume_percent", percent.min(100).to_string())];
        query.extend(device_query(device_id));
        self.send(Method::PUT, "/me/player/volume", &query, None)
            .await
            .map(drop)
    }

    /// Jumps to a position in the current track.
    pub async fn seek(&self, position_ms: u64, device_id: Option<&str>) -> Result<()> {
        let mut query = vec![("position_ms", position_ms.to_string())];
        query.extend(device_query(device_id));
        self.send(Method::PUT, "/me/player/seek", &query, None)
            .await
            .map(drop)
    }

    pub async fn set_shuffle(&self, on: bool, device_id: Option<&str>) -> Result<()> {
        let mut query = vec![("state", on.to_string())];
        query.extend(device_query(device_id));
        self.send(Method::PUT, "/me/player/shuffle", &query, None)
            .await
            .map(drop)
    }

    pub async fn set_repeat(&self, mode: RepeatMode, device_id: Option<&str>) -> Result<()> {
        let mut query = vec![("state", mode.as_str().to_owned())];
        query.extend(device_query(device_id));
        self.send(Method::PUT, "/me/player/repeat", &query, None)
            .await
            .map(drop)
    }
}

fn device_query(device_id: Option<&str>) -> Vec<(&'static str, String)> {
    device_id
        .map(|d| vec![("device_id", d.to_owned())])
        .unwrap_or_default()
}
