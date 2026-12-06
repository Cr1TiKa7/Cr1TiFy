//! The equalizer of the built-in player: ten bands, a preamp, ready made presets and presets
//! of your own that can be saved, changed and deleted.
//!
//! The filters run inside the player page (Web Audio, see [`crate::webplayer`]); this module
//! holds the settings the window edits and the page polls, and stores them on disk:
//! `eq.json` for what is dialed in right now and `eq-presets.json` for your own presets, both
//! in the cr1tify config directory.

use std::{
    fs,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

/// The center frequencies of the ten bands in Hz. The first band is a low shelf, the last one
/// a high shelf, the others are peaking filters.
pub const BANDS: [u32; 10] = [32, 64, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];
/// The most a band or the preamp can move, in dB.
pub const MAX_DB: f32 = 12.0;

/// Gains for the ten bands.
pub type Gains = [f32; 10];

/// What the player applies: whether the equalizer is on, the preamp and the band gains.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    pub enabled: bool,
    pub preamp: f32,
    pub gains: Gains,
    /// The name of the preset these values came from, so the window can show it.
    #[serde(default)]
    pub preset: String,
    /// Loudness balance: 0 is off, 1 to 3 make quiet and loud parts more alike (a compressor
    /// that works on the whole sound, whether the equalizer is on or not).
    #[serde(default)]
    pub leveling: u8,
    /// Keeps peaks from clipping. It is always on while the equalizer is on.
    #[serde(default)]
    pub limiter: bool,
    /// Seconds a song fades out at its end and the next one fades in at its start. 0 is off.
    #[serde(default)]
    pub fade: u8,
}

/// The longest fade the settings allow, in seconds.
pub const MAX_FADE: u8 = 12;

/// The names of the loudness balance steps, indexed by [`Settings::leveling`].
pub const LEVELING: [&str; 4] = ["Off", "Light", "Medium", "Strong"];

impl Default for Settings {
    fn default() -> Self {
        Self { enabled: false, preamp: 0.0, gains: [0.0; 10], preset: "Flat".into(), leveling: 0, limiter: false, fade: 0 }
    }
}

impl Settings {
    /// Brings every value into range, so a hand edited file cannot blow up the sound.
    pub fn clamped(mut self) -> Self {
        fn clamp(v: f32) -> f32 {
            if v.is_finite() { v.clamp(-MAX_DB, MAX_DB) } else { 0.0 }
        }
        self.preamp = clamp(self.preamp);
        self.gains = self.gains.map(clamp);
        self.leveling = self.leveling.min(LEVELING.len() as u8 - 1);
        self.fade = self.fade.min(MAX_FADE);
        self
    }

    /// The values of `preset`, switched on.
    pub fn with_preset(&self, preset: &Preset) -> Self {
        Self { enabled: self.enabled, preamp: preset.preamp, gains: preset.gains, preset: preset.name.clone(), leveling: self.leveling, limiter: self.limiter, fade: self.fade }.clamped()
    }
}

/// A named set of gains.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    pub name: String,
    #[serde(default)]
    pub preamp: f32,
    pub gains: Gains,
}

impl Preset {
    fn built_in(name: &str, preamp: f32, gains: Gains) -> Self {
        Self { name: name.into(), preamp, gains }
    }

    /// Whether `settings` carries exactly this preset's values.
    pub fn matches(&self, settings: &Settings) -> bool {
        self.gains == settings.gains && (self.preamp - settings.preamp).abs() < 0.05
    }
}

