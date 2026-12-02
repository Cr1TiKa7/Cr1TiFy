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

/// "3 h 20 min", "45 min", "less than a minute".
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
