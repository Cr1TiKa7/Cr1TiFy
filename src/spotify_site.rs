//! Spotify's own playlists (Discover Weekly, Daily Mixes, Release Radar, "Your Top Songs"):
//! since late 2024 the official Web API does not hand their songs to apps. The web player of
//! Spotify still gets them, so the window can open `open.spotify.com` in a web view of its
//! own, where the user logs in as in any browser. The real web player runs unchanged; a small
//! script only reads the token the page itself uses for its requests (like a browser
//! extension would) and the playlists the library of the page shows. With that token the
//! songs are read with the normal Web API calls and can be copied into a playlist of the user.
//!
//! This is not an official use: Spotify's terms do not allow it, so it is off until the user
//! switches it on. The token is only kept in memory, nothing is decrypted, and the audio still
//! comes from the player of the window.

use std::collections::BTreeMap;
use std::future::Future;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Deserialize;

use crate::auth::{Session, Token};
use crate::client::Client;
use crate::error::{Error, Result};
use crate::models::{Playlist, Track};

/// The page that holds the library and the web player.
pub const SITE_URL: &str = "https://open.spotify.com";
/// The login page of Spotify, for when the page of the web player stays blank.
pub const LOGIN_URL: &str = "https://accounts.spotify.com/login?continue=https%3A%2F%2Fopen.spotify.com%2F";
/// The host the messages of the script are accepted from.
pub const SITE_HOST: &str = "open.spotify.com";
/// Spotify's own playlists have ids that start like this.
const MADE_PREFIX: &str = "37i9dQZ";
/// The playlists of Spotify that are wanted, told by a word in their name: the mixtapes, the
/// Release Radar and the year reviews. Radios, "This Is" lists, moods and the like are left out.
const WANTED: [&str; 5] = ["mixtape", "release radar", "jahresrückblick", "rückblick", "wrapped"];

/// Whether a playlist of Spotify is one of the wanted kinds.
pub fn wanted(name: &str) -> bool {
    let name = name.to_lowercase().replace('-', " ");
    WANTED.iter().any(|w| name.contains(w))
}

/// How many pages of 50 the list of playlists reads, at most.
const MAX_PAGES: u32 = 8;
/// How many songs a copy takes, at most.
const MAX_SONGS: u32 = 300;
/// How often a request is tried again after a rate limit, and the longest wait that is worth it.
const RETRIES: u32 = 3;
const MAX_WAIT: Duration = Duration::from_secs(60);

/// Runs a request and tries it again after a short rate limit (the page of the web player
/// uses the same token and can use up the budget for a moment).
async fn patiently<T, F, Fut>(mut request: F) -> Result<T>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T>>,
{
    let mut tries = 0;
    loop {
        match request().await {
            Err(Error::RateLimited(wait)) if tries < RETRIES && wait <= MAX_WAIT => {
                tries += 1;
                let pad = if cfg!(test) { Duration::ZERO } else { Duration::from_secs(1) };
                tokio::time::sleep(wait + pad).await;
            }
            other => return other,
        }
    }
}

