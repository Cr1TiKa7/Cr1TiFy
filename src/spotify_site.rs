//! Spotify's own playlists (mixtapes, Release Radar, year reviews): since late 2024 the
//! official Web API does not hand their songs to apps. The web player of Spotify still shows
//! them, so the window can open `open.spotify.com` in a web view of its own, where the user
//! logs in as in any browser. The real web player runs unchanged. A small script reads, like a
//! browser extension would, what the page shows: the playlists of the library, and the songs of
//! a playlist from the answer the page itself got when it opened that playlist (more songs are
//! asked for with the same request the page made, from inside the page). Nothing leaves the
//! page except the list of song addresses; the songs are then copied into a playlist of the
//! user with the normal API client, and no token of the web player is ever read.
//!
//! This is not an official use: Spotify's terms do not allow it, so it is off until the user
//! switches it on. Nothing is decrypted, and the audio still comes from the player of the window.

use std::collections::BTreeMap;
use std::future::Future;
use std::time::Duration;

use serde::Deserialize;

use crate::client::Client;
use crate::error::{Error, Result};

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

/// The most songs of one playlist that are taken from the page.
const MAX_SONGS: usize = 1000;
/// How often a request is tried again after a rate limit, and the longest wait that is worth it.
const RETRIES: u32 = 3;
const MAX_WAIT: Duration = Duration::from_secs(60);

/// Runs a request and tries it again after a short rate limit.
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

