//! Puts the songs of a playlist in order: by title, artist, album, release date or the day
//! they were added. The web API has no "sort", so the playlist is replaced by the same songs
//! in the new order. That cannot keep the "added on" dates, which start again at the day of
//! the sorting, and it cannot put local files back, so a playlist with those is left alone.
//! The old order is written to a file before anything is replaced.

use std::cmp::Ordering;

use crate::{
    client::Client,
    error::Result,
    models::{PlaylistItem, Track},
};

const PAGE: u32 = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortKey {
    Title,
    Artist,
    Album,
    Released,
    Added,
}

impl SortKey {
    pub const ALL: [SortKey; 5] = [SortKey::Title, SortKey::Artist, SortKey::Album, SortKey::Released, SortKey::Added];

    pub fn label(self) -> &'static str {
        match self {
            SortKey::Title => "Title",
            SortKey::Artist => "Artist",
            SortKey::Album => "Album",
            SortKey::Released => "Release date",
            SortKey::Added => "Date added",
        }
    }
}

/// What a sorting did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Applied {
    Sorted(usize),
    AlreadySorted,
    /// Why the playlist was not touched.
    Refused(String),
}

/// Lower case, without a leading "the ", so "The Band" sits under B.
fn fold(text: &str) -> String {
    let lower = text.trim().to_lowercase();
    lower.strip_prefix("the ").map(str::to_owned).unwrap_or(lower)
}

/// A release date as `YYYY-MM-DD`, so that "2020" and "2020-05-01" compare right.
fn padded(date: &str) -> String {
    let mut parts: Vec<&str> = date.split('-').collect();
    while parts.len() < 3 {
        parts.push("00");
    }
    parts.join("-")
}

fn artist_of(t: &Track) -> String {
    fold(t.artists.first().map_or("", |a| a.name.as_str()))
}

fn album_of(t: &Track) -> String {
    fold(t.album.as_ref().map_or("", |a| a.name.as_str()))
}

fn compare(a: &PlaylistItem, b: &PlaylistItem, key: SortKey) -> Ordering {
    let (ta, tb) = (a.item.as_ref().expect("checked"), b.item.as_ref().expect("checked"));
    let title = || fold(&ta.name).cmp(&fold(&tb.name));
    let artist = || artist_of(ta).cmp(&artist_of(tb));
    let album = || album_of(ta).cmp(&album_of(tb));
    match key {
        SortKey::Title => title().then_with(artist),
        SortKey::Artist => artist().then_with(album).then_with(title),
        SortKey::Album => album().then_with(artist).then_with(title),
        SortKey::Released => {
            let date = |t: &Track| padded(t.album.as_ref().and_then(|a| a.release_date.as_deref()).unwrap_or(""));
            date(ta).cmp(&date(tb)).then_with(artist).then_with(album).then_with(title)
        }
        SortKey::Added => a.added_at.cmp(&b.added_at),
    }
}

/// The URIs in the new order, or why the playlist cannot be sorted.
pub fn plan(items: &[PlaylistItem], key: SortKey, descending: bool) -> std::result::Result<Vec<String>, String> {
    if items.iter().any(|i| i.item.as_ref().is_none_or(|t| t.uri.is_empty() || t.uri.starts_with("spotify:local:"))) {
        return Err("The playlist has local files or songs that are not available, which cannot be put back after sorting.".into());
    }
    let mut sorted: Vec<&PlaylistItem> = items.iter().collect();
    // A stable sort: entries that compare equal keep the order they have.
    sorted.sort_by(|a, b| {
        let order = compare(a, b, key);
        if descending { order.reverse() } else { order }
    });
    Ok(sorted.into_iter().filter_map(|i| i.item.as_ref().map(|t| t.uri.clone())).collect())
}

