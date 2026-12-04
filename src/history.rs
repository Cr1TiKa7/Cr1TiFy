//! A listening history of our own. The Web API only remembers the last 50 plays, so the
//! window writes every play it sees to `history.jsonl` in the config directory (one JSON
//! object per line) and the statistics can then look at weeks and months: listening time per
//! day and hour, streaks, favorites by plays.
//!
//! A play counts like at Spotify after 30 seconds (or half of a shorter song). The time that
//! was really listened is kept too, paused time does not count.

use std::{
    collections::HashMap,
    io::Write,
    path::PathBuf,
};

use serde::{Deserialize, Serialize};

use crate::models::Track;

/// A song counts as played after this much listening.
pub const MIN_PLAY_MS: u64 = 30_000;
/// A gap between two observations longer than this is not counted as listening (the window
/// was asleep or closed).
const MAX_STEP_MS: u64 = 10_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// When the play ended, Unix seconds.
    pub ts: u64,
    pub uri: String,
    pub name: String,
    #[serde(default)]
    pub artists: Vec<String>,
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub duration_ms: u64,
    pub listened_ms: u64,
    /// The cover of the album (plays from before this field have none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
}

struct Current {
    uri: String,
    name: String,
    artists: Vec<String>,
    album: String,
    duration_ms: u64,
    listened_ms: u64,
    image: Option<String>,
}

/// Watches what plays and turns it into [`Entry`] values.
#[derive(Default)]
pub struct Tracker {
    current: Option<Current>,
    last_ms: Option<u64>,
}

impl Tracker {
    /// Call this now and then (every few seconds) with the clock in milliseconds, the track
    /// that is loaded and whether it plays. Returns the play that just ended, if it counts.
    pub fn observe(&mut self, now_ms: u64, track: Option<&Track>, playing: bool) -> Option<Entry> {
        let step = self.last_ms.map_or(0, |last| now_ms.saturating_sub(last)).min(MAX_STEP_MS);
        self.last_ms = Some(now_ms);
        let uri = track.map(|t| t.uri.as_str()).filter(|u| !u.is_empty());
        if uri == self.current.as_ref().map(|c| c.uri.as_str()) {
            if playing && let Some(current) = &mut self.current {
                current.listened_ms += step;
            }
            return None;
        }
        let finished = self.finish(now_ms / 1000);
        self.current = track.zip(uri).map(|(t, uri)| Current {
            uri: uri.to_owned(),
            name: t.name.clone(),
            artists: t.artists.iter().map(|a| a.name.clone()).collect(),
            album: t.album.as_ref().map(|a| a.name.clone()).unwrap_or_default(),
            duration_ms: t.duration_ms,
            image: t.album.as_ref().and_then(|a| crate::models::pick_image(&a.images, 300)).map(|i| i.url.clone()),
            // The first observation of a song that is already playing counts one step.
            listened_ms: if playing { step.min(MAX_STEP_MS) } else { 0 },
        });
        finished
    }

    /// How long the song that plays now has been listened to, before it counts as a play.
    pub fn in_progress_ms(&self) -> u64 {
        self.current.as_ref().map_or(0, |c| c.listened_ms)
    }

    /// Ends the current play, for example when the window closes.
    pub fn finish(&mut self, now_secs: u64) -> Option<Entry> {
        let c = self.current.take()?;
        let needed = MIN_PLAY_MS.min(c.duration_ms / 2).max(5_000);
        (c.listened_ms >= needed).then_some(Entry {
            ts: now_secs,
            uri: c.uri,
            name: c.name,
            artists: c.artists,
            album: c.album,
            duration_ms: c.duration_ms,
            listened_ms: c.listened_ms,
            image: c.image,
        })
    }
}

/// The songs played last, newest first, each song once.
pub fn recent(entries: &[Entry], limit: usize) -> Vec<&Entry> {
    let mut seen = std::collections::HashSet::new();
    let mut list: Vec<&Entry> = entries.iter().rev().filter(|e| seen.insert(e.uri.as_str())).collect();
    list.sort_by_key(|e| std::cmp::Reverse(e.ts));
    list.truncate(limit);
    list
}