/// Runs on every page of the view before the page's own scripts. It reports each bearer token
/// the page sends to Spotify, and every 4 seconds the playlists of Spotify the page shows.
pub const SCRIPT: &str = r#"(() => {
  if (window.__cr1tify) return;
  window.__cr1tify = true;
  const post = o => { try { window.ipc.postMessage(JSON.stringify(o)); } catch (e) {} };
  const ours = u => /spotify\.com|spotify\.net|spclient|scdn\.co/i.test(String(u || ''));
  let last = '';
  const grab = (url, v) => {
    if (typeof v === 'string' && /^Bearer /i.test(v) && v.length > 40 && v !== last && ours(url)) {
      last = v;
      let host = '';
      try { host = new URL(String(url), location.href).host; } catch (e) {}
      post({ type: 'token', token: v.slice(7), host });
    }
  };
  const header = (url, h) => {
    if (!h) return;
    if (typeof Headers !== 'undefined' && h instanceof Headers) { grab(url, h.get('authorization')); return; }
    if (Array.isArray(h)) { h.forEach(p => { if (String(p[0]).toLowerCase() === 'authorization') grab(url, p[1]); }); return; }
    for (const k in h) { if (k.toLowerCase() === 'authorization') grab(url, h[k]); }
  };
  const realFetch = window.fetch;
  window.fetch = function (input, init) {
    try {
      const url = typeof input === 'string' ? input : (input && input.url);
      header(url, (init && init.headers) || (input && input.headers));
    } catch (e) {}
    return realFetch.apply(this, arguments);
  };
  const realOpen = XMLHttpRequest.prototype.open;
  XMLHttpRequest.prototype.open = function (m, url) { this.__cr1url = url; return realOpen.apply(this, arguments); };
  const realSet = XMLHttpRequest.prototype.setRequestHeader;
  XMLHttpRequest.prototype.setRequestHeader = function (k, v) {
    try { if (String(k).toLowerCase() === 'authorization') grab(this.__cr1url, v); } catch (e) {}
    return realSet.apply(this, arguments);
  };
  // What the page looks like, so that a blank window can be told from a slow or a broken one.
  const errors = [];
  window.addEventListener('error', e => { errors.push(String(e.message || e)); });
  window.addEventListener('unhandledrejection', e => { errors.push('promise: ' + String((e.reason && e.reason.message) || e.reason)); });
  setInterval(() => {
    const body = document.body ? document.body.innerText.length : -1;
    const text = location.href.slice(0, 80) + ' | ' + document.readyState + ' | text ' + body + ' | ' + (document.title || '').slice(0, 40) + (errors.length ? ' | errors ' + errors.length + ': ' + errors[errors.length - 1].slice(0, 100) : '');
    post({ type: 'info', text });
  }, 2000);
  setInterval(() => {
    const seen = {};
    document.querySelectorAll('a[href*="/playlist/"]').forEach(a => {
      const m = /\/playlist\/([A-Za-z0-9]+)/.exec(a.getAttribute('href') || '');
      if (!m || !m[1].startsWith('__PREFIX__')) return;
      const name = (a.getAttribute('aria-label') || a.getAttribute('title') || a.textContent || '').trim();
      if (!seen[m[1]]) seen[m[1]] = name;
    });
    const lists = Object.keys(seen).map(id => ({ id, name: seen[id] }));
    if (lists.length) post({ type: 'library', lists });
  }, 4000);
})();"#;

/// The script with the id prefix put in.
pub fn script() -> String {
    SCRIPT.replace("__PREFIX__", MADE_PREFIX)
}

/// What the script reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SiteMsg {
    /// A bearer token the page sent, and the host it sent it to.
    Token { token: String, host: String },
    Library(Vec<Entry>),
    /// A line about the page: its address, state and the last error it had.
    Info(String),
}

/// A playlist of Spotify's own.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Entry {
    pub id: String,
    #[serde(default)]
    pub name: String,
}

#[derive(Deserialize)]
struct Raw {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    token: Option<String>,
    #[serde(default)]
    host: Option<String>,
    #[serde(default)]
    lists: Vec<Entry>,
    #[serde(default)]
    text: Option<String>,
}

/// Reads one message of the script. Anything else is ignored.
pub fn parse(body: &str) -> Option<SiteMsg> {
    let raw: Raw = serde_json::from_str(body).ok()?;
    match raw.kind.as_str() {
        "token" => raw
            .token
            .filter(|t| t.len() > 20 && !t.contains(char::is_whitespace))
            .map(|token| SiteMsg::Token { token, host: raw.host.unwrap_or_default().chars().take(60).collect() }),
        "library" => {
            let lists: Vec<Entry> = raw
                .lists
                .into_iter()
                .filter(|e| e.id.starts_with(MADE_PREFIX) && e.id.chars().all(|c| c.is_ascii_alphanumeric()))
                .collect();
            (!lists.is_empty()).then_some(SiteMsg::Library(lists))
        }
        "info" => raw.text.map(|t| SiteMsg::Info(t.chars().take(300).collect())),
        _ => None,
    }
}