/// Reads the playlist, sorts it and replaces it. Returns what happened.
pub async fn apply(client: &Client, playlist_id: &str, key: SortKey, descending: bool) -> Result<Applied> {
    let mut items: Vec<PlaylistItem> = Vec::new();
    loop {
        let page = client.playlist_items(playlist_id, PAGE, items.len() as u32).await?;
        let more = page.next.is_some() && !page.items.is_empty();
        items.extend(page.items);
        if !more {
            break;
        }
    }
    let new = match plan(&items, key, descending) {
        Ok(new) => new,
        Err(why) => return Ok(Applied::Refused(why)),
    };
    let old: Vec<String> = items.iter().filter_map(|i| i.item.as_ref().map(|t| t.uri.clone())).collect();
    if new == old {
        return Ok(Applied::AlreadySorted);
    }
    backup(playlist_id, &old);
    client.playlist_replace(playlist_id, &new).await?;
    Ok(Applied::Sorted(new.len()))
}

/// Keeps the old order in the config folder, in case a replacement fails halfway.
fn backup(playlist_id: &str, uris: &[String]) {
    if cfg!(test) {
        return;
    }
    if let Some(dir) = crate::equalizer::config_dir() {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join(format!("playlist-backup-{playlist_id}.txt")), uris.join("\n"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{Album, Artist};

    fn item(uri: &str, name: &str, artist: &str, album: &str, released: &str, added: &str) -> PlaylistItem {
        PlaylistItem {
            added_at: Some(added.into()),
            item: Some(Track {
                id: None,
                name: name.into(),
                uri: uri.into(),
                duration_ms: 1000,
                explicit: false,
                artists: vec![Artist { id: None, name: artist.into(), uri: String::new(), genres: vec![], images: vec![] }],
                album: Some(Album {
                    id: None,
                    name: album.into(),
                    uri: String::new(),
                    artists: vec![],
                    release_date: Some(released.into()),
                    total_tracks: None,
                    album_type: None,
                    images: vec![],
                }),
                popularity: None,
            }),
        }
    }

    fn sample() -> Vec<PlaylistItem> {
        vec![
            item("spotify:track:1", "Zebra", "The Beta", "Second", "2020", "2026-01-03"),
            item("spotify:track:2", "apple", "alpha", "Third", "2020-05-01", "2026-01-01"),
            item("spotify:track:3", "Mango", "alpha", "First", "2019-12-31", "2026-01-02"),
        ]
    }

    fn uris(plan: Vec<String>) -> Vec<String> {
        plan.into_iter().map(|u| u.trim_start_matches("spotify:track:").to_owned()).collect()
    }

    #[test]
    fn every_key_sorts_as_named() {
        let items = sample();
        assert_eq!(uris(plan(&items, SortKey::Title, false).unwrap()), ["2", "3", "1"], "case is ignored");
        assert_eq!(uris(plan(&items, SortKey::Artist, false).unwrap()), ["3", "2", "1"], "alpha by album, 'The Beta' under B");
        assert_eq!(uris(plan(&items, SortKey::Album, false).unwrap()), ["3", "1", "2"]);
        assert_eq!(uris(plan(&items, SortKey::Released, false).unwrap()), ["3", "1", "2"], "2020 comes before 2020-05-01");
        assert_eq!(uris(plan(&items, SortKey::Added, false).unwrap()), ["2", "3", "1"]);
    }

    #[test]
    fn descending_reverses_the_order() {
        let items = sample();
        assert_eq!(uris(plan(&items, SortKey::Title, true).unwrap()), ["1", "3", "2"]);
    }

    #[test]
    fn local_files_and_missing_songs_refuse() {
        let mut items = sample();
        items.push(item("spotify:local:a:b:c:1", "Local", "x", "y", "2000", "2026-01-01"));
        assert!(plan(&items, SortKey::Title, false).is_err());
        let mut gone = sample();
        gone.push(PlaylistItem { added_at: None, item: None });
        assert!(plan(&gone, SortKey::Title, false).is_err());
    }

    #[test]
    fn equal_entries_keep_their_order() {
        let items = vec![
            item("spotify:track:a", "Same", "Band", "Album", "2020", "2026-01-01"),
            item("spotify:track:b", "Same", "Band", "Album", "2020", "2026-01-02"),
        ];
        assert_eq!(uris(plan(&items, SortKey::Title, false).unwrap()), ["a", "b"]);
    }
}