/// The account the history belongs to, once it is known.
static USER: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// The history file of an account: letters, digits, `_`, `-` and `.` of its id, the rest `_`.
fn user_file(dir: &std::path::Path, user_id: &str) -> PathBuf {
    let clean: String = user_id.chars().map(|c| if c.is_ascii_alphanumeric() || "_-.".contains(c) { c } else { '_' }).collect();
    dir.join(format!("history-{clean}.jsonl"))
}

/// Every account has its own history. The file from before accounts were told apart belongs to
/// the first account that logs in: it is renamed, unless some account has a file already.
fn claim_legacy_file(dir: &std::path::Path, user_id: &str) {
    let (legacy, mine) = (dir.join("history.jsonl"), user_file(dir, user_id));
    let others = std::fs::read_dir(dir)
        .map(|d| d.filter_map(|e| e.ok()).any(|e| e.file_name().to_string_lossy().starts_with("history-")))
        .unwrap_or(false);
    if legacy.is_file() && !mine.exists() && !others {
        let _ = std::fs::rename(legacy, mine);
    }
}

/// Tells the history whose plays it keeps. Call once, before anything is read or written.
pub fn set_user(user_id: &str) {
    if let Some(dir) = dirs::config_dir().map(|d| d.join("cr1tify")) {
        claim_legacy_file(&dir, user_id);
    }
    let _ = USER.set(user_id.to_owned());
}

fn file() -> Option<PathBuf> {
    // For tests and demos.
    if let Some(path) = std::env::var_os("CR1TIFY_HISTORY_FILE") {
        return Some(PathBuf::from(path));
    }
    let dir = dirs::config_dir()?.join("cr1tify");
    Some(match USER.get() {
        Some(id) => user_file(&dir, id),
        None => dir.join("history.jsonl"),
    })
}

/// Adds one play to the history file.
pub fn append(entry: &Entry) {
    let Some(path) = file() else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let Ok(line) = serde_json::to_string(entry) else { return };
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{line}");
    }
}

/// Reads the history. Lines that do not parse (a half written last line) are skipped.
pub fn load() -> Vec<Entry> {
    file().and_then(|p| std::fs::read_to_string(p).ok()).map(|t| parse(&t)).unwrap_or_default()
}

pub fn parse(text: &str) -> Vec<Entry> {
    text.lines().filter_map(|l| serde_json::from_str(l.trim()).ok()).collect()
}

/// How many seconds local time is ahead of UTC right now.
#[cfg(windows)]
pub fn local_offset_secs() -> i64 {
    use windows_sys::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
    // SAFETY: the struct is plain data that the call fills in.
    let (id, info) = unsafe {
        let mut info: TIME_ZONE_INFORMATION = std::mem::zeroed();
        (GetTimeZoneInformation(&mut info), info)
    };
    let extra = match id {
        1 => info.StandardBias,
        2 => info.DaylightBias,
        _ => 0,
    };
    -((info.Bias + extra) as i64) * 60
}

#[cfg(not(windows))]
pub fn local_offset_secs() -> i64 {
    0
}

/// The local day number (days since 1970-01-01) of a Unix time.
pub fn local_day(ts: u64, offset: i64) -> i64 {
    (ts as i64 + offset).div_euclid(86_400)
}

/// Year, month (1 to 12) and day of a day number.
pub fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// "Mon" to "Sun" for a day number.
pub fn weekday(days: i64) -> &'static str {
    // 1970-01-01 was a Thursday.
    ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][days.rem_euclid(7) as usize]
}

