//! The visualizer of the Now Playing page: bars that follow the sound of the built-in
//! player. The player page measures the spectrum (see [`crate::webplayer::spectrum`]) while
//! the window asks for it. Sound from another device (the Spotify app, a phone) has no
//! spectrum, the bars then sink and stay down.

use serde::{Deserialize, Serialize};

use super::*;
use crate::webplayer::{self, SPECTRUM_BINS};

/// The shape the spectrum is drawn in.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub(super) enum Kind {
    #[default]
    Bars,
    /// Bars with a cap that stays up a moment and then falls.
    Peaks,
    /// Bars made of separate blocks, like an old hi-fi display.
    Blocks,
    /// Bars that grow up and down from a line in the middle.
    Mirror,
    /// Bass in the middle, the highs towards both sides.
    Center,
    Line,
    Area,
    Dots,
}

impl Kind {
    pub(super) const ALL: [Kind; 8] = [Kind::Bars, Kind::Peaks, Kind::Blocks, Kind::Mirror, Kind::Center, Kind::Line, Kind::Area, Kind::Dots];

    pub(super) fn label(self) -> &'static str {
        match self {
            Kind::Bars => "Bars",
            Kind::Peaks => "Bars with peaks",
            Kind::Blocks => "Blocks",
            Kind::Mirror => "Mirrored bars",
            Kind::Center => "From the center",
            Kind::Line => "Line",
            Kind::Area => "Filled area",
            Kind::Dots => "Dots",
        }
    }
}

/// Where the color of the visualizer comes from.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub(super) enum Tint {
    #[default]
    Accent,
    /// The main color of the cover of the playing song.
    Cover,
    /// Every bar has its own hue, from low to high pitch.
    Rainbow,
    Custom,
}

impl Tint {
    pub(super) const ALL: [Tint; 4] = [Tint::Accent, Tint::Cover, Tint::Rainbow, Tint::Custom];

    pub(super) fn label(self) -> &'static str {
        match self {
            Tint::Accent => "Theme color",
            Tint::Cover => "Cover color",
            Tint::Rainbow => "Rainbow",
            Tint::Custom => "Own color",
        }
    }
}

/// How the visualizer looks. Saved as a whole, a missing field takes its default.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Style {
    pub kind: Kind,
    pub tint: Tint,
    pub custom: [u8; 3],
    /// How tall the band is, as a part of the page.
    pub height: f32,
    pub opacity: f32,
    /// How slowly a bar sinks: 0.5 is quick, 0.95 is lazy.
    pub fall: f32,
    /// The empty part of the space of one bar.
    pub gap: f32,
    /// How many bars there are (the measured spectrum is stretched or squeezed to it).
    pub bars: usize,
}

/// The fewest and the most bars.
pub(super) const BARS: std::ops::RangeInclusive<usize> = 12..=96;

impl Default for Style {
    fn default() -> Self {
        Self { kind: Kind::Bars, tint: Tint::Accent, custom: [29, 185, 84], height: 0.24, opacity: 0.5, fall: 0.82, gap: 0.36, bars: SPECTRUM_BINS }
    }
}

impl Style {
    /// The values brought into the range the drawing can use (a file may hold anything).
    pub(super) fn clamped(mut self) -> Self {
        let fix = |v: f32, lo: f32, hi: f32, default: f32| if v.is_finite() { v.clamp(lo, hi) } else { default };
        self.height = fix(self.height, 0.08, 0.6, 0.24);
        self.opacity = fix(self.opacity, 0.1, 1.0, 0.5);
        self.fall = fix(self.fall, 0.5, 0.95, 0.82);
        self.gap = fix(self.gap, 0.0, 0.7, 0.36);
        self.bars = self.bars.clamp(*BARS.start(), *BARS.end());
        self
    }
}

fn style_file() -> Option<std::path::PathBuf> {
    crate::equalizer::config_dir().map(|d| d.join("gui-visualizer-style.json"))
}

pub(super) fn load_style() -> Style {
    style_file().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| serde_json::from_str::<Style>(&t).ok()).unwrap_or_default().clamped()
}

