//! Listening statistics, and the numbers behind the "Wrapped" pages of the window.
//!
//! Spotify's own Wrapped is a yearly campaign and has no API, so third party apps cannot
//! show it. What the Web API does give is what Wrapped is made of: the top tracks and top
//! artists of the account for three time ranges (`/me/top/...`) and the last played tracks
//! (`/me/player/recently-played`). This module holds that data and the counting on top of
//! it: genres, decades, how mainstream the taste is. Both endpoints need the scopes
//! `user-top-read` and `user-read-recently-played`.

use std::collections::HashMap;

use serde::Deserialize;

use crate::models::{Artist, Track};
use crate::release_radar::release_day;

/// The time ranges Spotify offers for top items.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Range {
    Weeks4,
    Months6,
    AllTime,
}

impl Range {
    pub const ALL: [Range; 3] = [Range::Weeks4, Range::Months6, Range::AllTime];

    /// The `time_range` value of the API.
    pub fn api(self) -> &'static str {
        match self {
            Range::Weeks4 => "short_term",
            Range::Months6 => "medium_term",
            Range::AllTime => "long_term",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Range::Weeks4 => "Last 4 weeks",
            Range::Months6 => "Last 6 months",
            Range::AllTime => "All time",
        }
    }

    pub fn index(self) -> usize {
        self as usize
    }
}

/// The top items of one time range, most listened first.
#[derive(Debug, Clone, Default)]
pub struct RangeStats {
    pub tracks: Vec<Track>,
    pub artists: Vec<Artist>,
}

/// A track from the recently played list.
#[derive(Debug, Clone)]
pub struct Played {
    pub track: Track,
    /// When it was played, as UTC like `2026-12-02T10:11:12.345Z`.
    pub played_at: String,
}

#[derive(Debug, Clone, Default)]
pub struct Stats {
    /// Indexed by [`Range::index`].
    pub ranges: [RangeStats; 3],
    pub recent: Vec<Played>,
}

impl Stats {
    pub fn range(&self, range: Range) -> &RangeStats {
        &self.ranges[range.index()]
    }

    pub fn is_empty(&self) -> bool {
        self.ranges.iter().all(|r| r.tracks.is_empty() && r.artists.is_empty())
    }
}

/// How the library of recently played items looks in the API.
#[derive(Debug, Deserialize)]
pub(crate) struct RecentBody {
    #[serde(default)]
    pub items: Vec<RecentItem>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct RecentItem {
    #[serde(default)]
    pub track: Option<Track>,
    #[serde(default)]
    pub played_at: String,
}

impl RecentBody {
    pub(crate) fn into_played(self) -> Vec<Played> {
        self.items
            .into_iter()
            .filter_map(|i| Some(Played { track: i.track?, played_at: i.played_at }))
            .collect()
    }
}

impl RangeStats {
    /// The genres of the top artists, the most heard first. An artist higher in the list
    /// counts more. The number is a weight, only meaningful relative to the others.
    pub fn genres(&self, limit: usize) -> Vec<(String, u32)> {
        let n = self.artists.len() as u32;
        let mut weights: HashMap<&str, u32> = HashMap::new();
        for (rank, artist) in self.artists.iter().enumerate() {
            let weight = n - rank as u32;
            for genre in &artist.genres {
                *weights.entry(genre.as_str()).or_default() += weight;
            }
        }
        let mut list: Vec<(String, u32)> = weights.into_iter().map(|(g, w)| (g.to_owned(), w)).collect();
        list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        list.truncate(limit);
        list
    }

    /// How many of the top tracks come from each decade (1990, 2000, ...), oldest first.
    pub fn decades(&self) -> Vec<(u32, usize)> {
        let mut counts: HashMap<u32, usize> = HashMap::new();
        for track in &self.tracks {
            if let Some(year) = track.album.as_ref().and_then(|a| a.release_date.as_deref()).and_then(year_of) {
                *counts.entry(year / 10 * 10).or_default() += 1;
            }
        }
        let mut list: Vec<(u32, usize)> = counts.into_iter().collect();
        list.sort_unstable();
        list
    }

    /// The average popularity (0 to 100) of the top tracks: the higher, the more mainstream.
    /// `None` when Spotify sent no popularity.
    pub fn mainstream(&self) -> Option<u32> {
        let values: Vec<u32> = self.tracks.iter().filter_map(|t| t.popularity).collect();
        if values.is_empty() {
            return None;
        }
        Some((values.iter().sum::<u32>() as f32 / values.len() as f32).round() as u32)
    }

    /// The share of explicit tracks among the top tracks, in percent.
    pub fn explicit_percent(&self) -> Option<u32> {
        if self.tracks.is_empty() {
            return None;
        }
        let explicit = self.tracks.iter().filter(|t| t.explicit).count();
        Some((explicit as f32 * 100.0 / self.tracks.len() as f32).round() as u32)
    }

    /// The play time of the top tracks together, in minutes: one play of each.
    pub fn total_minutes(&self) -> u64 {
        self.tracks.iter().map(|t| t.duration_ms).sum::<u64>() / 60_000
    }

