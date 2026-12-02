//! "Rediscover": liked songs that have not been played for a long time. The history of the
//! window says what was heard lately. What the window never saw playing counts as not heard,
//! so the list is a guess that gets better the longer the history grows.
//!
//! The newest liked songs are in the mix source already. For older ones a few pages of the
//! liked songs are read at random places once a day and kept in `rediscover.json`.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::{history::Entry, mixes::Day, models::Track};

/// A song played within this many days is not new to the ears.
pub const QUIET_DAYS: u64 = 60;
/// How many songs the home row shows.
pub const LIMIT: usize = 20;
/// No artist fills the row.
const PER_ARTIST: usize = 2;
/// How many random pages of the liked songs are read, and how large a page is.
pub const PAGES: u32 = 2;
pub const PAGE: u32 = 50;

/// The start of every page to read, spread over the liked songs, a different set each day.
/// The newest `PAGE * 2` songs are left out, the mix source has them.
pub fn offsets(total: u32, day: u64) -> Vec<u32> {
    let skip = PAGE * 2;
    if total <= skip {
        return Vec::new();
    }
    let slots = (total - skip).div_ceil(PAGE);
    let mut rng = Day::of(day, 0x5EED_D15C);
    let mut slot_list: Vec<u32> = (0..slots).collect();
    let mut out = Vec::new();
    for _ in 0..PAGES.min(slots) {
        let at = ((rng.next() * slot_list.len() as f64) as usize).min(slot_list.len() - 1);
        out.push(skip + slot_list.swap_remove(at) * PAGE);
    }
    out.sort_unstable();
    out
}

/// The songs to offer: from `pool` (liked songs), without the ones heard in the last
/// [`QUIET_DAYS`] days, mixed differently each day, at most two songs of one artist.
pub fn pick(pool: &[Track], history: &[Entry], now_secs: u64, day: u64, limit: usize) -> Vec<Track> {
    let cutoff = now_secs.saturating_sub(QUIET_DAYS * 86_400);
    let heard: HashSet<&str> = history.iter().filter(|e| e.ts >= cutoff).map(|e| e.uri.as_str()).collect();
    let mut seen = HashSet::new();
    let mut candidates: Vec<&Track> = pool
        .iter()
        .filter(|t| t.uri.starts_with("spotify:track:") && !heard.contains(t.uri.as_str()) && seen.insert(t.uri.as_str()))
        .collect();
    // The pool comes in a fixed order, so sort first: the same day gives the same picks.
    candidates.sort_by(|a, b| a.uri.cmp(&b.uri));
    let mut rng = Day::of(day, 0xD15C_0FE2);
    for i in (1..candidates.len()).rev() {
        let j = ((rng.next() * (i + 1) as f64) as usize).min(i);
        candidates.swap(i, j);
    }
    let mut per_artist: HashMap<&str, usize> = HashMap::new();
    let mut out = Vec::new();
    for t in candidates {
        let artist = t.artists.first().map_or("", |a| a.name.as_str());
        let n = per_artist.entry(artist).or_default();
        if *n >= PER_ARTIST {
            continue;
        }
        *n += 1;
        out.push(t.clone());
        if out.len() >= limit {
            break;
        }
    }
    out
}

const CACHE_FILE: &str = "rediscover.json";

#[derive(Serialize, Deserialize)]
struct Cache {
    day: u64,
    tracks: Vec<Track>,
}

/// The older liked songs read by an earlier start and the day that was.
pub fn load_cache() -> Option<(u64, Vec<Track>)> {
    let cache: Cache = serde_json::from_slice(&std::fs::read(crate::equalizer::config_dir()?.join(CACHE_FILE)).ok()?).ok()?;
    Some((cache.day, cache.tracks))
}

pub fn save_cache(day: u64, tracks: &[Track]) {
    if cfg!(test) {
        return;
    }
    if let Some(dir) = crate::equalizer::config_dir()
        && let Ok(bytes) = serde_json::to_vec(&Cache { day, tracks: tracks.to_vec() })
    {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join(CACHE_FILE), bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::Artist;

    fn track(n: u32, artist: &str) -> Track {
        Track {
            id: Some(format!("t{n}")),
            name: format!("Song {n}"),
            uri: format!("spotify:track:t{n}"),
            duration_ms: 1000,
            explicit: false,
            artists: vec![Artist { id: None, name: artist.into(), uri: String::new(), genres: vec![], images: vec![] }],
            album: None,
            popularity: None,
        }
    }

    fn played(uri: &str, ts: u64) -> Entry {
        Entry { ts, uri: uri.into(), name: String::new(), artists: vec![], album: String::new(), duration_ms: 0, listened_ms: 1, image: None }
    }

    #[test]
    fn songs_heard_lately_are_left_out() {
        let pool: Vec<Track> = (0..10).map(|n| track(n, &format!("a{n}"))).collect();
        let now = 100 * 86_400;
        let history = vec![played("spotify:track:t0", now - 86_400), played("spotify:track:t1", now - 90 * 86_400)];
        let picked = pick(&pool, &history, now, 1, 20);
        assert!(picked.iter().all(|t| t.uri != "spotify:track:t0"), "heard yesterday");
        assert!(picked.iter().any(|t| t.uri == "spotify:track:t1"), "heard long ago counts as new again");
        assert_eq!(picked.len(), 9);
    }

    #[test]
    fn a_day_gives_the_same_picks_and_the_next_day_other_ones() {
        let pool: Vec<Track> = (0..60).map(|n| track(n, &format!("a{n}"))).collect();
        let uris = |day| pick(&pool, &[], 0, day, 10).into_iter().map(|t| t.uri).collect::<Vec<_>>();
        assert_eq!(uris(5), uris(5));
        assert_ne!(uris(5), uris(6));
        let mut reversed = pool.clone();
        reversed.reverse();
        assert_eq!(uris(5), pick(&reversed, &[], 0, 5, 10).into_iter().map(|t| t.uri).collect::<Vec<_>>(), "the order of the pool does not matter");
    }

    #[test]
    fn one_artist_does_not_fill_the_row_and_odd_entries_are_skipped() {
        let mut pool: Vec<Track> = (0..20).map(|n| track(n, "same")).collect();
        pool.push(track(99, "other"));
        pool.push(Track { uri: "spotify:local:x".into(), ..track(100, "local") });
        pool.push(pool[0].clone());
        let picked = pick(&pool, &[], 0, 1, 20);
        assert_eq!(picked.iter().filter(|t| t.artists[0].name == "same").count(), 2);
        assert!(picked.iter().all(|t| t.uri.starts_with("spotify:track:")));
        assert_eq!(picked.len(), 3);
    }

    #[test]
    fn the_pages_are_spread_over_the_older_songs() {
        assert!(offsets(100, 1).is_empty(), "the newest ones are in the mix source");
        for day in 0..30 {
            let o = offsets(2000, day);
            assert_eq!(o.len(), 2);
            assert!(o.iter().all(|&x| (100..2000).contains(&x) && x % PAGE == 0), "{o:?}");
            assert_ne!(o[0], o[1]);
        }
        assert_ne!(offsets(2000, 1), offsets(2000, 2));
        assert_eq!(offsets(150, 3), vec![100], "one slot only");
    }
}