pub(super) fn save_style(style: &Style) {
    if cfg!(test) {
        return;
    }
    if let Some(path) = style_file() {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(text) = serde_json::to_string(style) {
            let _ = std::fs::write(path, text);
        }
    }
}

/// Moves the bars towards the new spectrum: up at once, down slowly (`fall` is how slowly).
/// Without a spectrum they all sink.
pub(super) fn step(levels: &mut [f32; SPECTRUM_BINS], raw: Option<&[u8; SPECTRUM_BINS]>, fall: f32) {
    for (i, level) in levels.iter_mut().enumerate() {
        let target = raw.map_or(0.0, |r| r[i] as f32 / 255.0);
        *level = if target > *level { target } else { *level * fall + target * (1.0 - fall) };
    }
}

/// How fast a cap falls per frame once its bar has left it behind.
const CAP_FALL: f32 = 0.012;

/// Raises the caps with the bars and lets them fall slowly.
pub(super) fn hold_peaks(peaks: &mut [f32; SPECTRUM_BINS], levels: &[f32; SPECTRUM_BINS]) {
    for (peak, level) in peaks.iter_mut().zip(levels) {
        *peak = if level > peak { *level } else { (*peak - CAP_FALL).max(*level) };
    }
}

/// The bar of `n` that the `k`th place shows when the highs go to both sides.
fn center_bin(k: usize, n: usize) -> usize {
    (2 * k as i32 - (n as i32 - 1)).unsigned_abs() as usize / 2
}

/// The spectrum as `n` bars: with fewer bars than measured ones, the neighbors are averaged,
/// with more, the bars in between are interpolated.
pub(super) fn resample(bins: &[f32; SPECTRUM_BINS], n: usize) -> Vec<f32> {
    let m = SPECTRUM_BINS;
    (0..n)
        .map(|i| {
            if n >= m {
                let pos = ((i as f32 + 0.5) / n as f32 * m as f32 - 0.5).clamp(0.0, (m - 1) as f32);
                let (lo, t) = (pos.floor() as usize, pos.fract());
                let hi = (lo + 1).min(m - 1);
                bins[lo] * (1.0 - t) + bins[hi] * t
            } else {
                let (lo, hi) = (i * m / n, ((i + 1) * m / n).max(i * m / n + 1));
                bins[lo..hi].iter().sum::<f32>() / (hi - lo) as f32
            }
        })
        .collect()
}