/// A client that reads with the token of the web player. It cannot refresh the token: the
/// page sends a fresh one now and then and the window builds a new client from it.
pub fn site_client(token: &str) -> Client {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let session = Session {
        client_id: "web-player".into(),
        redirect_uri: String::new(),
        token: Token { access_token: token.to_owned(), refresh_token: None, expires_at: now + 3000, scope: String::new() },
    };
    Client::new(session, None)
}

/// The first of the tokens the page used that an account stands behind. The page sends more
/// than one (also one of a visitor who is not logged in, and ones for its own servers), so
/// each is tried with `/me`. `candidates` are (host, token), the newest first. When none
/// works the error says what each of them got.
pub async fn working_client(candidates: &[(String, String)]) -> std::result::Result<Client, String> {
    working_client_at(candidates, crate::client::API_BASE).await
}

/// [`working_client`] against another API address, for tests.
pub async fn working_client_at(candidates: &[(String, String)], api_base: &str) -> std::result::Result<Client, String> {
    let mut notes = Vec::new();
    for (host, token) in candidates {
        let client = site_client(token).with_base_urls(api_base, format!("{api_base}/token"));
        match client.me().await {
            Ok(_) => return Ok(client),
            Err(Error::RateLimited(wait)) => notes.push(format!("{host}: rate limited, retry after {wait:?}")),
            Err(e) => notes.push(format!("{}: {}", if host.is_empty() { "?" } else { host }, e.to_string().chars().take(70).collect::<String>())),
        }
    }
    if candidates.is_empty() {
        return Err("the page has not sent a token yet".into());
    }
    Err(notes.join("; "))
}

/// Spotify's own playlists the account has in its library, from the API with the web token.
pub async fn made_for_you(client: &Client) -> Result<Found> {
    let mut found = Found::default();
    for page in 0..MAX_PAGES {
        let items = patiently(|| client.my_playlists(50, page * 50)).await?;
        let last = items.items.len() < 50;
        found.total += items.items.len();
        found.lists.extend(items.items.into_iter().filter_map(made_by_spotify));
        if last {
            break;
        }
    }
    Ok(found)
}

/// What reading the library gave: the playlists of Spotify and how many playlists there were.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Found {
    pub lists: Vec<Entry>,
    pub total: usize,
}

fn made_by_spotify(p: Playlist) -> Option<Entry> {
    let owner_is_spotify = p.owner.as_ref().is_some_and(|o| o.id == "spotify");
    let id = p.id?;
    (owner_is_spotify || id.starts_with(MADE_PREFIX)).then_some(Entry { id, name: p.name })
}

/// The songs of a playlist, up to a limit.
pub async fn songs(client: &Client, id: &str) -> Result<Vec<Track>> {
    let mut out = Vec::new();
    let mut offset = 0;
    while offset < MAX_SONGS {
        let page = patiently(|| client.playlist_items(id, 100, offset)).await?;
        let got = page.items.len() as u32;
        out.extend(page.items.into_iter().filter_map(|i| i.item).filter(|t| t.uri.starts_with("spotify:track:")));
        if got < 100 {
            break;
        }
        offset += got;
    }
    Ok(out)
}

/// Joins the playlists the API listed and the ones the page showed. The API's names win, the
/// page fills in the rest; the order is the API's first. Which of them are wanted is up to
/// [`wanted`]; a list without a name is never wanted.
pub fn merge(api: Vec<Entry>, page: &[Entry]) -> Vec<Entry> {
    let mut out = api;
    for e in page {
        match out.iter_mut().find(|o| o.id == e.id) {
            Some(known) if known.name.trim().is_empty() => known.name = e.name.clone(),
            Some(_) => {}
            None => out.push(e.clone()),
        }
    }
    out
}

/// How often the copies are brought up to date.
pub const SYNC_EVERY: Duration = Duration::from_secs(3600);