/// The presets that come with the program. They cannot be changed or deleted, but they can be
/// the start of a preset of your own.
pub fn built_in_presets() -> Vec<Preset> {
    vec![
        Preset::built_in("Flat", 0.0, [0.0; 10]),
        Preset::built_in("Bass Boost", -3.0, [6.0, 5.0, 4.0, 2.0, 0.5, 0.0, 0.0, 0.0, 0.0, 0.0]),
        Preset::built_in("Treble Boost", -3.0, [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 3.0, 5.0, 6.0, 6.0]),
        Preset::built_in("Vocal", -2.0, [-3.0, -2.0, -1.0, 1.0, 3.0, 4.0, 3.0, 1.0, 0.0, -1.0]),
        Preset::built_in("Rock", -3.0, [4.0, 3.0, 1.5, -1.0, -2.0, -0.5, 1.5, 3.0, 4.0, 4.5]),
        Preset::built_in("Pop", -2.0, [-1.0, 1.0, 3.0, 4.0, 3.0, 0.5, -1.0, -1.0, -0.5, -0.5]),
        Preset::built_in("Electronic", -3.0, [5.0, 4.0, 1.0, 0.0, -2.0, 2.0, 1.0, 1.5, 4.0, 5.0]),
        Preset::built_in("Hip-Hop", -3.0, [5.0, 4.5, 2.0, 3.0, -1.0, -1.0, 1.5, -0.5, 2.0, 3.0]),
        Preset::built_in("Acoustic", -2.0, [4.0, 3.5, 2.5, 0.5, 1.0, 1.0, 2.5, 3.0, 3.0, 2.0]),
        Preset::built_in("Classical", -2.0, [3.0, 2.5, 2.0, 1.5, -0.5, -0.5, 0.0, 1.5, 2.5, 3.0]),
        Preset::built_in("Loudness", -4.0, [6.0, 4.0, 0.0, 0.0, -1.0, 0.0, -0.5, 1.0, 4.0, 2.0]),
        Preset::built_in("Late Night", -2.0, [-2.0, -1.0, 0.0, 1.0, 2.5, 3.0, 2.0, 0.0, -2.0, -4.0]),
    ]
}

/// Whether `name` is usable for a preset of your own: not empty, not taken by a built-in one.
pub fn valid_preset_name(name: &str) -> std::result::Result<String, &'static str> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Give the preset a name");
    }
    if name.chars().count() > 40 {
        return Err("The name is too long");
    }
    if built_in_presets().iter().any(|p| p.name.eq_ignore_ascii_case(name)) {
        return Err("A built-in preset has that name");
    }
    Ok(name.to_owned())
}

/// Where the equalizer files live.
pub fn config_dir() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("cr1tify"))
}

fn read<T: for<'de> Deserialize<'de>>(path: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

fn write<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    // Written next to the target and renamed, so a crash cannot leave half a file.
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(value)?)?;
    fs::rename(&tmp, path).map_err(Error::from)
}

/// The settings saved in `dir`, or the defaults.
pub fn load_settings(dir: &Path) -> Settings {
    read::<Settings>(&dir.join("eq.json")).unwrap_or_default().clamped()
}

pub fn save_settings(dir: &Path, settings: &Settings) -> Result<()> {
    write(&dir.join("eq.json"), settings)
}

/// Your own presets saved in `dir`. Entries with a taken or bad name are dropped.
pub fn load_user_presets(dir: &Path) -> Vec<Preset> {
    let mut seen: Vec<String> = Vec::new();
    read::<Vec<Preset>>(&dir.join("eq-presets.json"))
        .unwrap_or_default()
        .into_iter()
        .filter_map(|p| {
            let name = valid_preset_name(&p.name).ok()?;
            if seen.iter().any(|s| s.eq_ignore_ascii_case(&name)) {
                return None;
            }
            seen.push(name.clone());
            let settings = Settings { gains: p.gains, preamp: p.preamp, ..Settings::default() }.clamped();
            Some(Preset { name, preamp: settings.preamp, gains: settings.gains })
        })
        .collect()
}

pub fn save_user_presets(dir: &Path, presets: &[Preset]) -> Result<()> {
    write(&dir.join("eq-presets.json"), &presets)
}