/// Runs on every page of the view before the page's own scripts. It reports the playlists of
/// Spotify the library of the page shows, whether the page is logged in, a line about the page,
/// and, when the page opens a playlist, the songs of that playlist (see the module text).
pub const SCRIPT: &str = r#"(() => {
  if (window.__cr1tify) return;
  window.__cr1tify = true;
  const post = o => { try { window.ipc.postMessage(JSON.stringify(o)); } catch (e) {} };
  const realFetch = window.fetch;
  const pageId = () => { const m = /\/playlist\/([A-Za-z0-9]+)/.exec(location.pathname); return m ? m[1] : ''; };
  const walk = (v, f) => {
    if (Array.isArray(v)) { v.forEach(x => walk(x, f)); return; }
    if (v && typeof v === 'object') { for (const k in v) { f(k, v[k]); walk(v[k], f); } }
  };
  // The song addresses of an answer, in order, and how many songs it says the playlist has.
  const read = json => {
    const uris = []; let total = 0;
    walk(json, (k, v) => {
      if (k === 'uri' && typeof v === 'string' && v.startsWith('spotify:track:') && !uris.includes(v)) uris.push(v);
      if (k === 'totalCount' && typeof v === 'number' && v > total) total = v;
    });
    return { uris, total };
  };
  const headerObject = h => {
    const o = {};
    if (!h) return o;
    if (typeof Headers !== 'undefined' && h instanceof Headers) h.forEach((v, k) => { o[k] = v; });
    else if (Array.isArray(h)) h.forEach(p => { o[p[0]] = p[1]; });
    else Object.assign(o, h);
    return o;
  };
  // The request the page made for the playlist it shows, if this is one: what is needed to ask
  // again for the next songs.
  const describe = (input, init) => {
    const isReq = typeof Request !== 'undefined' && input instanceof Request;
    const url = isReq ? input.url : String(input);
    if (!/pathfinder/.test(url)) return null;
    const method = String((init && init.method) || (isReq && input.method) || 'GET').toUpperCase();
    const headers = headerObject((init && init.headers) || (isReq && input.headers));
    const body = (init && init.body !== undefined) ? Promise.resolve(init.body)
      : (isReq && method !== 'GET' ? input.clone().text() : Promise.resolve(null));
    return body.then(b => {
      let parsed = null, variables = null;
      try {
        if (method === 'GET') variables = JSON.parse(new URL(url, location.href).searchParams.get('variables'));
        else if (typeof b === 'string') { parsed = JSON.parse(b); variables = parsed.variables; }
      } catch (e) {}
      const id = pageId();
      const op = (parsed && parsed.operationName) || '?';
      if (!id || !variables || variables.uri !== 'spotify:playlist:' + id) {
        if (unmatched.length < 8) unmatched.push(op + '[' + Object.keys(variables || {}).join(',') + ']');
        return null;
      }
      return { id, op, url, method, headers, parsed, variables };
    });
  };
  const issue = async (t, over) => {
    const vars = Object.assign({}, t.variables);
    ['offset', 'limit'].forEach(k => { if (k in vars && over[k] !== undefined) vars[k] = over[k]; });
    let url = t.url;
    const o = { method: t.method, headers: t.headers };
    if (t.method === 'GET') { const u = new URL(url, location.href); u.searchParams.set('variables', JSON.stringify(vars)); url = u.toString(); }
    else o.body = JSON.stringify(Object.assign({}, t.parsed, { variables: vars }));
    const r = await realFetch.call(window, url, o);
    if (!r.ok) throw new Error('HTTP ' + r.status);
    return r.json();
  };
  const done = {}, started = {};
  const unmatched = [];
  let lastError = '';
  // How the addresses in an answer start (spotify:track, spotify:album, ...), for a report.
  const kinds = json => {
    const n = {};
    walk(json, (k, v) => { if (k === 'uri' && typeof v === 'string') { const p = v.split(':').slice(0, 2).join(':'); n[p] = (n[p] || 0) + 1; } });
    return Object.keys(n).map(k => k + 'x' + n[k]).join(' ');
  };
  const answered = async (t, json) => {
    if (done[t.id]) return;
    const first = read(json);
    // The page asks for more than the songs (details, recommendations): wait for the one with songs.
    if (!first.uris.length) { lastError = t.op + ' had no songs: ' + (kinds(json) || 'no uri'); return; }
    done[t.id] = true;
    const uris = first.uris.slice();
    let total = first.total, error = '';
    try {
      let offset = uris.length;
      for (let n = 0; n < 12 && offset < total && 'offset' in t.variables; n++) {
        const next = read(await issue(t, { offset, limit: 100 }));
        const before = uris.length;
        next.uris.forEach(u => { if (!uris.includes(u)) uris.push(u); });
        if (uris.length === before) break;
        offset += next.uris.length;
        total = Math.max(total, next.total);
      }
    } catch (e) { error = String((e && e.message) || e); }
    post({ type: 'songs', id: t.id, uris, total, error });
  };
  window.fetch = function (input, init) {
    let watched = null;
    try { watched = describe(input, init); } catch (e) {}
    const out = realFetch.apply(this, arguments);
    if (watched) {
      // Copied at once, before the page reads the answer itself.
      const copy = out.then(r => ({ ok: r.ok, status: r.status, copy: r.ok ? r.clone() : null }), () => null);
      Promise.all([watched, copy]).then(([t, c]) => {
        if (!t) return;
        if (!started[t.id]) {
          started[t.id] = true;
          setTimeout(() => { if (!done[t.id]) { done[t.id] = true; post({ type: 'songs', id: t.id, uris: [], total: 0, error: (lastError || 'no answer') + ' | other: ' + unmatched.join(' ') }); } }, 25000);
        }
        if (!c) { lastError = 'the request failed'; return; }
        if (!c.ok) { lastError = 'HTTP ' + c.status; return; }
        c.copy.json().then(j => answered(t, j)).catch(e => { lastError = String((e && e.message) || e); });
      }).catch(() => {});
    }
    return out;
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
    // Only said when the page leaves no doubt (while it loads it shows neither).
    if (document.querySelector('[data-testid="user-widget-link"]')) post({ type: 'session', in: true });
    else if (document.querySelector('[data-testid="login-button"]')) post({ type: 'session', in: false });
    else if (lists.length) post({ type: 'session', in: true });
    if (lists.length) post({ type: 'library', lists });
  }, 3000);
})();"#;

/// The script with the id prefix put in.
pub fn script() -> String {
    SCRIPT.replace("__PREFIX__", MADE_PREFIX)
}

/// What the script reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SiteMsg {
    Library(Vec<Entry>),
    /// Whether the page is logged in.
    Session(bool),
    /// A line about the page: its address, state and the last error it had.
    Info(String),
    /// The songs of the playlist the page opened (`error` says why there are none or too few).
    Songs { id: String, uris: Vec<String>, total: u64, error: String },
}

/// A playlist of Spotify's own.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, Deserialize)]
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
    lists: Vec<Entry>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default, rename = "in")]
    logged_in: bool,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    uris: Vec<String>,
    #[serde(default)]
    total: u64,
    #[serde(default)]
    error: Option<String>,
}

