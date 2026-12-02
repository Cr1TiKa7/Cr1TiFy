//! Song lyrics, synchronized to the playback like in the Spotify app.
//!
//! Spotify's own lyrics come from a private API that third party apps may not use, so the
//! lyrics are fetched from LRCLIB (<https://lrclib.net>), a free open lyrics database that
//! needs no account. It is asked for the track name, artist, album and length of the song,
//! and only when the lyrics view is opened. The answer carries the lyrics in the LRC format
//! (`[01:23.45] text`), one timestamp per line, which [`parse_lrc`] turns into [`Line`]s.

use std::time::Duration;

use serde::Deserialize;

use crate::error::{Error, Result};

pub const DEFAULT_BASE_URL: &str = "https://lrclib.net";
/// A line counts as current slightly before its timestamp, so the eye is not late.
const LEAD_MS: u64 = 250;

/// One line of lyrics. `time_ms` is `None` when the lyrics are not synchronized.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub time_ms: Option<u64>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Lyrics {
    pub lines: Vec<Line>,
    /// Every line has a timestamp.
    pub synced: bool,
    pub instrumental: bool,
}

impl Lyrics {
    /// The index of the line that is sung at `pos_ms`, `None` before the first one or when the
    /// lyrics are not synchronized.
    pub fn active_line(&self, pos_ms: u64) -> Option<usize> {
        if !self.synced {
            return None;
        }
        let at = pos_ms + LEAD_MS;
        self.lines.partition_point(|l| l.time_ms.is_some_and(|t| t <= at)).checked_sub(1)
    }
}

/// Parses `mm:ss`, `mm:ss.x`, `mm:ss.xx` or `mm:ss.xxx` into milliseconds.
fn parse_timestamp(tag: &str) -> Option<u64> {
    let (minutes, rest) = tag.split_once(':')?;
    let (seconds, fraction) = match rest.split_once(['.', ':']) {
        Some((s, f)) => (s, Some(f)),
        None => (rest, None),
    };
    let minutes: u64 = minutes.trim().parse().ok()?;
    let seconds: u64 = seconds.trim().parse().ok()?;
    let millis = match fraction {
        None => 0,
        Some(f) => {
            let f = f.trim();
            if f.is_empty() || f.len() > 3 || !f.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            // "5" is half a second, "05" is 50 ms, "050" is 50 ms.
            f.parse::<u64>().ok()? * 10u64.pow(3 - f.len() as u32)
        }
    };
    Some(minutes * 60_000 + seconds * 1000 + millis)
}

/// Parses LRC text. Lines may carry several timestamps (a repeated chorus); tags such as
/// `[ar:Artist]` are skipped. The result is sorted by time.
pub fn parse_lrc(text: &str) -> Vec<Line> {
    let mut lines = Vec::new();
    for raw in text.lines() {
        let mut rest = raw.trim();
        let mut times = Vec::new();
        while let Some(inner) = rest.strip_prefix('[') {
            let Some(end) = inner.find(']') else { break };
            match parse_timestamp(&inner[..end]) {
                Some(ms) => times.push(ms),
                None => break,
            }
            rest = inner[end + 1..].trim_start();
        }
        for time in times {
            lines.push(Line { time_ms: Some(time), text: rest.trim().to_owned() });
        }
    }
    lines.sort_by_key(|l| l.time_ms);
    lines
}

fn plain_lines(text: &str) -> Vec<Line> {
    text.lines().map(|l| Line { time_ms: None, text: l.trim().to_owned() }).collect()
}

#[derive(Debug, Deserialize)]
struct Response {
    #[serde(default, rename = "syncedLyrics")]
    synced: Option<String>,
    #[serde(default, rename = "plainLyrics")]
    plain: Option<String>,
    #[serde(default)]
    instrumental: bool,
}

impl Response {
    fn into_lyrics(self) -> Option<Lyrics> {
        if let Some(text) = self.synced.as_deref().filter(|t| !t.trim().is_empty()) {
            let lines = parse_lrc(text);
            if !lines.is_empty() {
                return Some(Lyrics { lines, synced: true, instrumental: false });
            }
        }
        if let Some(text) = self.plain.as_deref().filter(|t| !t.trim().is_empty()) {
            return Some(Lyrics { lines: plain_lines(text), synced: false, instrumental: false });
        }
        self.instrumental.then(|| Lyrics { lines: Vec::new(), synced: false, instrumental: true })
    }
}

/// What to look up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    pub track: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: u64,
}

