//! Smart playlists: rules over the listening history ("songs of this artist I played at
//! least 5 times in the last 30 days", "songs I have not played for a year, the longest
//! unplayed first") that fill a private playlist of the user. The rules are kept in
//! `smart-playlists.json` in the config folder. The playlist is only ever written by this
//! module, and only the one it made itself.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::{
    client::Client,
    error::{Error, Result},
    history::Entry,
};

/// The most songs a rule takes.
pub const MAX_LIMIT: u32 = 200;

/// How the songs that pass the filters are ordered (and cut to the limit).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sort {
    #[default]
    MostPlayed,
    /// The song that was played longest ago first.
    LongestUnplayed,
    /// A different order every day, the same all day.
    Random,
}

impl Sort {
    pub const ALL: [Sort; 3] = [Sort::MostPlayed, Sort::LongestUnplayed, Sort::Random];

    pub fn label(self) -> &'static str {
        match self {
            Sort::MostPlayed => "Most played",
            Sort::LongestUnplayed => "Longest unplayed",
            Sort::Random => "Random",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    /// Made when the rule is, never changes.
    pub id: String,
    pub name: String,
    /// Part of an artist name, case ignored. Empty takes every artist.
    #[serde(default)]
    pub artist: String,
    /// A song needs this many plays (0 for none) ...
    #[serde(default)]
    pub min_plays: u32,
    /// ... within the last so many days (0 for the whole history).
    #[serde(default)]
    pub within_days: u32,
    /// The last play of a song is at least so many days ago (0 for none).
    #[serde(default)]
    pub quiet_days: u32,
    #[serde(default)]
    pub sort: Sort,
    pub limit: u32,
    /// Refresh once a day while the window is open.
    #[serde(default)]
    pub auto: bool,
    /// The playlist this rule made, once it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playlist: Option<String>,
    /// Unix seconds of the last refresh.
    #[serde(default)]
    pub last_run: u64,
    /// Give the playlist a cover made of its albums after each update.
    #[serde(default = "with_cover")]
    pub cover: bool,
}

fn with_cover() -> bool {
    true
}

impl Rule {
    pub fn new(id: String, name: String) -> Self {
        Self { id, name, artist: String::new(), min_plays: 0, within_days: 0, quiet_days: 0, sort: Sort::MostPlayed, limit: 50, auto: false, playlist: None, last_run: 0, cover: true }
    }

    /// The name of the playlist the rule fills.
    pub fn playlist_name(&self) -> String {
        let name = self.name.trim();
        crate::spotify_site::mirror_name(if name.is_empty() { "Smart playlist" } else { name })
    }
}

/// What one song has in the history.
struct Seen {
    uri: String,
    /// Plays that count for the rule (in its window).
    plays: u32,
    last: u64,
}

/// The songs of the history that pass the rule, in the order of the rule, at most its limit.
/// Only songs of Spotify count (no episodes or local files). `now` is Unix seconds and also
/// seeds the random order, which stays the same for a day.
pub fn pick(entries: &[Entry], rule: &Rule, now: u64) -> Vec<String> {
    let artist = rule.artist.trim().to_lowercase();
    let window_from = if rule.within_days == 0 { 0 } else { now.saturating_sub(u64::from(rule.within_days) * 86_400) };
    let quiet_before = now.saturating_sub(u64::from(rule.quiet_days) * 86_400);
    let mut songs: HashMap<&str, Seen> = HashMap::new();
    let mut last_of: HashMap<&str, u64> = HashMap::new();
    for e in entries.iter().filter(|e| e.uri.starts_with("spotify:track:")) {
        if !artist.is_empty() && !e.artists.iter().any(|a| a.to_lowercase().contains(&artist)) {
            continue;
        }
        // The last play counts whatever the window, the plays only inside of it.
        let last = last_of.entry(&e.uri).or_default();
        *last = (*last).max(e.ts);
        let seen = songs.entry(&e.uri).or_insert_with(|| Seen { uri: e.uri.clone(), plays: 0, last: 0 });
        if e.ts >= window_from {
            seen.plays += 1;
        }
    }
    let mut list: Vec<Seen> = songs
        .into_values()
        .map(|mut s| {
            s.last = last_of.get(s.uri.as_str()).copied().unwrap_or(0);
            s
        })
        .filter(|s| s.plays >= rule.min_plays.max(1) && (rule.quiet_days == 0 || s.last <= quiet_before))
        .collect();
    match rule.sort {
        Sort::MostPlayed => list.sort_by(|a, b| b.plays.cmp(&a.plays).then(b.last.cmp(&a.last)).then_with(|| a.uri.cmp(&b.uri))),
        Sort::LongestUnplayed => list.sort_by(|a, b| a.last.cmp(&b.last).then_with(|| a.uri.cmp(&b.uri))),
        Sort::Random => {
            list.sort_by(|a, b| a.uri.cmp(&b.uri));
            shuffle(&mut list, seed(&rule.id, now / 86_400));
        }
    }
    list.truncate(rule.limit.clamp(1, MAX_LIMIT) as usize);
    list.into_iter().map(|s| s.uri).collect()
}

fn seed(id: &str, day: u64) -> u64 {
    id.bytes().fold(day.wrapping_mul(0x9E37_79B9_7F4A_7C15), |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01B3))
}