    /// A short name and a sentence for the kind of listener the top items suggest. Fun, not
    /// science: it only looks at how mainstream and how old the favorites are.
    pub fn persona(&self) -> Option<(&'static str, &'static str)> {
        let mainstream = self.mainstream()?;
        let decades = self.decades();
        let years = decades.first().map(|(d, _)| *d);
        let old = years.is_some_and(|d| d + 30 <= current_year());
        Some(match (mainstream, old) {
            (_, true) => ("Time traveler", "Your favorites reach back decades."),
            (0..=34, _) => ("Digger", "You listen far away from the charts."),
            (35..=59, _) => ("Explorer", "A healthy mix of known names and finds."),
            _ => ("Hit magnet", "You know every song everyone sings along to."),
        })
    }
}

fn year_of(date: &str) -> Option<u32> {
    let year: u32 = date.get(..4)?.parse().ok()?;
    (1900..=2100).contains(&year).then_some(year)
}

fn current_year() -> u32 {
    let days = crate::release_radar::today() as i64;
    // Good enough for a decade check: 365.2425 days per year.
    (1970.0 + days as f64 / 365.2425) as u32
}

/// Unix seconds of a UTC time stamp like `2026-12-02T10:11:12.345Z`.
pub fn parse_utc(stamp: &str) -> Option<u64> {
    let (date, time) = stamp.split_once('T')?;
    let day = release_day(date)?;
    let mut parts = time.trim_end_matches('Z').split(':');
    let hours: u64 = parts.next()?.parse().ok()?;
    let minutes: u64 = parts.next()?.parse().ok()?;
    let seconds: f64 = parts.next().unwrap_or("0").parse().ok()?;
    Some(day * 86_400 + hours * 3600 + minutes * 60 + seconds as u64)
}

/// "5 min ago", "3 h ago", "2 days ago".
pub fn ago(played_at: &str, now_secs: u64) -> String {
    let Some(then) = parse_utc(played_at) else { return String::new() };
    let secs = now_secs.saturating_sub(then);
    match secs {
        0..=59 => "just now".into(),
        60..=3599 => format!("{} min ago", secs / 60),
        3600..=86_399 => format!("{} h ago", secs / 3600),
        _ => format!("{} days ago", secs / 86_400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::Album;

    fn artist(name: &str, genres: &[&str]) -> Artist {
        serde_json::from_value(serde_json::json!({ "name": name, "genres": genres })).unwrap()
    }

    fn track(name: &str, year: &str, popularity: Option<u32>, explicit: bool) -> Track {
        let album: Album = serde_json::from_value(serde_json::json!({ "name": "A", "release_date": year })).unwrap();
        let mut t: Track = serde_json::from_value(serde_json::json!({
            "name": name, "duration_ms": 180_000, "explicit": explicit, "popularity": popularity
        }))
        .unwrap();
        t.album = Some(album);
        t
    }

    #[test]
    fn genres_weigh_the_higher_artist_more() {
        let stats = RangeStats {
            artists: vec![artist("a", &["metal", "rock"]), artist("b", &["rock"]), artist("c", &["pop"])],
            tracks: Vec::new(),
        };
        assert_eq!(
            stats.genres(10),
            [("rock".to_owned(), 5), ("metal".to_owned(), 3), ("pop".to_owned(), 1)]
        );
        assert_eq!(stats.genres(1).len(), 1);
    }

    #[test]
    fn decades_count_by_release_year() {
        let stats = RangeStats {
            tracks: vec![
                track("a", "1994-05-01", None, false),
                track("b", "1999", None, false),
                track("c", "2021-11-12", None, false),
                track("d", "", None, false),
            ],
            artists: Vec::new(),
        };
        assert_eq!(stats.decades(), [(1990, 2), (2020, 1)]);
    }

    #[test]
    fn mainstream_explicit_and_minutes() {
        let stats = RangeStats {
            tracks: vec![track("a", "2020", Some(80), true), track("b", "2020", Some(40), false), track("c", "2020", None, false)],
            artists: Vec::new(),
        };
        assert_eq!(stats.mainstream(), Some(60));
        assert_eq!(stats.explicit_percent(), Some(33));
        assert_eq!(stats.total_minutes(), 9);
        assert_eq!(RangeStats::default().mainstream(), None);
        assert_eq!(RangeStats::default().explicit_percent(), None);
    }

    #[test]
    fn the_persona_follows_popularity_and_age() {
        let with = |year: &str, pop: u32| RangeStats { tracks: vec![track("a", year, Some(pop), false)], artists: Vec::new() };
        assert_eq!(with("2023", 20).persona().unwrap().0, "Digger");
        assert_eq!(with("2023", 50).persona().unwrap().0, "Explorer");
        assert_eq!(with("2023", 90).persona().unwrap().0, "Hit magnet");
        assert_eq!(with("1975", 90).persona().unwrap().0, "Time traveler");
        assert_eq!(RangeStats::default().persona(), None);
    }

    #[test]
    fn time_stamps_and_ago() {
        let then = parse_utc("2026-12-02T10:00:00.250Z").unwrap();
        assert_eq!(then, release_day("2026-12-02").unwrap() * 86_400 + 36_000);
        assert_eq!(ago("2026-12-02T10:00:00Z", then + 30), "just now");
        assert_eq!(ago("2026-12-02T10:00:00Z", then + 600), "10 min ago");
        assert_eq!(ago("2026-12-02T10:00:00Z", then + 7300), "2 h ago");
        assert_eq!(ago("2026-12-02T10:00:00Z", then + 3 * 86_400), "3 days ago");
        assert_eq!(ago("garbage", then), "");
    }

    #[test]
    fn the_recently_played_answer_is_read_and_nulls_are_skipped() {
        let body: RecentBody = serde_json::from_str(
            r#"{"items":[{"track":{"name":"x"},"played_at":"2026-12-02T10:00:00Z"},{"track":null,"played_at":"z"}]}"#,
        )
        .unwrap();
        let played = body.into_played();
        assert_eq!(played.len(), 1);
        assert_eq!(played[0].track.name, "x");
    }

    #[test]
    fn range_names_match_the_api() {
        assert_eq!(Range::ALL.map(Range::api), ["short_term", "medium_term", "long_term"]);
        assert_eq!(Range::AllTime.index(), 2);
    }
}
