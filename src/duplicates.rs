//! Finds songs that are in a playlist more than once and removes the extra copies.
//!
//! Two kinds are told apart. The same track twice (same URI) is an exact copy and is removed
//! on request. The same song from different releases (a single, the album, a remaster) is only
//! reported as similar, because which one to keep is a matter of taste.
//!
//! The web API removes a track by URI, which takes out every copy of it. So an exact copy is
//! removed by taking all of its entries out and putting one back where the first one was.

use std::collections::HashMap;

use crate::client::Client;
use crate::error::Result;
use crate::models::{Track, parse_spotify_id};

const PAGE: u32 = 50;

/// One track that appears more than once under the same URI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exact {
    pub uri: String,
    pub name: String,
    pub artists: String,
    /// 0-based places in the playlist, in order. At least two.
    pub positions: Vec<usize>,
}

/// One song that appears under different URIs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Similar {
    pub name: String,
    pub artists: String,
    /// The albums the copies are from, in playlist order.
    pub albums: Vec<String>,
    pub positions: Vec<usize>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    pub exact: Vec<Exact>,
    pub similar: Vec<Similar>,
    /// How many entries the playlist has.
    pub entries: usize,
}

impl Report {
    /// How many entries removing the extra copies takes away.
    pub fn extra_copies(&self) -> usize {
        self.exact.iter().map(|e| e.positions.len() - 1).sum()
    }

    pub fn is_clean(&self) -> bool {
        self.exact.is_empty() && self.similar.is_empty()
    }
}

/// Lower case, without anything in brackets or after a dash, so that "Song - Remastered 2011"
/// and "Song (Live)" are told apart from nothing but the title. Spaces are squeezed.
fn simple_title(name: &str) -> String {
    let mut out = String::new();
    let mut depth = 0u32;
    for c in name.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            _ if depth > 0 => {}
            _ => out.extend(c.to_lowercase()),
        }
    }
    let head = out.split(" - ").next().unwrap_or("");
    head.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Searches the entries of a playlist, in order. `None` marks an entry that has no track
/// (removed from Spotify), it only takes up its place. Local files have no usable URI and
/// are left out.
pub fn find(items: &[Option<Track>]) -> Report {
    let mut by_uri: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut by_song: HashMap<(String, String), Vec<usize>> = HashMap::new();
    for (pos, track) in items.iter().enumerate() {
        let Some(track) = track else { continue };
        if track.uri.is_empty() || track.uri.starts_with("spotify:local:") {
            continue;
        }
        by_uri.entry(track.uri.as_str()).or_default().push(pos);
        let first_artist = track.artists.first().map(|a| a.name.to_lowercase()).unwrap_or_default();
        by_song.entry((simple_title(&track.name), first_artist)).or_default().push(pos);
    }

    let track_at = |pos: usize| items[pos].as_ref().expect("positions come from tracks");
    let mut exact: Vec<Exact> = by_uri
        .into_iter()
        .filter(|(_, positions)| positions.len() > 1)
        .map(|(uri, positions)| {
            let t = track_at(positions[0]);
            Exact { uri: uri.to_owned(), name: t.name.clone(), artists: t.artist_names(), positions }
        })
        .collect();
    exact.sort_by_key(|e| e.positions[0]);

    // A song counts as similar when it has two or more different URIs.
    let mut similar: Vec<Similar> = by_song
        .into_values()
        .filter(|positions| {
            let first = &track_at(positions[0]).uri;
            positions.iter().any(|&p| &track_at(p).uri != first)
        })
        .map(|positions| {
            let t = track_at(positions[0]);
            let albums = positions
                .iter()
                .map(|&p| track_at(p).album.as_ref().map(|a| a.name.clone()).unwrap_or_default())
                .collect();
            Similar { name: t.name.clone(), artists: t.artist_names(), albums, positions }
        })
        .collect();
    similar.sort_by_key(|s| s.positions[0]);

    Report { exact, similar, entries: items.len() }
}

/// The URIs to take out and, for each one, the 0-based place its single copy gets afterwards.
/// The places are in ascending order, so putting them back one after the other works: when a
/// copy is inserted, everything before it is already where it belongs.
pub fn restore_plan(report: &Report) -> Vec<(String, usize)> {
    let mut dropped: Vec<usize> = report.exact.iter().flat_map(|e| e.positions[1..].iter().copied()).collect();
    dropped.sort_unstable();
    let mut plan: Vec<(String, usize)> = report
        .exact
        .iter()
        .map(|e| {
            let first = e.positions[0];
            let before = dropped.partition_point(|&d| d < first);
            (e.uri.clone(), first - before)
        })
        .collect();
    plan.sort_by_key(|(_, at)| *at);
    plan
}

/// Reads the whole playlist and looks for duplicates.
pub async fn scan(client: &Client, playlist_id: &str) -> Result<Report> {
    let mut items: Vec<Option<Track>> = Vec::new();
    loop {
        let page = client.playlist_items(playlist_id, PAGE, items.len() as u32).await?;
        let more = page.next.is_some() && !page.items.is_empty();
        items.extend(page.items.into_iter().map(|i| i.item));
        if !more {
            return Ok(find(&items));
        }
    }
}