/// Asks LRCLIB at `base_url` for the lyrics. `Ok(None)` means there are none.
pub async fn fetch(base_url: &str, query: &Query) -> Result<Option<Lyrics>> {
    let http = reqwest::Client::builder()
        .user_agent(concat!("Cr1TiFy/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(10))
        .build()?;
    let response = http
        .get(format!("{}/api/get", base_url.trim_end_matches('/')))
        .query(&[
            ("track_name", query.track.as_str()),
            ("artist_name", query.artist.as_str()),
            ("album_name", query.album.as_str()),
            ("duration", &(query.duration_ms / 1000).to_string()),
        ])
        .send()
        .await?;
    let status = response.status();
    if status == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !status.is_success() {
        return Err(Error::Api { status: status.as_u16(), message: "lyrics service".into() });
    }
    Ok(response.json::<Response>().await?.into_lyrics())
}

#[cfg(test)]
mod tests {
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    use super::*;

    #[test]
    fn timestamps_in_all_common_forms() {
        assert_eq!(parse_timestamp("00:30.75"), Some(30_750));
        assert_eq!(parse_timestamp("01:03.760"), Some(63_760));
        assert_eq!(parse_timestamp("02:05"), Some(125_000));
        assert_eq!(parse_timestamp("00:01.5"), Some(1_500));
        assert_eq!(parse_timestamp("00:01:25"), Some(1_250));
        assert_eq!(parse_timestamp("ar:Daft Punk"), None);
        assert_eq!(parse_timestamp("00:xx"), None);
        assert_eq!(parse_timestamp("00:01.1234"), None);
    }

    #[test]
    fn lrc_lines_repeat_sort_and_skip_tags() {
        let lines = parse_lrc("[ar:Someone]\n[ti:Song]\n[00:10.00] second\n[00:05.50][00:20.00] chorus\n\n[00:12.00] \nno stamp\n");
        let got: Vec<(u64, &str)> = lines.iter().map(|l| (l.time_ms.unwrap(), l.text.as_str())).collect();
        assert_eq!(got, [(5_500, "chorus"), (10_000, "second"), (12_000, ""), (20_000, "chorus")]);
    }

    #[test]
    fn the_active_line_follows_the_position() {
        let lyrics = Lyrics { lines: parse_lrc("[00:10.00] a\n[00:20.00] b\n[00:30.00] c"), synced: true, instrumental: false };
        assert_eq!(lyrics.active_line(0), None);
        assert_eq!(lyrics.active_line(9_800), Some(0), "a little early counts");
        assert_eq!(lyrics.active_line(15_000), Some(0));
        assert_eq!(lyrics.active_line(20_000), Some(1));
        assert_eq!(lyrics.active_line(999_000), Some(2));
        let plain = Lyrics { lines: plain_lines("x\ny"), synced: false, instrumental: false };
        assert_eq!(plain.active_line(5_000), None);
    }

    #[test]
    fn responses_prefer_synced_then_plain_then_instrumental() {
        let r = |json: &str| serde_json::from_str::<Response>(json).unwrap().into_lyrics();
        let synced = r(r#"{"syncedLyrics":"[00:01.00] hi","plainLyrics":"hi"}"#).unwrap();
        assert!(synced.synced && synced.lines.len() == 1);
        let plain = r(r#"{"syncedLyrics":"","plainLyrics":"a\nb"}"#).unwrap();
        assert!(!plain.synced && plain.lines.len() == 2);
        // Synced text without a single valid timestamp falls back to the plain text.
        let broken = r(r#"{"syncedLyrics":"nothing","plainLyrics":"a"}"#).unwrap();
        assert!(!broken.synced);
        assert!(r(r#"{"instrumental":true}"#).unwrap().instrumental);
        assert_eq!(r(r#"{"syncedLyrics":null,"plainLyrics":null}"#), None);
    }

    /// A one-shot server that answers with `status` and `body` and reports the request line.
    async fn serve(status: &'static str, body: &'static str) -> (String, tokio::sync::oneshot::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (tx, rx) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 4096];
            let n = stream.read(&mut buf).await.unwrap();
            let request = String::from_utf8_lossy(&buf[..n]).to_string();
            let _ = tx.send(request.lines().next().unwrap_or("").to_owned());
            let reply = format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            stream.write_all(reply.as_bytes()).await.unwrap();
        });
        (url, rx)
    }

    fn query() -> Query {
        Query { track: "One More Time".into(), artist: "Daft Punk".into(), album: "Discovery".into(), duration_ms: 320_000 }
    }

    #[tokio::test]
    async fn fetch_asks_with_the_song_and_parses_the_answer() {
        let (url, request) = serve("200 OK", r#"{"syncedLyrics":"[00:30.75] One more time"}"#).await;
        let lyrics = fetch(&url, &query()).await.unwrap().unwrap();
        assert_eq!(lyrics.lines, [Line { time_ms: Some(30_750), text: "One more time".into() }]);
        let line = request.await.unwrap();
        assert!(line.starts_with("GET /api/get?"), "{line}");
        for part in ["track_name=One+More+Time", "artist_name=Daft+Punk", "album_name=Discovery", "duration=320"] {
            assert!(line.contains(part), "{part} missing in {line}");
        }
    }

    #[tokio::test]
    async fn a_missing_song_is_none_and_a_server_error_is_an_error() {
        let (url, _) = serve("404 Not Found", r#"{"code":404,"name":"TrackNotFound"}"#).await;
        assert_eq!(fetch(&url, &query()).await.unwrap(), None);
        let (url, _) = serve("500 Internal Server Error", "{}").await;
        assert!(matches!(fetch(&url, &query()).await, Err(Error::Api { status: 500, .. })));
    }
}