/// The copies that are kept up to date: the id of a list of Spotify and the id of the
/// playlist of the user that mirrors it, and when the copies were last brought up to date.
#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Serialize, Deserialize)]
pub struct Sync {
    #[serde(default)]
    pub copies: BTreeMap<String, String>,
    /// Unix seconds of the last complete run.
    #[serde(default)]
    pub last: u64,
}

fn sync_file() -> Option<std::path::PathBuf> {
    crate::equalizer::config_dir().map(|d| d.join("spotify-site-copies.json"))
}

impl Sync {
    pub fn load() -> Self {
        sync_file().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn save(&self) {
        if cfg!(test) {
            return;
        }
        if let Some(path) = sync_file() {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Ok(text) = serde_json::to_string(self) {
                let _ = std::fs::write(path, text);
            }
        }
    }

    /// Whether the copies are due: the last run is an hour ago or more.
    pub fn due(&self, now_secs: u64) -> bool {
        now_secs >= self.last + SYNC_EVERY.as_secs()
    }
}

/// The name of the playlist that mirrors a list of Spotify.
pub fn mirror_name(name: &str) -> String {
    format!("{name} (Cr1TiFy)")
}

/// Puts the songs of one list of Spotify into its mirror, made the first time. A mirror the
/// user deleted is made again. Returns how many songs it holds now.
pub async fn mirror(site: &Client, own: &Client, entry: &Entry, sync: &mut Sync) -> Result<usize> {
    let uris: Vec<String> = songs(site, &entry.id).await?.into_iter().map(|t| t.uri).collect();
    if uris.is_empty() {
        return Err(Error::Auth(format!("Spotify gave no songs for {}", entry.name)));
    }
    if let Some(copy) = sync.copies.get(&entry.id).cloned() {
        match patiently(|| own.playlist_replace(&copy, &uris)).await {
            Ok(()) => return Ok(uris.len()),
            Err(Error::Api { status: 403 | 404, .. }) => {}
            Err(e) => return Err(e),
        }
    }
    let list = own.create_playlist(&mirror_name(&entry.name), false, Some("Kept up to date by Cr1TiFy from a playlist made by Spotify")).await?;
    let id = list.id.ok_or_else(|| Error::Auth("Spotify gave no id for the new playlist".into()))?;
    own.playlist_add(&id, &uris).await?;
    sync.copies.insert(entry.id.clone(), id);
    Ok(uris.len())
}

/// The name of the copy: the list's name and the day, so each week has its own.
pub fn copy_name(name: &str, day: u64) -> String {
    let (y, m, d) = crate::history::civil_from_days(day as i64);
    format!("{name} {y}-{m:02}-{d:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_messages_are_read_and_the_rest_is_ignored() {
        let token = "BQD".to_owned() + &"x".repeat(60);
        assert_eq!(
            parse(&format!(r#"{{"type":"token","token":"{token}","host":"api-partner.spotify.com"}}"#)),
            Some(SiteMsg::Token { token: token.clone(), host: "api-partner.spotify.com".into() })
        );
        assert_eq!(parse(&format!(r#"{{"type":"token","token":"{token}"}}"#)), Some(SiteMsg::Token { token, host: String::new() }));
        assert_eq!(parse(r#"{"type":"token","token":"short"}"#), None);
        assert_eq!(parse(r#"{"type":"token","token":"two words in here that make it long enough"}"#), None);
        assert_eq!(parse("not json"), None);
        assert_eq!(parse(r#"{"type":"other"}"#), None);
        assert_eq!(parse(r#"{"type":"info","text":"x | complete"}"#), Some(SiteMsg::Info("x | complete".into())));
        let lists = parse(r#"{"type":"library","lists":[{"id":"37i9dQZEVXcAbc","name":"Discover Weekly"},{"id":"abc123","name":"Mine"},{"id":"37i9dQZ/../x","name":"bad"}]}"#);
        assert_eq!(lists, Some(SiteMsg::Library(vec![Entry { id: "37i9dQZEVXcAbc".into(), name: "Discover Weekly".into() }])));
        assert_eq!(parse(r#"{"type":"library","lists":[]}"#), None);
    }

    #[test]
    fn the_script_carries_the_prefix_and_no_placeholder() {
        let s = script();
        assert!(s.contains(MADE_PREFIX) && !s.contains("__PREFIX__"));
    }

    #[test]
    fn api_and_page_lists_are_joined_once() {
        let e = |id: &str, name: &str| Entry { id: id.into(), name: name.into() };
        let api = vec![e("a", "Release Radar"), e("b", ""), e("r", "Metal Radio")];
        let page = [e("b", "Mixtape 1"), e("c", ""), e("d", "Dein Jahresrückblick")];
        let merged = merge(api, &page);
        assert_eq!(merged.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["a", "b", "r", "c", "d"]);
        assert_eq!(merged[1].name, "Mixtape 1");
        assert_eq!(merged.iter().filter(|e| wanted(&e.name)).count(), 3);
    }

    #[test]
    fn only_mixtapes_the_release_radar_and_year_reviews_are_wanted() {
        for name in ["Release Radar", "Mixtape 3", "Dein Jahresrückblick 2025", "Wrapped 2025"] {
            assert!(wanted(name), "{name}");
        }
        for name in ["Metal Radio", "Song Radio", "This Is Muse", "Chill Mix", "Your Top Songs 2025", "Deine Top-Songs 2025", "Discover Weekly", "On Repeat", ""] {
            assert!(!wanted(name), "{name}");
        }
    }

    #[test]
    fn the_copies_are_due_every_hour_and_survive_a_round_trip() {
        let mut sync = Sync::default();
        assert!(sync.due(5000));
        sync.last = 10_000;
        assert!(!sync.due(10_000 + 3599) && sync.due(10_000 + 3600));
        sync.copies.insert("37i9dQZ1".into(), "abc".into());
        let text = serde_json::to_string(&sync).unwrap();
        assert_eq!(serde_json::from_str::<Sync>(&text).unwrap(), sync);
        assert_eq!(serde_json::from_str::<Sync>("{}").unwrap(), Sync::default());
        assert_eq!(mirror_name("Mixtape 1"), "Mixtape 1 (Cr1TiFy)");
    }

    #[test]
    fn a_copy_is_named_after_the_day() {
        assert_eq!(copy_name("Discover Weekly", 20_790), "Discover Weekly 2026-12-03");
    }

    #[test]
    fn spotify_made_lists_are_told_by_owner_or_id_and_by_kind() {
        let list = |id: &str, owner: &str, name: &str| Playlist {
            id: Some(id.into()),
            name: name.into(),
            uri: String::new(),
            description: None,
            owner: Some(crate::models::PlaylistOwner { id: owner.into(), display_name: None }),
            tracks: None,
            images: Vec::new(),
        };
        assert!(made_by_spotify(list("x1", "spotify", "Release Radar")).is_some());
        assert!(made_by_spotify(list("37i9dQZF1abc", "someone", "Mixtape 2")).is_some());
        assert!(made_by_spotify(list("x1", "spotify", "Metal Radio")).is_some(), "told apart later, by name");
        assert!(made_by_spotify(list("x1", "someone", "Release Radar")).is_none());
    }

    #[tokio::test]
    async fn the_site_client_hands_out_the_page_token_and_cannot_refresh() {
        let client = site_client("abc");
        assert_eq!(client.token().await.unwrap(), "abc");
        assert!(client.store().is_none());
    }

    #[tokio::test]
    async fn a_short_rate_limit_is_waited_out_and_a_long_one_is_not() {
        let mut calls = 0;
        let got = patiently(|| {
            calls += 1;
            let c = calls;
            async move { if c < 3 { Err(Error::RateLimited(Duration::ZERO)) } else { Ok(c) } }
        })
        .await;
        assert_eq!(got.unwrap(), 3);
        let mut calls = 0;
        let got: Result<u32> = patiently(|| {
            calls += 1;
            async { Err(Error::RateLimited(Duration::from_secs(50_000))) }
        })
        .await;
        assert!(matches!(got, Err(Error::RateLimited(_))));
        assert_eq!(calls, 1);
    }
}