/// A color from the hue (0 to 1) at full strength.
fn hue(h: f32) -> Color32 {
    let h = h.rem_euclid(1.0) * 6.0;
    let (s, v) = (0.7_f32, 1.0_f32);
    let (i, f) = (h.floor() as i32, h.fract());
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
    let (r, g, b) = match i {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    Color32::from_rgb((r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8)
}

/// The color of bar `i` at `level`: louder is stronger.
fn color_at(style: &Style, base: Color32, i: usize, level: f32) -> Color32 {
    let c = if style.tint == Tint::Rainbow { hue(i as f32 / style.bars.max(1) as f32 * 0.85) } else { base };
    c.gamma_multiply((style.opacity * (0.4 + 0.6 * level)).clamp(0.0, 1.0))
}

/// A slight curve makes the quiet bars readable.
fn curved(level: f32, height: f32) -> f32 {
    level.powf(0.8) * height
}

/// Draws the spectrum along the bottom of `rect`.
pub(super) fn paint(painter: &egui::Painter, style: &Style, levels: &[f32; SPECTRUM_BINS], peaks: &[f32; SPECTRUM_BINS], rect: Rect, base: Color32) {
    let n = style.bars.clamp(*BARS.start(), *BARS.end());
    let (levels, peaks) = (resample(levels, n), resample(peaks, n));
    let height = (rect.height() * style.height).max(8.0);
    let slot = rect.width() / n as f32;
    let width = (slot * (1.0 - style.gap)).max(1.0);
    let x_of = |k: usize| rect.left() + slot * k as f32 + (slot - width) / 2.0;
    let bottom = rect.bottom();
    match style.kind {
        Kind::Bars | Kind::Peaks | Kind::Center => {
            for k in 0..n {
                let bin = if style.kind == Kind::Center { center_bin(k, n) } else { k };
                let level = levels[bin];
                let h = curved(level, height).max(2.0);
                let x = x_of(k);
                painter.rect_filled(Rect::from_min_max(pos2(x, bottom - h), pos2(x + width, bottom)), (width / 2.0).min(3.0), color_at(style, base, k, level));
                if style.kind == Kind::Peaks {
                    let y = bottom - curved(peaks[bin], height).max(2.0) - 6.0;
                    painter.rect_filled(Rect::from_min_max(pos2(x, y - 3.0), pos2(x + width, y)), 1.5, color_at(style, base, k, 1.0));
                }
            }
        }
        Kind::Blocks => {
            let (block, space) = (6.0, 3.0);
            for (k, &level) in levels.iter().enumerate() {
                let count = (curved(level, height) / (block + space)).round() as usize;
                for n in 0..count.max(1) {
                    let y = bottom - (n as f32 + 1.0) * (block + space) + space;
                    // The higher a block, the stronger it shines.
                    let strength = 0.5 + 0.5 * n as f32 / (height / (block + space)).max(1.0);
                    let color = color_at(style, base, k, level).gamma_multiply(strength.min(1.0));
                    painter.rect_filled(Rect::from_min_max(pos2(x_of(k), y), pos2(x_of(k) + width, y + block)), 1.5, color);
                }
            }
        }
        Kind::Mirror => {
            let mid = bottom - height / 2.0;
            for (k, &level) in levels.iter().enumerate() {
                let h = (curved(level, height) / 2.0).max(1.0);
                let x = x_of(k);
                painter.rect_filled(Rect::from_min_max(pos2(x, mid - h), pos2(x + width, mid + h)), (width / 2.0).min(3.0), color_at(style, base, k, level));
            }
        }
        Kind::Line | Kind::Area => {
            let point = |k: usize| pos2(rect.left() + slot * (k as f32 + 0.5), bottom - curved(levels[k], height).max(2.0));
            if style.kind == Kind::Area {
                let mut mesh = egui::epaint::Mesh::default();
                for k in 0..n - 1 {
                    let (a, b) = (point(k), point(k + 1));
                    let top_a = color_at(style, base, k, levels[k]);
                    let top_b = color_at(style, base, k + 1, levels[k + 1]);
                    let i = mesh.vertices.len() as u32;
                    mesh.colored_vertex(a, top_a);
                    mesh.colored_vertex(b, top_b);
                    mesh.colored_vertex(pos2(b.x, bottom), top_b.gamma_multiply(0.08));
                    mesh.colored_vertex(pos2(a.x, bottom), top_a.gamma_multiply(0.08));
                    mesh.add_triangle(i, i + 1, i + 2);
                    mesh.add_triangle(i, i + 2, i + 3);
                }
                painter.add(egui::Shape::mesh(mesh));
            }
            for k in 0..n - 1 {
                let level = (levels[k] + levels[k + 1]) / 2.0;
                let color = color_at(style, base, k, level.max(0.5)).gamma_multiply(1.6);
                painter.line_segment([point(k), point(k + 1)], Stroke::new(2.5, color));
            }
        }
        Kind::Dots => {
            let radius = (width / 2.0).clamp(1.5, 6.0);
            let pitch = radius * 2.6;
            for (k, &level) in levels.iter().enumerate() {
                let count = ((curved(level, height) / pitch).round() as usize).clamp(1, 60);
                for n in 0..count {
                    painter.circle_filled(pos2(x_of(k) + width / 2.0, bottom - radius - n as f32 * pitch), radius, color_at(style, base, k, level));
                }
            }
        }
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
    /// Draws the spectrum along the bottom of `rect` and keeps it moving. Call it before the
    /// rest of the page, which is painted over it.
    pub(super) fn draw_visualizer(&mut self, ui: &mut egui::Ui, rect: Rect, accent: Color32) {
        if !self.viz_on {
            return;
        }
        webplayer::want_spectrum();
        let raw = if self.app.is_playing() { webplayer::spectrum() } else { None };
        let style = self.viz_style;
        step(&mut self.viz_levels, raw.as_ref(), style.fall);
        hold_peaks(&mut self.viz_peaks, &self.viz_levels);
        let moving = self.viz_levels.iter().any(|l| *l > 0.004) || self.viz_peaks.iter().any(|l| *l > 0.004);
        if self.app.is_playing() || moving {
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }
        let base = match style.tint {
            Tint::Cover => self.cover_palette.as_ref().map_or(accent, |(_, p)| p.accent),
            Tint::Custom => Color32::from_rgb(style.custom[0], style.custom[1], style.custom[2]),
            Tint::Accent | Tint::Rainbow => accent,
        };
        paint(ui.painter(), &style, &self.viz_levels, &self.viz_peaks, rect, base);
    }

    /// The window with the choices for the visualizer, opened from the Now Playing page.
    pub(super) fn draw_viz_panel(&mut self, ctx: &egui::Context) {
        if !self.viz_panel {
            return;
        }
        let mut open = true;
        let before = (self.viz_style, self.viz_on);
        let mut style = self.viz_style;
        let mut on = self.viz_on;
        egui::Window::new("Visualizer")
            .id(egui::Id::NULL.with("viz panel"))
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .anchor(Align2::RIGHT_TOP, [-16.0, 54.0])
            .show(ctx, |ui| {
                ui.checkbox(&mut on, "Show the visualizer").on_hover_text("It follows the sound of the built-in player");
                ui.add_enabled_ui(on, |ui| {
                    egui::Grid::new("viz grid").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                        ui.label("Style");
                        egui::ComboBox::from_id_salt("viz kind").selected_text(style.kind.label()).show_ui(ui, |ui| {
                            for kind in Kind::ALL {
                                ui.selectable_value(&mut style.kind, kind, kind.label());
                            }
                        });
                        ui.end_row();
                        ui.label("Color");
                        ui.horizontal(|ui| {
                            egui::ComboBox::from_id_salt("viz tint").selected_text(style.tint.label()).show_ui(ui, |ui| {
                                for tint in Tint::ALL {
                                    ui.selectable_value(&mut style.tint, tint, tint.label());
                                }
                            });
                            if style.tint == Tint::Custom {
                                ui.color_edit_button_srgb(&mut style.custom);
                            }
                        });
                        ui.end_row();
                        ui.label("Height");
                        ui.add(egui::Slider::new(&mut style.height, 0.08..=0.6).show_value(false));
                        ui.end_row();
                        ui.label("Strength");
                        ui.add(egui::Slider::new(&mut style.opacity, 0.1..=1.0).show_value(false));
                        ui.end_row();
                        ui.label("Fall");
                        ui.add(egui::Slider::new(&mut style.fall, 0.5..=0.95).show_value(false)).on_hover_text("Quick on the left, lazy on the right");
                        ui.end_row();
                        ui.label("Bars");
                        ui.add(egui::Slider::new(&mut style.bars, BARS).integer());
                        ui.end_row();
                        ui.label("Gap");
                        ui.add(egui::Slider::new(&mut style.gap, 0.0..=0.7).show_value(false));
                        ui.end_row();
                    });
                    if ui.button("Reset").clicked() {
                        style = Style::default();
                    }
                });
            });
        self.viz_style = style.clamped();
        self.viz_on = on;
        if (self.viz_style, self.viz_on) != before {
            save_style(&self.viz_style);
            save_on(self.viz_on);
        }
        if !open {
            self.viz_panel = false;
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
        step(&mut levels, Some(&raw), 0.82);
        assert_eq!(levels[3], 1.0);
        assert_eq!(levels[4], 0.0);
        step(&mut levels, None, 0.82);
        assert!(levels[3] < 1.0 && levels[3] > 0.7, "falls slowly");
        for _ in 0..60 {
            step(&mut levels, None, 0.82);
        }
        assert!(levels[3] < 0.001, "and ends at the bottom");
        // A quicker fall sinks faster than a lazy one.
        let (mut quick, mut lazy) = ([1.0; SPECTRUM_BINS], [1.0; SPECTRUM_BINS]);
        step(&mut quick, None, 0.5);
        step(&mut lazy, None, 0.95);
        assert!(quick[0] < lazy[0]);
    }

    #[test]
    fn a_cap_stays_with_the_peak_and_falls_after_it() {
        let mut peaks = [0.0; SPECTRUM_BINS];
        let mut levels = [0.0; SPECTRUM_BINS];
        levels[2] = 0.9;
        hold_peaks(&mut peaks, &levels);
        assert_eq!(peaks[2], 0.9);
        levels[2] = 0.1;
        hold_peaks(&mut peaks, &levels);
        assert!(peaks[2] < 0.9 && peaks[2] > 0.85, "falls slowly");
        for _ in 0..200 {
            hold_peaks(&mut peaks, &levels);
        }
        assert_eq!(peaks[2], 0.1, "and stops at the bar");
    }

    #[test]
    fn the_center_layout_puts_the_bass_in_the_middle_and_is_symmetric() {
        for n in [12, 48, 95, 96] {
            assert_eq!(center_bin(n / 2, n), 0, "{n}");
            assert_eq!(center_bin(0, n), (n - 1) / 2, "{n}");
            for k in 0..n {
                assert_eq!(center_bin(k, n), center_bin(n - 1 - k, n));
            }
        }
    }

    #[test]
    fn the_style_survives_a_round_trip_and_odd_files_are_made_usable() {
        let style = Style { kind: Kind::Area, tint: Tint::Custom, custom: [1, 2, 3], height: 0.3, opacity: 0.7, fall: 0.6, gap: 0.1, bars: 30 };
        let text = serde_json::to_string(&style).unwrap();
        assert_eq!(serde_json::from_str::<Style>(&text).unwrap(), style);
        assert_eq!(serde_json::from_str::<Style>("{}").unwrap(), Style::default());
        assert_eq!(serde_json::from_str::<Style>(r#"{"kind":"Dots"}"#).unwrap().kind, Kind::Dots);
        let wild = Style { height: 9.0, opacity: -1.0, fall: f32::NAN, gap: 5.0, bars: 5000, ..Style::default() }.clamped();
        assert_eq!((wild.height, wild.opacity, wild.fall, wild.gap, wild.bars), (0.6, 0.1, 0.82, 0.7, 96));
        assert_eq!(Style { bars: 0, ..Style::default() }.clamped().bars, 12);
        assert_eq!(Style::default().clamped(), Style::default());
    }

    #[test]
    fn the_spectrum_is_squeezed_or_stretched_to_the_number_of_bars() {
        let mut bins = [0.0; SPECTRUM_BINS];
        bins[0] = 1.0;
        bins[1] = 1.0;
        let few = resample(&bins, 12);
        assert_eq!(few.len(), 12);
        assert_eq!(few[0], 0.5, "four measured bars are averaged into the first one: {few:?}");
        assert!(few[1..].iter().all(|l| *l == 0.0));
        let same = resample(&bins, SPECTRUM_BINS);
        assert_eq!(same.as_slice(), bins.as_slice());
        let many = resample(&[0.5; SPECTRUM_BINS], 96);
        assert_eq!(many.len(), 96);
        assert!(many.iter().all(|l| (*l - 0.5).abs() < 1e-6));
        let ramp: [f32; SPECTRUM_BINS] = std::array::from_fn(|i| i as f32 / 47.0);
        let up = resample(&ramp, 96);
        assert!(up.windows(2).all(|w| w[0] <= w[1]), "stays smooth and in order");
    }

    #[test]
    fn every_shape_and_color_paints_for_silence_and_for_full_sound() {
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 600.0));
        for levels in [[0.0; SPECTRUM_BINS], [1.0; SPECTRUM_BINS], std::array::from_fn(|i| i as f32 / SPECTRUM_BINS as f32)] {
            for kind in Kind::ALL {
                for tint in Tint::ALL {
                    for bars in [12, 48, 96] {
                    let style = Style { kind, tint, bars, ..Style::default() };
                    let mut output = ctx.run_ui(Default::default(), |ui| {
                        paint(ui.painter(), &style, &levels, &levels, rect, Color32::WHITE);
                    });
                    output.textures_delta.clear();
                    assert!(!output.shapes.is_empty(), "{kind:?}");
                    }
                }
            }
        }
    }
}