fn plain_id(id: &str) -> bool {
    !id.is_empty() && id.len() < 40 && id.chars().all(|c| c.is_ascii_alphanumeric())
}

/// Reads one message of the script. Anything else is ignored.
pub fn parse(body: &str) -> Option<SiteMsg> {
    let raw: Raw = serde_json::from_str(body).ok()?;
    match raw.kind.as_str() {
        "library" => {
            let lists: Vec<Entry> = raw.lists.into_iter().filter(|e| e.id.starts_with(MADE_PREFIX) && plain_id(&e.id)).collect();
            (!lists.is_empty()).then_some(SiteMsg::Library(lists))
        }
        "session" => Some(SiteMsg::Session(raw.logged_in)),
        "info" => raw.text.map(|t| SiteMsg::Info(t.chars().take(300).collect())),
        "songs" => {
            let id = raw.id.filter(|id| plain_id(id))?;
            let uris: Vec<String> = raw
                .uris
                .into_iter()
                .filter(|u| u.strip_prefix("spotify:track:").is_some_and(plain_id))
                .take(MAX_SONGS)
                .collect();
            Some(SiteMsg::Songs { id, uris, total: raw.total, error: raw.error.unwrap_or_default().chars().take(400).collect() })
        }
        _ => None,
    }
}

/// How often the copies are brought up to date.
pub const SYNC_EVERY: Duration = Duration::from_secs(3600);

/// The copies that are kept up to date: the id of a list of Spotify and the id of the
/// playlist of the user that mirrors it, the lists that are wanted (as the library of the page
/// showed them last) and when the copies were last brought up to date.
#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Serialize, Deserialize)]
pub struct Sync {
    #[serde(default)]
    pub copies: BTreeMap<String, String>,
    #[serde(default)]
    pub known: Vec<Entry>,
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

    /// Takes the wanted lists of what the library of the page showed. Returns whether that
    /// changed what is known. Nothing is forgotten: the library of the page only draws the
    /// rows that are in view, so a list that is not shown now may still be there.
    pub fn learn(&mut self, shown: &[Entry]) -> bool {
        let mut changed = false;
        for e in shown.iter().filter(|e| wanted(&e.name)) {
            match self.known.iter_mut().find(|k| k.id == e.id) {
                Some(k) if k.name == e.name => {}
                Some(k) => {
                    k.name = e.name.clone();
                    changed = true;
                }
                None => {
                    self.known.push(e.clone());
                    changed = true;
                }
            }
        }
        changed
    }
}

/// The name of the playlist that mirrors a list of Spotify.
pub fn mirror_name(name: &str) -> String {
    format!("{name} (Cr1TiFy)")
}

/// What a mirror came to: the id of the playlist and whether it was made just now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mirrored {
    pub id: String,
    pub created: bool,
}

/// Puts the songs of one list of Spotify into its mirror, `copy` being the one made earlier.
/// A mirror the user deleted is made again.
pub async fn mirror(own: &Client, name: &str, uris: &[String], copy: Option<&str>) -> Result<Mirrored> {
    if uris.is_empty() {
        return Err(Error::Auth(format!("Spotify gave no songs for {name}")));
    }
    if let Some(copy) = copy {
        match patiently(|| own.playlist_replace(copy, uris)).await {
            Ok(()) => return Ok(Mirrored { id: copy.to_owned(), created: false }),
            Err(Error::Api { status: 403 | 404, .. }) => {}
            Err(e) => return Err(e),
        }
    }
    let id = new_playlist(own, &mirror_name(name), "Kept up to date by Cr1TiFy from a playlist made by Spotify", uris).await?;
    Ok(Mirrored { id, created: true })
}

/// Makes a private playlist of the user with the songs (a copy of a day, not kept up to date).
pub async fn save_copy(own: &Client, name: &str, uris: &[String]) -> Result<String> {
    if uris.is_empty() {
        return Err(Error::Auth(format!("Spotify gave no songs for {name}")));
    }
    new_playlist(own, name, "A copy of a playlist made by Spotify, saved by Cr1TiFy", uris).await
}