/// 0 for Monday to 6 for Sunday.
pub fn weekday_index(days: i64) -> usize {
    // 1970-01-01 was a Thursday.
    (days + 3).rem_euclid(7) as usize
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Top {
    pub name: String,
    /// The artists of a song, empty for artists.
    pub detail: String,
    pub uri: String,
    pub plays: u32,
    pub listened_ms: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summary {
    pub plays: usize,
    pub listened_ms: u64,
    /// The time of the oldest entry of the whole history.
    pub since: Option<u64>,
    /// Days in a row up to today (or yesterday) with at least one play.
    pub streak: u32,
    /// The last 14 days, oldest first: the day number and the listening time.
    pub days: Vec<(i64, u64)>,
    /// Listening time by hour of the day (local time).
    pub hours: [u64; 24],
    /// Listening time by weekday (Monday first) and hour of the day (local time).
    pub week: [[u64; 24]; 7],
    pub tracks: Vec<Top>,
    pub artists: Vec<Top>,
}

/// Counts the history. Only plays that ended at `from` or later count (0 for all of them),
/// except for the streak and the days chart, which always look at the recent days.
pub fn summarize(entries: &[Entry], now: u64, offset: i64, from: u64, limit: usize) -> Summary {
    let mut summary = Summary { since: entries.iter().map(|e| e.ts).min(), ..Summary::default() };
    let today = local_day(now, offset);

    let mut per_day: HashMap<i64, u64> = HashMap::new();
    for e in entries {
        *per_day.entry(local_day(e.ts, offset)).or_default() += e.listened_ms;
    }
    summary.days = (today - 13..=today).map(|d| (d, per_day.get(&d).copied().unwrap_or(0))).collect();
    let mut day = if per_day.contains_key(&today) { today } else { today - 1 };
    while per_day.contains_key(&day) {
        summary.streak += 1;
        day -= 1;
    }

    let mut tracks: HashMap<&str, Top> = HashMap::new();
    let mut artists: HashMap<&str, Top> = HashMap::new();
    for e in entries.iter().filter(|e| e.ts >= from) {
        summary.plays += 1;
        summary.listened_ms += e.listened_ms;
        let hour = ((e.ts as i64 + offset).rem_euclid(86_400) / 3600) as usize;
        summary.hours[hour] += e.listened_ms;
        summary.week[weekday_index(local_day(e.ts, offset))][hour] += e.listened_ms;
        let t = tracks.entry(&e.uri).or_insert_with(|| Top {
            name: e.name.clone(),
            detail: e.artists.join(", "),
            uri: e.uri.clone(),
            plays: 0,
            listened_ms: 0,
        });
        t.plays += 1;
        t.listened_ms += e.listened_ms;
        for name in &e.artists {
            let a = artists.entry(name).or_insert_with(|| Top {
                name: name.clone(),
                detail: String::new(),
                uri: String::new(),
                plays: 0,
                listened_ms: 0,
            });
            a.plays += 1;
            a.listened_ms += e.listened_ms;
        }
    }
    let ranked = |map: HashMap<&str, Top>| {
        let mut list: Vec<Top> = map.into_values().collect();
        list.sort_by(|a, b| b.plays.cmp(&a.plays).then(b.listened_ms.cmp(&a.listened_ms)).then_with(|| a.name.cmp(&b.name)));
        list.truncate(limit);
        list
    };
    summary.tracks = ranked(tracks);
    summary.artists = ranked(artists);
    summary
}

/// One calendar year of listening.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct YearReview {
    pub year: i64,
    pub plays: usize,
    pub listened_ms: u64,
    /// Days of the year with at least one play.
    pub active_days: u32,
    /// The most days in a row with a play.
    pub longest_streak: u32,
    /// The day with the most listening: day number and time.
    pub busiest_day: Option<(i64, u64)>,
    /// Listening time per month, January first.
    pub months: [u64; 12],
    /// The hour of the day with the most listening.
    pub peak_hour: Option<usize>,
    /// Artists heard for the first time this year. Only known when the history began before
    /// the year: otherwise every artist would count as new.
    pub new_artists: Option<usize>,
    pub tracks: Vec<Top>,
    pub artists: Vec<Top>,
}

fn year_of_ts(ts: u64, offset: i64) -> i64 {
    civil_from_days(local_day(ts, offset)).0
}

/// The years the history has plays in, the newest first.
pub fn years(entries: &[Entry], offset: i64) -> Vec<i64> {
    let mut years: Vec<i64> = entries.iter().map(|e| year_of_ts(e.ts, offset)).collect();
    years.sort_unstable_by(|a, b| b.cmp(a));
    years.dedup();
    years
}

/// What the history says about one year.
pub fn year_review(entries: &[Entry], year: i64, offset: i64, limit: usize) -> YearReview {
    let of_year: Vec<Entry> = entries.iter().filter(|e| year_of_ts(e.ts, offset) == year).cloned().collect();
    let mut review = YearReview { year, ..YearReview::default() };
    if of_year.is_empty() {
        return review;
    }
    let ranked = summarize(&of_year, 0, offset, 0, limit);
    review.plays = ranked.plays;
    review.listened_ms = ranked.listened_ms;
    review.tracks = ranked.tracks;
    review.artists = ranked.artists;
    review.peak_hour = ranked.hours.iter().enumerate().filter(|(_, ms)| **ms > 0).max_by_key(|(h, ms)| (**ms, std::cmp::Reverse(*h))).map(|(h, _)| h);

    let mut per_day: HashMap<i64, u64> = HashMap::new();
    for e in &of_year {
        *per_day.entry(local_day(e.ts, offset)).or_default() += e.listened_ms;
        let (_, month, _) = civil_from_days(local_day(e.ts, offset));
        review.months[month as usize - 1] += e.listened_ms;
    }
    review.active_days = per_day.len() as u32;
    review.busiest_day = per_day.iter().map(|(d, ms)| (*d, *ms)).max_by_key(|(d, ms)| (*ms, std::cmp::Reverse(*d)));
    let mut days: Vec<i64> = per_day.keys().copied().collect();
    days.sort_unstable();
    let mut run = 0;
    let mut previous = i64::MIN;
    for d in days {
        run = if d == previous + 1 { run + 1 } else { 1 };
        previous = d;
        review.longest_streak = review.longest_streak.max(run);
    }

    let first_ts = entries.iter().map(|e| e.ts).min().unwrap_or(0);
    if year_of_ts(first_ts, offset) < year {
        let mut first_heard: HashMap<&str, u64> = HashMap::new();
        for e in entries {
            for a in &e.artists {
                let at = first_heard.entry(a.as_str()).or_insert(e.ts);
                *at = (*at).min(e.ts);
            }
        }
        review.new_artists = Some(first_heard.values().filter(|ts| year_of_ts(**ts, offset) == year).count());
    }
    review
}

/// "3 h 20 min", "45 min", "less than a minute".
/// How the listening goal of a day is going.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GoalStats {
    /// Listening time of today, with the song that plays now.
    pub today_ms: u64,
    pub met_today: bool,
    /// Days in a row that reached the goal, up to today if today did, else up to yesterday.
    pub streak: u32,
    /// The longest run of such days in the whole history.
    pub best: u32,
    /// The last 14 days, oldest first: the day number and the listening time.
    pub days: Vec<(i64, u64)>,
}

