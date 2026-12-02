//! A Release Radar of our own: the newest releases of the artists you follow.
//!
//! Spotify keeps its personal playlists (Release Radar, Discover Weekly, Daily Mixes) away
//! from apps like this one: they are neither in the library list nor found by search, even
//! when saved. The releases of the followed artists are still readable, so this builds the
//! same idea from them, plus the Friday reminder until the radar was opened.

use std::{
    collections::HashSet,
    fs,
    time::{SystemTime, UNIX_EPOCH},
};

use crate::{equalizer::config_dir, models::Album};

/// How far back a release still counts as new.
pub const WINDOW_DAYS: u64 = 28;
/// How far back the list of releases goes (the page can show more than the home page).
pub const WIDE_DAYS: u64 = 90;

/// Days since 1970-01-01 (UTC) of today.
pub fn today() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() / 86_400)
}

/// Days since 1970-01-01 of a calendar date (proleptic Gregorian).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The day of a release date like `2026-11-27`. Dates that only know the month or the year
/// say too little to tell whether something is new, so they give `None`.
pub fn release_day(date: &str) -> Option<u64> {
    let mut parts = date.splitn(3, '-');
    let year: i64 = parts.next()?.parse().ok()?;
    let month: i64 = parts.next()?.parse().ok()?;
    let day: i64 = parts.next()?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    u64::try_from(days_from_civil(year, month, day)).ok()
}

/// The releases from the last [`WINDOW_DAYS`] days up to `today`, newest first, each album once.
pub fn recent(albums: Vec<Album>, today: u64) -> Vec<Album> {
    within(albums, today, WINDOW_DAYS)
}

/// The releases of the last `days` days up to `today`, newest first, each album once.
pub fn within(albums: Vec<Album>, today: u64, days: u64) -> Vec<Album> {
    let mut seen = HashSet::new();
    let mut found: Vec<(u64, Album)> = albums
        .into_iter()
        .filter_map(|a| Some((release_day(a.release_date.as_deref()?)?, a)))
        .filter(|(day, _)| *day <= today && today - *day <= days)
        .filter(|(_, a)| seen.insert(a.id.clone().unwrap_or_else(|| a.uri.clone())))
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
    found.into_iter().map(|(_, a)| a).collect()
}

/// The day of the newest Friday up to and including `day`. Spotify renews its Release
/// Radar on Fridays, and new releases come out on Fridays. 1970-01-01 was a Thursday, so
/// day 1 was a Friday.
pub fn latest_friday(day: u64) -> u64 {
    day - (day + 6) % 7
}

/// Whether a radar is waiting: the user last opened it before the latest Friday.
pub fn reminder_due(seen: Option<u64>, today: u64) -> bool {
    seen.is_none_or(|s| s < latest_friday(today))
}

const CACHE_FILE: &str = "release-radar-cache.json";

#[derive(serde::Serialize, serde::Deserialize)]
struct Cache {
    day: u64,
    albums: Vec<Album>,
}

/// The radar saved by an earlier start and the day it was made. One request per followed
/// artist is a lot for Spotify's limits, so the radar is asked for once a day only.
pub fn load_cache() -> Option<(u64, Vec<Album>)> {
    let cache: Cache = serde_json::from_slice(&fs::read(config_dir()?.join(CACHE_FILE)).ok()?).ok()?;
    Some((cache.day, cache.albums))
}

pub fn save_cache(day: u64, albums: &[Album]) {
    if let Some(dir) = config_dir()
        && let Ok(bytes) = serde_json::to_vec(&Cache { day, albums: albums.to_vec() })
    {
        let _ = fs::create_dir_all(&dir);
        let _ = fs::write(dir.join(CACHE_FILE), bytes);
    }
}

const SEEN_FILE: &str = "release-radar-seen";

/// The day the user last opened the radar here.
pub fn load_seen() -> Option<u64> {
    fs::read_to_string(config_dir()?.join(SEEN_FILE)).ok()?.trim().parse().ok()
}

/// Remembers that the radar was opened on `day`.
pub fn save_seen(day: u64) {
    if let Some(dir) = config_dir() {
        let _ = fs::create_dir_all(&dir);
        let _ = fs::write(dir.join(SEEN_FILE), day.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn album(id: &str, date: &str) -> Album {
        Album {
            id: Some(id.into()),
            name: format!("Album {id}"),
            uri: format!("spotify:album:{id}"),
            artists: Vec::new(),
            release_date: Some(date.into()),
            total_tracks: None,
            album_type: None,
            images: Vec::new(),
        }
    }

    #[test]
    fn dates_become_day_numbers() {
        assert_eq!(release_day("1970-01-01"), Some(0));
        assert_eq!(release_day("1970-01-02"), Some(1));
        assert_eq!(release_day("2000-03-01"), Some(11_017));
        assert_eq!(release_day("2026-12-02"), Some(20_789));
        // Month or year only, and nonsense, say nothing about newness.
        assert_eq!(release_day("2026-11"), None);
        assert_eq!(release_day("2026"), None);
        assert_eq!(release_day("2026-13-01"), None);
        assert_eq!(release_day("soon"), None);
    }

    #[test]
    fn recent_keeps_the_last_four_weeks_newest_first() {
        let today = release_day("2026-12-02").unwrap();
        let list = vec![
            album("old", "2026-10-01"),
            album("mid", "2026-11-20"),
            album("new", "2026-11-27"),
            album("dup", "2026-11-27"),
            album("future", "2027-01-01"),
            album("month", "2026-11"),
        ];
        let ids: Vec<_> = recent(list.clone(), today).iter().map(|a| a.id.clone().unwrap()).collect();
        assert_eq!(ids, vec!["dup", "new", "mid"]);
        // The same album listed by two artists shows once.
        let twice = vec![album("x", "2026-11-27"), album("x", "2026-11-27")];
        assert_eq!(recent(twice, today).len(), 1);
    }

    #[test]
    fn the_latest_friday_is_found_for_every_weekday() {
        // Day 1 (1970-01-02) was a Friday, day 8 the next one.
        assert_eq!(latest_friday(1), 1);
        assert_eq!(latest_friday(2), 1); // Saturday
        assert_eq!(latest_friday(7), 1); // Thursday
        assert_eq!(latest_friday(8), 8);
        // 2026-12-02 is a Wednesday, the Friday before was 2026-11-27.
        assert_eq!(latest_friday(release_day("2026-12-02").unwrap()), release_day("2026-11-27").unwrap());
    }

    #[test]
    fn the_reminder_lasts_until_the_radar_is_opened() {
        let friday = 8;
        assert!(reminder_due(None, friday));
        assert!(reminder_due(Some(3), friday)); // opened last week
        assert!(!reminder_due(Some(8), friday)); // opened on Friday
        assert!(!reminder_due(Some(9), 10)); // opened on Saturday
        assert!(reminder_due(Some(9), 15)); // next Friday: due again
    }
}