async fn new_playlist(own: &Client, name: &str, description: &str, uris: &[String]) -> Result<String> {
    let list = own.create_playlist(name, false, Some(description)).await?;
    let id = list.id.ok_or_else(|| Error::Auth("Spotify gave no id for the new playlist".into()))?;
    patiently(|| own.playlist_add(&id, uris)).await?;
    Ok(id)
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
        assert_eq!(parse("not json"), None);
        assert_eq!(parse(r#"{"type":"other"}"#), None);
        assert_eq!(parse(r#"{"type":"token","token":"BQDxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx"}"#), None, "the token of the page is not read at all");
        assert_eq!(parse(r#"{"type":"info","text":"x | complete"}"#), Some(SiteMsg::Info("x | complete".into())));
        assert_eq!(parse(r#"{"type":"session","in":true}"#), Some(SiteMsg::Session(true)));
        assert_eq!(parse(r#"{"type":"session","in":false}"#), Some(SiteMsg::Session(false)));
        let lists = parse(r#"{"type":"library","lists":[{"id":"37i9dQZEVXcAbc","name":"Discover Weekly"},{"id":"abc123","name":"Mine"},{"id":"37i9dQZ/../x","name":"bad"}]}"#);
        assert_eq!(lists, Some(SiteMsg::Library(vec![Entry { id: "37i9dQZEVXcAbc".into(), name: "Discover Weekly".into() }])));
        assert_eq!(parse(r#"{"type":"library","lists":[]}"#), None);
    }

    #[test]
    fn the_songs_of_a_playlist_are_taken_as_track_addresses_only() {
        let msg = parse(r#"{"type":"songs","id":"37i9dQZF1E","uris":["spotify:track:a1","spotify:episode:b2","spotify:track:../x","spotify:track:c3"],"total":3,"error":""}"#);
        assert_eq!(msg, Some(SiteMsg::Songs { id: "37i9dQZF1E".into(), uris: vec!["spotify:track:a1".into(), "spotify:track:c3".into()], total: 3, error: String::new() }));
        let err = parse(r#"{"type":"songs","id":"abc","uris":[],"total":0,"error":"HTTP 401"}"#);
        assert_eq!(err, Some(SiteMsg::Songs { id: "abc".into(), uris: Vec::new(), total: 0, error: "HTTP 401".into() }));
        assert_eq!(parse(r#"{"type":"songs","id":"a/b","uris":[]}"#), None);
        assert_eq!(parse(r#"{"type":"songs","uris":[]}"#), None);
    }

    #[test]
    fn the_script_carries_the_prefix_and_no_placeholder_and_never_reads_a_token() {
        let s = script();
        assert!(s.contains(MADE_PREFIX) && !s.contains("__PREFIX__"));
        assert!(!s.to_lowercase().contains("bearer"), "the token of the page stays in the page");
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
        sync.known.push(Entry { id: "37i9dQZ1".into(), name: "Mixtape 1".into() });
        let text = serde_json::to_string(&sync).unwrap();
        assert_eq!(serde_json::from_str::<Sync>(&text).unwrap(), sync);
        assert_eq!(serde_json::from_str::<Sync>("{}").unwrap(), Sync::default());
        assert_eq!(mirror_name("Mixtape 1"), "Mixtape 1 (Cr1TiFy)");
    }

    #[test]
    fn the_wanted_lists_are_learned_from_the_library_and_never_forgotten() {
        let e = |id: &str, name: &str| Entry { id: id.into(), name: name.into() };
        let mut sync = Sync::default();
        let shown = [e("a", "Release Radar"), e("r", "Metal Radio"), e("b", "Dein Mixtape 1"), e("c", "")];
        assert!(sync.learn(&shown));
        assert_eq!(sync.known, vec![e("a", "Release Radar"), e("b", "Dein Mixtape 1")]);
        assert!(!sync.learn(&shown), "the same again changes nothing");
        assert!(!sync.learn(&[e("r", "Metal Radio")]), "nothing wanted shown: nothing changes");
        assert!(sync.learn(&[e("b", "Dein Mixtape 1 neu"), e("d", "Dein Mixtape 2")]));
        assert_eq!(sync.known, vec![e("a", "Release Radar"), e("b", "Dein Mixtape 1 neu"), e("d", "Dein Mixtape 2")]);
    }

    #[test]
    fn a_copy_is_named_after_the_day() {
        assert_eq!(copy_name("Discover Weekly", 20_790), "Discover Weekly 2026-12-03");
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