/// Removes the extra copies of the exact duplicates in `report`, which must be a fresh
/// [`scan`] of the same playlist. Returns how many entries were taken out.
pub async fn remove_extra_copies(client: &Client, playlist_id: &str, report: &Report) -> Result<usize> {
    let plan = restore_plan(report);
    if plan.is_empty() {
        return Ok(0);
    }
    let uris: Vec<String> = plan.iter().map(|(u, _)| u.clone()).collect();
    client.playlist_remove(playlist_id, &uris).await?;
    for (uri, at) in &plan {
        // One retry, a copy lost here would be gone from the playlist.
        if client.playlist_add_at(playlist_id, uri, *at).await.is_err() {
            client.playlist_add_at(playlist_id, uri, *at).await?;
        }
    }
    Ok(report.extra_copies())
}

/// The playlist id of a playlist URI, as used by the API.
pub fn playlist_id(uri: &str) -> Option<String> {
    parse_spotify_id(uri, "playlist")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{Album, Artist};

    fn track(uri: &str, name: &str, artist: &str, album: &str) -> Option<Track> {
        Some(Track {
            id: None,
            name: name.into(),
            uri: uri.into(),
            duration_ms: 1000,
            explicit: false,
            artists: vec![Artist { id: None, name: artist.into(), uri: String::new(), images: Vec::new(), genres: Vec::new() }],
            album: Some(Album {
                id: None,
                name: album.into(),
                uri: String::new(),
                artists: Vec::new(),
                images: Vec::new(),
                release_date: None,
                total_tracks: None,
                album_type: None,
            }),
            popularity: None,
        })
    }

    #[test]
    fn finds_exact_copies_in_order() {
        let items = vec![
            track("t:a", "A", "x", "al"),
            track("t:b", "B", "x", "al"),
            track("t:a", "A", "x", "al"),
            track("t:b", "B", "x", "al"),
            track("t:b", "B", "x", "al"),
            track("t:c", "C", "x", "al"),
        ];
        let report = find(&items);
        assert_eq!(report.exact.len(), 2);
        assert_eq!(report.exact[0].uri, "t:a");
        assert_eq!(report.exact[0].positions, vec![0, 2]);
        assert_eq!(report.exact[1].positions, vec![1, 3, 4]);
        assert_eq!(report.extra_copies(), 3);
        assert!(report.similar.is_empty(), "the same URI is not merely similar");
        assert_eq!(report.entries, 6);
    }

    #[test]
    fn different_releases_of_a_song_are_similar() {
        let items = vec![
            track("t:1", "Song - Remastered 2011", "Band", "Album"),
            track("t:2", "Other", "Band", "Album"),
            track("t:3", "Song", "Band", "Greatest Hits"),
            track("t:4", "Song (Live)", "Another Band", "Live"),
        ];
        let report = find(&items);
        assert!(report.exact.is_empty());
        assert_eq!(report.similar.len(), 1);
        let s = &report.similar[0];
        assert_eq!(s.positions, vec![0, 2]);
        assert_eq!(s.albums, vec!["Album".to_string(), "Greatest Hits".to_string()]);
    }

    #[test]
    fn gaps_and_local_files_are_ignored_but_count_as_places() {
        let items = vec![
            track("t:a", "A", "x", "al"),
            None,
            track("spotify:local:x:y:z:1", "L", "x", "al"),
            track("spotify:local:x:y:z:1", "L", "x", "al"),
            track("t:a", "A", "x", "al"),
        ];
        let report = find(&items);
        assert_eq!(report.exact.len(), 1);
        assert_eq!(report.exact[0].positions, vec![0, 4]);
        assert_eq!(report.entries, 5);
    }

    #[test]
    fn a_clean_playlist_reports_nothing() {
        let report = find(&[track("t:a", "A", "x", "al"), track("t:b", "B", "x", "al")]);
        assert!(report.is_clean());
        assert!(restore_plan(&report).is_empty());
    }

    /// Plays the plan on a list the way the API does and compares with the wanted result.
    fn apply(items: &[Option<Track>]) -> Vec<String> {
        let report = find(items);
        let removed: Vec<&str> = report.exact.iter().map(|e| e.uri.as_str()).collect();
        let mut list: Vec<String> = items
            .iter()
            .enumerate()
            .map(|(i, t)| t.as_ref().map(|t| t.uri.clone()).unwrap_or(format!("gap{i}")))
            .filter(|u| !removed.contains(&u.as_str()))
            .collect();
        for (uri, at) in restore_plan(&report) {
            list.insert(at, uri);
        }
        list
    }

    #[test]
    fn the_plan_keeps_the_first_copy_in_place() {
        let items = vec![
            track("t:a", "A", "x", "al"),
            track("t:b", "B", "x", "al"),
            track("t:a", "A", "x", "al"),
            track("t:c", "C", "x", "al"),
            track("t:b", "B", "x", "al"),
            track("t:d", "D", "x", "al"),
            track("t:a", "A", "x", "al"),
        ];
        assert_eq!(apply(&items), ["t:a", "t:b", "t:c", "t:d"]);
    }

    #[test]
    fn the_plan_keeps_gaps_where_they_are() {
        let items = vec![
            track("t:z", "Z", "x", "al"),
            track("t:a", "A", "x", "al"),
            None,
            track("t:a", "A", "x", "al"),
            track("t:y", "Y", "x", "al"),
        ];
        assert_eq!(apply(&items), ["t:z", "t:a", "gap2", "t:y"]);
    }

    #[test]
    fn titles_lose_brackets_and_suffixes() {
        assert_eq!(simple_title("Song (feat. X) - 2011 Remaster"), "song");
        assert_eq!(simple_title("  Two   Words [Live] "), "two words");
        assert_eq!(simple_title("A - B - C"), "a");
    }
}