/// The goal is `goal_ms` of listening per local day (0 means no goal). `extra_ms` is what the
/// song that plays now has been heard so far, which no entry holds yet.
pub fn goal_stats(entries: &[Entry], now: u64, offset: i64, goal_ms: u64, extra_ms: u64) -> GoalStats {
    let today = local_day(now, offset);
    let mut per_day: HashMap<i64, u64> = HashMap::new();
    for e in entries {
        *per_day.entry(local_day(e.ts, offset)).or_default() += e.listened_ms;
    }
    *per_day.entry(today).or_default() += extra_ms;
    let mut stats = GoalStats {
        today_ms: per_day.get(&today).copied().unwrap_or(0),
        days: (today - 13..=today).map(|d| (d, per_day.get(&d).copied().unwrap_or(0))).collect(),
        ..GoalStats::default()
    };
    if goal_ms == 0 {
        return stats;
    }
    let met = |day: i64| per_day.get(&day).is_some_and(|ms| *ms >= goal_ms);
    stats.met_today = met(today);
    let mut day = if stats.met_today { today } else { today - 1 };
    while met(day) {
        stats.streak += 1;
        day -= 1;
    }
    let mut met_days: Vec<i64> = per_day.keys().copied().filter(|d| met(*d)).collect();
    met_days.sort_unstable();
    let mut run = 0u32;
    let mut previous = None;
    for d in met_days {
        run = if previous == Some(d - 1) { run + 1 } else { 1 };
        stats.best = stats.best.max(run);
        previous = Some(d);
    }
    stats
}