/// A Fisher-Yates shuffle with a small generator: the same seed gives the same order.
fn shuffle<T>(list: &mut [T], mut state: u64) {
    state |= 1;
    for i in (1..list.len()).rev() {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        list.swap(i, (state % (i as u64 + 1)) as usize);
    }
}

/// The rules of the user.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Store {
    #[serde(default)]
    pub rules: Vec<Rule>,
}

fn file() -> Option<std::path::PathBuf> {
    crate::equalizer::config_dir().map(|d| d.join("smart-playlists.json"))
}

impl Store {
    pub fn load() -> Self {
        file().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn save(&self) {
        if cfg!(test) {
            return;
        }
        if let Some(path) = file() {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Ok(text) = serde_json::to_string_pretty(self) {
                let _ = std::fs::write(path, text);
            }
        }
    }

    /// Makes a new rule with a name that no other has and an ID of its own.
    pub fn add(&mut self, now: u64) -> &mut Rule {
        let id = format!("{now:x}{:x}", self.rules.len());
        let mut name = "Smart playlist".to_owned();
        let mut n = 1;
        while self.rules.iter().any(|r| r.name == name) {
            n += 1;
            name = format!("Smart playlist {n}");
        }
        self.rules.push(Rule::new(id, name));
        self.rules.last_mut().expect("just pushed")
    }

    /// The rules that are due: automatic ones that were not refreshed today.
    pub fn due(&self, today: u64, offset: i64) -> Vec<String> {
        let day = |ts: u64| (ts as i64 + offset).div_euclid(86_400);
        self.rules.iter().filter(|r| r.auto && day(r.last_run) != day(today)).map(|r| r.id.clone()).collect()
    }
}

/// Puts the songs of a rule into its playlist and returns the ID of the playlist: the one the
/// rule made before, or a new one when there is none yet or the user deleted it. Nothing is
/// written when no song matches (an empty list would only wipe the playlist).
pub async fn refresh(client: &Client, rule: &Rule, uris: &[String]) -> Result<String> {
    if uris.is_empty() {
        return Err(Error::Auth("No song of the history matches this rule yet".into()));
    }
    let description = "Made by a smart playlist of Cr1TiFy and filled again from its rule. Safe to delete.";
    crate::queue_playlist::fill_as(client, &rule.playlist_name(), description, uris, rule.playlist.as_deref()).await
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u64 = 86_400;
    const NOW: u64 = 1_800_000_000;

    fn play(days_ago: u64, uri: &str, artist: &str) -> Entry {
        Entry { ts: NOW - days_ago * DAY, uri: format!("spotify:track:{uri}"), name: uri.into(), artists: vec![artist.into()], album: String::new(), duration_ms: 200_000, listened_ms: 120_000, image: None }
    }

    fn rule() -> Rule {
        Rule::new("r1".into(), "Test".into())
    }

    fn names(uris: Vec<String>) -> Vec<String> {
        uris.iter().map(|u| u.trim_start_matches("spotify:track:").to_owned()).collect()
    }

    fn history() -> Vec<Entry> {
        vec![
            play(1, "a", "Band A"),
            play(2, "a", "Band A"),
            play(40, "a", "Band A"),
            play(3, "b", "Band A"),
            play(400, "c", "Band A"),
            play(400, "c", "Band A"),
            play(5, "d", "Other"),
            play(5, "d", "Other"),
            play(5, "d", "Other"),
        ]
    }

    #[test]
    fn the_most_played_come_first_and_the_limit_cuts() {
        assert_eq!(names(pick(&history(), &rule(), NOW)), ["a", "d", "c", "b"], "a and d have three plays, a was played last");
        let mut r = rule();
        r.limit = 2;
        assert_eq!(names(pick(&history(), &r, NOW)), ["a", "d"]);
    }

    #[test]
    fn the_artist_filter_takes_part_of_a_name_in_any_case() {
        let mut r = rule();
        r.artist = " band ".into();
        assert_eq!(names(pick(&history(), &r, NOW)), ["a", "c", "b"]);
        r.artist = "nobody".into();
        assert!(pick(&history(), &r, NOW).is_empty());
    }

    #[test]
    fn at_least_so_many_plays_within_so_many_days() {
        let mut r = rule();
        r.min_plays = 2;
        assert_eq!(names(pick(&history(), &r, NOW)), ["a", "d", "c"], "all time: a has 3, c 2, d 3");
        r.within_days = 30;
        assert_eq!(names(pick(&history(), &r, NOW)), ["d", "a"], "c was played a year ago, a has two plays in 30 days");
        r.min_plays = 3;
        assert_eq!(names(pick(&history(), &r, NOW)), ["d"]);
    }

    #[test]
    fn quiet_songs_were_last_played_long_ago_whatever_the_window() {
        let mut r = rule();
        r.quiet_days = 100;
        r.sort = Sort::LongestUnplayed;
        assert_eq!(names(pick(&history(), &r, NOW)), ["c"]);
        r.quiet_days = 3;
        assert_eq!(names(pick(&history(), &r, NOW)), ["c", "d", "b"], "oldest last play first");
    }

    #[test]
    fn the_random_order_is_the_same_all_day_and_changes_the_next_day() {
        let entries: Vec<Entry> = (0..40).map(|i| play(1, &format!("s{i:02}"), "x")).collect();
        let mut r = rule();
        r.sort = Sort::Random;
        r.limit = 40;
        let today = pick(&entries, &r, NOW);
        assert_eq!(today, pick(&entries, &r, NOW + 100), "same day, same order");
        assert_ne!(today, pick(&entries, &r, NOW + 2 * DAY), "other day, other order");
        let mut sorted = today.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), 40, "every song once");
        let mut other = rule();
        other.id = "r2".into();
        other.sort = Sort::Random;
        other.limit = 40;
        assert_ne!(today, pick(&entries, &other, NOW), "another rule has its own order");
    }

    #[test]
    fn only_songs_of_spotify_are_picked() {
        let mut entries = history();
        entries.push(Entry { uri: "spotify:episode:e1".into(), ..play(1, "e", "Band A") });
        entries.push(Entry { uri: "spotify:local:x".into(), ..play(1, "l", "Band A") });
        assert_eq!(pick(&entries, &rule(), NOW).len(), 4);
        assert!(pick(&[], &rule(), NOW).is_empty());
    }

    #[test]
    fn a_rule_is_due_once_a_day_when_it_is_automatic() {
        let mut store = Store::default();
        store.add(NOW);
        store.add(NOW);
        assert_eq!(store.rules[0].name, "Smart playlist");
        assert_eq!(store.rules[1].name, "Smart playlist 2");
        assert_ne!(store.rules[0].id, store.rules[1].id);
        assert!(store.due(NOW, 0).is_empty(), "not automatic");
        store.rules[0].auto = true;
        store.rules[1].auto = true;
        store.rules[1].last_run = NOW - 10;
        assert_eq!(store.due(NOW, 0), vec![store.rules[0].id.clone()], "the second ran today");
        store.rules[1].last_run = NOW - DAY;
        assert_eq!(store.due(NOW, 0).len(), 2);
    }

    #[test]
    fn rules_are_read_back_and_older_files_without_new_fields_load() {
        let mut store = Store::default();
        store.add(NOW).artist = "Band".into();
        let text = serde_json::to_string(&store).unwrap();
        assert_eq!(serde_json::from_str::<Store>(&text).unwrap(), store);
        let old: Store = serde_json::from_str(r#"{"rules":[{"id":"x","name":"N","limit":10}]}"#).unwrap();
        assert_eq!(old.rules[0].sort, Sort::MostPlayed);
        assert_eq!(old.rules[0].playlist, None);
        assert_eq!(serde_json::from_str::<Store>("{}").unwrap(), Store::default());
    }
}
