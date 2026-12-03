//! The visualizer of the Now Playing page: bars that follow the sound of the built-in
//! player. The player page measures the spectrum (see [`crate::webplayer::spectrum`]) while
//! the window asks for it. Sound from another device (the Spotify app, a phone) has no
//! spectrum, the bars then sink and stay down.

use super::*;
use crate::webplayer::{self, SPECTRUM_BINS};

/// How fast a bar falls per frame: it jumps up with the sound and sinks slowly.
const FALL: f32 = 0.82;
/// How tall the band of bars is at most.
const HEIGHT: f32 = 150.0;

/// Moves the bars towards the new spectrum: up at once, down slowly. Without a spectrum
/// they all sink.
pub(super) fn step(levels: &mut [f32; SPECTRUM_BINS], raw: Option<&[u8; SPECTRUM_BINS]>) {
    for (i, level) in levels.iter_mut().enumerate() {
        let target = raw.map_or(0.0, |r| r[i] as f32 / 255.0);
        *level = if target > *level { target } else { *level * FALL + target * (1.0 - FALL) };
    }
}

/// Where the settings of the visualizer are kept.
fn file() -> Option<std::path::PathBuf> {
    crate::equalizer::config_dir().map(|d| d.join("gui-visualizer.txt"))
}

/// Whether the visualizer is switched on (it is, until the user switches it off).
pub(super) fn load_on() -> bool {
    file().and_then(|p| std::fs::read_to_string(p).ok()).is_none_or(|t| t.trim() != "off")
}

pub(super) fn save_on(on: bool) {
    if cfg!(test) {
        return;
    }
    if let Some(path) = file() {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, if on { "on" } else { "off" });
    }
}

impl GuiApp {
    /// Draws the bars along the bottom of `rect` and keeps them moving. Call it before the
    /// rest of the page, which is painted over the bars.
    pub(super) fn draw_visualizer(&mut self, ui: &mut egui::Ui, rect: Rect, color: Color32) {
        if !self.viz_on {
            return;
        }
        webplayer::want_spectrum();
        let raw = if self.app.is_playing() { webplayer::spectrum() } else { None };
        step(&mut self.viz_levels, raw.as_ref());
        let moving = self.viz_levels.iter().any(|l| *l > 0.004);
        if self.app.is_playing() || moving {
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }
        let height = HEIGHT.min(rect.height() * 0.4);
        let slot = rect.width() / SPECTRUM_BINS as f32;
        let painter = ui.painter();
        for (i, level) in self.viz_levels.iter().enumerate() {
            // A slight curve makes the quiet bars readable.
            let h = (level.powf(0.8) * height).max(2.0);
            let x = rect.left() + slot * i as f32;
            let bar = Rect::from_min_max(pos2(x + slot * 0.18, rect.bottom() - h), pos2(x + slot * 0.82, rect.bottom()));
            painter.rect_filled(bar, 3.0, color.gamma_multiply(0.18 + 0.32 * level));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bars_jump_up_with_the_sound_and_sink_without_it() {
        let mut levels = [0.0; SPECTRUM_BINS];
        let mut raw = [0u8; SPECTRUM_BINS];
        raw[3] = 255;
        step(&mut levels, Some(&raw));
        assert_eq!(levels[3], 1.0);
        assert_eq!(levels[4], 0.0);
        step(&mut levels, None);
        assert!(levels[3] < 1.0 && levels[3] > 0.7, "falls slowly");
        for _ in 0..60 {
            step(&mut levels, None);
        }
        assert!(levels[3] < 0.001, "and ends at the bottom");
    }
}