/// Saves the current values as the preset `name`, replacing one of your own with that name.
pub fn upsert_preset(presets: &mut Vec<Preset>, name: &str, settings: &Settings) -> std::result::Result<(), &'static str> {
    let name = valid_preset_name(name)?;
    let preset = Preset { name: name.clone(), preamp: settings.preamp, gains: settings.gains };
    match presets.iter_mut().find(|p| p.name.eq_ignore_ascii_case(&name)) {
        Some(existing) => *existing = preset,
        None => presets.push(preset),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cr1tify-eq-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn built_in_presets_are_unique_and_in_range() {
        let presets = built_in_presets();
        assert!(presets.len() >= 10 && presets[0].name == "Flat" && presets[0].gains == [0.0; 10]);
        for (i, p) in presets.iter().enumerate() {
            assert!(p.gains.iter().chain([&p.preamp]).all(|g| g.abs() <= MAX_DB), "{} out of range", p.name);
            assert!(presets.iter().skip(i + 1).all(|o| !o.name.eq_ignore_ascii_case(&p.name)), "{} twice", p.name);
            // A boost needs headroom, or the signal clips.
            let loudest = p.gains.iter().cloned().fold(0.0f32, f32::max);
            assert!(p.preamp <= 0.0 && (loudest == 0.0 || p.preamp < 0.0), "{} has no headroom", p.name);
        }
    }

    #[test]
    fn settings_are_clamped_and_cleaned() {
        let s = Settings { enabled: true, preamp: 40.0, gains: [99.0, -99.0, f32::NAN, f32::INFINITY, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0], preset: "x".into(), leveling: 9, fade: 99, ..Settings::default() }.clamped();
        assert_eq!((s.leveling, s.fade), (3, MAX_FADE));
        assert_eq!((s.preamp, s.gains[0], s.gains[1], s.gains[2], s.gains[3], s.gains[4]), (12.0, 12.0, -12.0, 0.0, 0.0, 1.0));
    }

    #[test]
    fn names_are_checked() {
        assert_eq!(valid_preset_name("  Mine  "), Ok("Mine".into()));
        assert!(valid_preset_name("   ").is_err());
        assert!(valid_preset_name("flat").is_err(), "case insensitive clash with a built-in one");
        assert!(valid_preset_name(&"x".repeat(41)).is_err());
    }

    #[test]
    fn user_presets_are_saved_replaced_and_reloaded() {
        let dir = temp_dir("presets");
        let settings = Settings { enabled: true, preamp: -2.0, gains: [1.0; 10], preset: String::new(), ..Settings::default() };
        let mut presets = Vec::new();
        upsert_preset(&mut presets, "Mine", &settings).unwrap();
        let louder = Settings { gains: [3.0; 10], ..settings.clone() };
        upsert_preset(&mut presets, "mine", &louder).unwrap();
        assert_eq!(presets.len(), 1, "same name replaces");
        assert_eq!(presets[0].gains, [3.0; 10]);
        assert!(upsert_preset(&mut presets, "Rock", &settings).is_err());
        save_user_presets(&dir, &presets).unwrap();
        assert_eq!(load_user_presets(&dir), presets);
        assert!(!dir.join("eq-presets.json.tmp").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn bad_files_give_defaults_and_bad_entries_are_dropped() {
        let dir = temp_dir("bad");
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(load_settings(&dir), Settings::default());
        fs::write(dir.join("eq.json"), "not json").unwrap();
        assert_eq!(load_settings(&dir), Settings::default());
        fs::write(
            dir.join("eq-presets.json"),
            r#"[{"name":"Ok","gains":[1,1,1,1,1,1,1,1,1,1]},{"name":"Flat","gains":[0,0,0,0,0,0,0,0,0,0]},{"name":"ok","gains":[2,2,2,2,2,2,2,2,2,2]},{"name":"Wild","gains":[50,0,0,0,0,0,0,0,0,0]}]"#,
        )
        .unwrap();
        let presets = load_user_presets(&dir);
        let names: Vec<&str> = presets.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Ok", "Wild"]);
        assert_eq!(presets[1].gains[0], 12.0);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn old_files_without_the_new_fields_still_load_and_presets_keep_them() {
        let dir = temp_dir("old");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("eq.json"), r#"{"enabled":true,"preamp":-1.0,"gains":[1,1,1,1,1,1,1,1,1,1],"preset":"Rock"}"#).unwrap();
        let s = load_settings(&dir);
        assert!(s.enabled && s.leveling == 0 && !s.limiter && s.fade == 0);
        let balanced = Settings { leveling: 2, limiter: true, fade: 5, ..s };
        let flat = built_in_presets().remove(0);
        let after = balanced.with_preset(&flat);
        assert_eq!((after.leveling, after.limiter, after.fade), (2, true, 5), "a preset changes the tone, not the balance or the fade");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn settings_round_trip_and_match_presets() {
        let dir = temp_dir("settings");
        let rock = built_in_presets().into_iter().find(|p| p.name == "Rock").unwrap();
        let s = Settings { enabled: true, ..Settings::default() }.with_preset(&rock);
        assert!(rock.matches(&s));
        save_settings(&dir, &s).unwrap();
        assert_eq!(load_settings(&dir), s);
        let tweaked = Settings { gains: { let mut g = s.gains; g[3] += 1.0; g }, ..s.clone() };
        assert!(!rock.matches(&tweaked));
        fs::remove_dir_all(&dir).unwrap();
    }
}