/// What the history knows about one artist.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ArtistSummary {
    pub plays: usize,
    pub listened_ms: u64,
    /// When the oldest and the newest play of the artist ended.
    pub first: Option<u64>,
    pub last: Option<u64>,
    /// The most played songs, each with its number of plays.
    pub tracks: Vec<Top>,
}

/// The listening to one artist. The history keeps names only, so the artist is found by name
/// (trimmed, case ignored); a song with several artists counts for each of them.
pub fn artist_summary(entries: &[Entry], name: &str, limit: usize) -> ArtistSummary {
    let name = name.trim().to_lowercase();
    let mut summary = ArtistSummary::default();
    if name.is_empty() {
        return summary;
    }
    let mut tracks: HashMap<&str, Top> = HashMap::new();
    for e in entries.iter().filter(|e| e.artists.iter().any(|a| a.trim().to_lowercase() == name)) {
        summary.plays += 1;
        summary.listened_ms += e.listened_ms;
        summary.first = Some(summary.first.map_or(e.ts, |f| f.min(e.ts)));
        summary.last = Some(summary.last.map_or(e.ts, |l| l.max(e.ts)));
        let t = tracks.entry(&e.uri).or_insert_with(|| Top { name: e.name.clone(), detail: e.artists.join(", "), uri: e.uri.clone(), plays: 0, listened_ms: 0 });
        t.plays += 1;
        t.listened_ms += e.listened_ms;
    }
    let mut list: Vec<Top> = tracks.into_values().collect();
    list.sort_by(|a, b| b.plays.cmp(&a.plays).then(b.listened_ms.cmp(&a.listened_ms)).then_with(|| a.name.cmp(&b.name)));
    list.truncate(limit);
    summary.tracks = list;
    summary
}

pub fn format_listening(ms: u64) -> String {
    let minutes = ms / 60_000;
    match (minutes / 60, minutes % 60) {
        (0, 0) => "< 1 min".into(),
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn play(ts: u64, uri: &str, artist: &str, listened_ms: u64) -> Entry {
        Entry {
            ts,
            uri: uri.into(),
            name: uri.into(),
            artists: vec![artist.into()],
            album: String::new(),
            duration_ms: 200_000,
            listened_ms,
            image: None,
        }
    }

    /// Unix seconds of a calendar day at 12:00 UTC.
    fn at(year: i64, month: i64, day: i64) -> u64 {
        // days_from_civil lives in release_radar, but history has its own inverse: search for it.
        (0..40_000i64).find(|d| civil_from_days(*d) == (year, month as u32, day as u32)).unwrap() as u64 * 86_400 + 43_200
    }

    #[test]
    fn a_goal_counts_the_days_that_reached_it_and_the_song_that_plays_now() {
        let min = 60_000u64;
        // 2026-12-05 10:00 is "now"; days 0 to 3 back: 40, 10, 35, 50 minutes, goal 30.
        let now = at(2026, 12, 5) - 2 * 3600;
        let day = |back: u64, mins: u64| play(now - back * 86_400, "a", "x", mins * min);
        let entries = vec![day(0, 10), day(0, 15), day(1, 40), day(2, 10), day(3, 35), day(4, 50)];
        let g = goal_stats(&entries, now, 0, 30 * min, 0);
        assert_eq!(g.today_ms, 25 * min);
        assert!(!g.met_today);
        assert_eq!(g.streak, 1, "today does not break the streak before it is over, yesterday counts");
        assert_eq!(g.best, 2, "three and four days back are a run of two, yesterday is alone");
        assert_eq!(g.days.len(), 14);
        // Five more minutes of the song that plays reach the goal today.
        let g = goal_stats(&entries, now, 0, 30 * min, 5 * min);
        assert!(g.met_today);
        assert_eq!((g.today_ms, g.streak, g.best), (30 * min, 2, 2));
        // No goal: nothing to count, the time is still there.
        let g = goal_stats(&entries, now, 0, 0, 0);
        assert_eq!((g.streak, g.best, g.today_ms), (0, 0, 25 * min));
    }

    #[test]
    fn the_goal_day_ends_at_local_midnight() {
        let min = 60_000u64;
        // 23:50 and 00:10 UTC: two days in UTC, one day in the local time of UTC+2.
        let midnight = at(2026, 12, 5) - 12 * 3600;
        let entries = vec![play(midnight - 600, "a", "x", 20 * min), play(midnight + 600, "b", "x", 20 * min)];
        let utc = goal_stats(&entries, midnight + 3600, 0, 30 * min, 0);
        assert_eq!(utc.today_ms, 20 * min, "UTC: the first play belongs to yesterday");
        // UTC+2: both plays are on the same local day.
        let plus2 = goal_stats(&entries, midnight + 3600, 7200, 30 * min, 0);
        assert_eq!(plus2.today_ms, 40 * min);
        assert!(plus2.met_today);
    }

    #[test]
    fn the_song_that_plays_counts_while_it_is_heard() {
        let track: crate::models::Track = serde_json::from_value(serde_json::json!({ "name": "S", "uri": "spotify:track:s", "duration_ms": 200_000 })).unwrap();
        let mut tracker = Tracker::default();
        assert_eq!(tracker.in_progress_ms(), 0);
        tracker.observe(0, Some(&track), true);
        tracker.observe(5_000, Some(&track), true);
        tracker.observe(10_000, Some(&track), true);
        assert_eq!(tracker.in_progress_ms(), 10_000);
        tracker.observe(20_000, None, false);
        assert_eq!(tracker.in_progress_ms(), 0);
    }

    #[test]
    fn the_numbers_of_an_artist_come_from_the_plays_with_that_name() {
        let with = |ts, uri: &str, artists: &[&str], ms| Entry { artists: artists.iter().map(|a| a.to_string()).collect(), ..play(ts, uri, "", ms) };
        let entries = vec![
            with(100, "s1", &["Band A"], 60_000),
            with(200, "s1", &["band a "], 60_000),
            with(300, "s2", &["Other", "Band A"], 90_000),
            with(400, "s3", &["Other"], 90_000),
            with(500, "s2", &["Band A"], 30_000),
            with(600, "s2", &["Band A"], 30_000),
        ];
        let s = artist_summary(&entries, " BAND a", 2);
        assert_eq!((s.plays, s.listened_ms), (5, 270_000));
        assert_eq!((s.first, s.last), (Some(100), Some(600)));
        assert_eq!(s.tracks.iter().map(|t| (t.uri.as_str(), t.plays)).collect::<Vec<_>>(), [("s2", 3), ("s1", 2)]);
        assert_eq!(artist_summary(&entries, "Nobody", 3), ArtistSummary::default());
        assert_eq!(artist_summary(&entries, "  ", 3).plays, 0);
    }

    #[test]
    fn the_week_grid_puts_time_on_weekday_and_hour() {
        // 2026-12-02 was a Wednesday.
        let ts = at(2026, 12, 2) + 3600 * 6;
        let summary = summarize(&[play(ts, "a", "x", 60_000)], ts, 0, 0, 5);
        assert_eq!(weekday_index(local_day(ts, 0)), 2);
        assert_eq!(summary.week[2][18], 60_000);
        assert_eq!(summary.week.iter().flatten().sum::<u64>(), 60_000);
        assert_eq!(weekday_index(0), 3, "1970-01-01 was a Thursday");
    }

    #[test]
    fn a_year_review_counts_only_that_year() {
        let entries = vec![
            play(at(2025, 12, 31), "old", "Old Band", 100_000),
            play(at(2026, 1, 1), "a", "Band A", 200_000),
            play(at(2026, 1, 2), "a", "Band A", 200_000),
            play(at(2026, 1, 3), "b", "Band B", 300_000),
            play(at(2026, 3, 9), "a", "Band A", 50_000),
            play(at(2026, 3, 9) + 10, "c", "Old Band", 50_000),
        ];
        assert_eq!(years(&entries, 0), vec![2026, 2025]);
        let r = year_review(&entries, 2026, 0, 3);
        assert_eq!(r.plays, 5);
        assert_eq!(r.listened_ms, 800_000);
        assert_eq!(r.active_days, 4);
        assert_eq!(r.longest_streak, 3, "1 to 3 January");
        assert_eq!(r.busiest_day.unwrap().1, 300_000);
        assert_eq!(r.months[0], 700_000);
        assert_eq!(r.months[2], 100_000);
        assert_eq!(r.artists[0].name, "Band A");
        assert_eq!(r.tracks[0].uri, "a");
        assert_eq!(r.peak_hour, Some(12));
        // Band A and B were new in 2026, Old Band was heard in 2025 already.
        assert_eq!(r.new_artists, Some(2));
        assert_eq!(year_review(&entries, 2024, 0, 3).plays, 0);
    }

    #[test]
    fn new_artists_are_unknown_when_the_history_starts_in_that_year() {
        let entries = vec![play(at(2026, 5, 1), "a", "A", 60_000)];
        assert_eq!(year_review(&entries, 2026, 0, 3).new_artists, None);
    }

    #[test]
    fn every_account_has_its_own_file_and_the_old_one_goes_to_the_first() {
        let dir = std::env::temp_dir().join(format!("cr1tify-history-user-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(user_file(&dir, "pa/s cal"), dir.join("history-pa_s_cal.jsonl"));

        std::fs::write(dir.join("history.jsonl"), "old
").unwrap();
        claim_legacy_file(&dir, "pascal");
        assert!(!dir.join("history.jsonl").exists());
        assert_eq!(std::fs::read_to_string(user_file(&dir, "pascal")).unwrap(), "old
");

        // A second account gets nothing of it, and a file that shows up later is not taken.
        claim_legacy_file(&dir, "other");
        assert!(!user_file(&dir, "other").exists());
        std::fs::write(dir.join("history.jsonl"), "newer
").unwrap();
        claim_legacy_file(&dir, "third");
        assert!(dir.join("history.jsonl").exists() && !user_file(&dir, "third").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn track(uri: &str, artists: &[&str], duration_ms: u64) -> Track {
        let artists: Vec<_> = artists.iter().map(|a| serde_json::json!({ "name": a })).collect();
        serde_json::from_value(serde_json::json!({
            "name": format!("song {uri}"), "uri": uri, "duration_ms": duration_ms, "artists": artists
        }))
        .unwrap()
    }

    fn entry(ts: u64, uri: &str, artists: &[&str], listened_ms: u64) -> Entry {
        Entry {
            ts,
            uri: uri.into(),
            name: format!("song {uri}"),
            artists: artists.iter().map(|a| (*a).to_owned()).collect(),
            album: String::new(),
            duration_ms: 200_000,
            listened_ms,
            image: None,
        }
    }

    #[test]
    fn the_recent_songs_are_newest_first_and_each_song_once() {
        let list = vec![entry(10, "a", &["x"], 60_000), entry(30, "b", &["x"], 60_000), entry(50, "a", &["x"], 60_000), entry(20, "c", &["y"], 60_000)];
        let uris: Vec<&str> = recent(&list, 10).iter().map(|e| e.uri.as_str()).collect();
        assert_eq!(uris, ["a", "b", "c"]);
        assert_eq!(recent(&list, 2).len(), 2);
        assert!(recent(&[], 5).is_empty());
    }

    #[test]
    fn a_song_counts_after_thirty_seconds_of_listening() {
        let mut t = Tracker::default();
        let a = track("a", &["X"], 200_000);
        let b = track("b", &["Y"], 200_000);
        // Observed every 3 seconds while it plays.
        for i in 0..=12 {
            assert!(t.observe(i * 3000, Some(&a), true).is_none());
        }
        // 36 seconds listened. The next song ends the play.
        let done = t.observe(40_000, Some(&b), true).expect("a play");
        assert_eq!(done.uri, "a");
        assert_eq!(done.artists, ["X"]);
        assert!(done.listened_ms >= 30_000);
        assert_eq!(done.ts, 40);
    }

    #[test]
    fn skipped_songs_and_paused_time_do_not_count() {
        let mut t = Tracker::default();
        let a = track("a", &["X"], 200_000);
        let b = track("b", &["X"], 200_000);
        t.observe(0, Some(&a), true);
        t.observe(3000, Some(&a), true);
        // Skipped after about 3 seconds.
        assert!(t.observe(6000, Some(&b), true).is_none());
        // Paused for a long time: no listening is added.
        for i in 2..40 {
            t.observe(i * 3000, Some(&b), false);
        }
        assert!(t.finish(1000).is_none());
    }

    #[test]
    fn a_long_gap_counts_as_one_step_only() {
        let mut t = Tracker::default();
        let a = track("a", &["X"], 200_000);
        t.observe(0, Some(&a), true);
        // The computer slept for an hour.
        t.observe(3_600_000, Some(&a), true);
        assert!(t.finish(1).is_none());
    }

    #[test]
    fn short_songs_count_after_half() {
        let mut t = Tracker::default();
        let a = track("a", &["X"], 20_000);
        for i in 0..=4 {
            t.observe(i * 3000, Some(&a), true);
        }
        assert!(t.finish(1).is_some());
    }

    #[test]
    fn the_file_format_round_trips_and_skips_bad_lines() {
        let e = entry(100, "a", &["X", "Y"], 60_000);
        let text = format!("{}\nnot json\n\n{}\n", serde_json::to_string(&e).unwrap(), serde_json::to_string(&e).unwrap());
        assert_eq!(parse(&text), [e.clone(), e]);
    }

    #[test]
    fn days_and_weekdays() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_424), (2025, 12, 2));
        assert_eq!(weekday(0), "Thu");
        assert_eq!(weekday(20_424), "Tue");
        assert_eq!(local_day(86_399, 0), 0);
        assert_eq!(local_day(86_399, 3600), 1);
        assert_eq!(local_day(0, -3600), -1);
    }

    #[test]
    fn the_summary_counts_plays_hours_streak_and_favorites() {
        let day = 86_400;
        let now = 100 * day + 12 * 3600;
        let entries = vec![
            entry(now - 10, "a", &["X"], 180_000),
            entry(now - 20, "a", &["X"], 120_000),
            entry(now - 30, "b", &["X", "Y"], 60_000),
            entry(now - day, "c", &["Y"], 60_000),
            entry(now - 3 * day, "d", &["Z"], 60_000),
            entry(now - 50 * day, "e", &["Z"], 60_000),
        ];
        let s = summarize(&entries, now, 0, 0, 10);
        assert_eq!(s.plays, 6);
        assert_eq!(s.listened_ms, 540_000);
        // Today and yesterday, then a gap.
        assert_eq!(s.streak, 2);
        assert_eq!(s.days.len(), 14);
        assert_eq!(s.days.last().unwrap(), &(100, 360_000));
        assert_eq!(s.hours[11], 360_000);
        assert_eq!(s.hours[12], 180_000);
        assert_eq!(s.tracks[0].uri, "a");
        assert_eq!(s.tracks[0].plays, 2);
        assert_eq!(s.artists[0].name, "X");
        assert_eq!(s.artists[0].plays, 3);
        // Only the last 7 days.
        let week = summarize(&entries, now, 0, now - 7 * day, 10);
        assert_eq!(week.plays, 5);
        assert_eq!(week.tracks.len(), 4);
        assert_eq!(summarize(&entries, now, 0, 0, 2).tracks.len(), 2);
    }

    #[test]
    fn the_streak_may_end_yesterday() {
        let day = 86_400;
        let now = 100 * day + 3600;
        let s = summarize(&[entry(now - day, "a", &["X"], 60_000)], now, 0, 0, 5);
        assert_eq!(s.streak, 1);
        assert_eq!(summarize(&[], now, 0, 0, 5).streak, 0);
    }

    #[test]
    fn listening_time_reads_well() {
        assert_eq!(format_listening(10_000), "< 1 min");
        assert_eq!(format_listening(45 * 60_000), "45 min");
        assert_eq!(format_listening(120 * 60_000), "2 h");
        assert_eq!(format_listening(200 * 60_000), "3 h 20 min");
    }
}
