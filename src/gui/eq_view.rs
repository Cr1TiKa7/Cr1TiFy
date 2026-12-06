//! The equalizer section of the settings window: on/off, a preset list, ten band sliders and
//! a preamp, and saving, changing and deleting presets of your own. The values go to the
//! player page through [`crate::webplayer::SharedEq`]; they are written to disk shortly after
//! the last change.

use super::*;
use crate::equalizer::{self, BANDS, LEVELING, MAX_DB, Preset, Settings};

/// How long after the last change the values are written to disk.
const SAVE_AFTER: Duration = Duration::from_millis(600);

/// "32", "1k", "16k".
fn band_label(hz: u32) -> String {
    if hz >= 1000 { format!("{}k", hz / 1000) } else { hz.to_string() }
}

/// "Off" or "5 s", for the slider of the fade.
pub(super) fn fade_text(value: f64, _: std::ops::RangeInclusive<usize>) -> String {
    if value < 0.5 { "Off".into() } else { format!("{value:.0} s") }
}

fn gain_label(db: f32) -> String {
    if db.abs() < 0.05 { "0".into() } else { format!("{db:+.1}") }
}

impl GuiApp {
    pub(super) fn eq_settings(&self) -> Settings {
        self.eq.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub(super) fn set_eq_settings(&mut self, settings: Settings) {
        *self.eq.lock().unwrap_or_else(|e| e.into_inner()) = settings;
        self.eq_dirty = Some(Instant::now());
    }

    /// Every preset by name: the built-in ones, then your own.
    pub(super) fn all_presets(&self) -> Vec<(Preset, bool)> {
        equalizer::built_in_presets()
            .into_iter()
            .map(|p| (p, false))
            .chain(self.eq_presets.iter().cloned().map(|p| (p, true)))
            .collect()
    }

    /// Writes the values to disk once they have been left alone for a moment.
    pub(super) fn flush_eq(&mut self) {
        let Some(since) = self.eq_dirty else { return };
        if since.elapsed() < SAVE_AFTER {
            return;
        }
        self.eq_dirty = None;
        if let Some(dir) = &self.eq_dir
            && let Err(e) = equalizer::save_settings(dir, &self.eq_settings())
        {
            let _ = self.tx.send(Msg::Error(format!("Cannot save the equalizer: {e}")));
        }
    }

    fn save_presets(&mut self) {
        if let Some(dir) = &self.eq_dir
            && let Err(e) = equalizer::save_user_presets(dir, &self.eq_presets)
        {
            let _ = self.tx.send(Msg::Error(format!("Cannot save the presets: {e}")));
        }
    }

    /// Saves the dialed in values as the preset `name` (a new one, or one of your own with that name).
    pub(super) fn save_preset_as(&mut self, name: &str) -> std::result::Result<(), &'static str> {
        let mut settings = self.eq_settings();
        equalizer::upsert_preset(&mut self.eq_presets, name, &settings)?;
        settings.preset = equalizer::valid_preset_name(name)?;
        self.set_eq_settings(settings);
        self.save_presets();
        Ok(())
    }

    pub(super) fn delete_preset(&mut self, name: &str) {
        self.eq_presets.retain(|p| p.name != name);
        self.save_presets();
        let mut settings = self.eq_settings();
        if settings.preset == name {
            settings.preset = "Custom".into();
            self.set_eq_settings(settings);
        }
    }

    pub(super) fn draw_equalizer(&mut self, ui: &mut egui::Ui) {
        let mut settings = self.eq_settings();
        let before = settings.clone();
        let presets = self.all_presets();
        let current = presets.iter().find(|(p, _)| p.name == settings.preset).cloned();
        let modified = current.as_ref().is_none_or(|(p, _)| !p.matches(&settings));
        let shown = match &current {
            Some((p, _)) if !modified => p.name.clone(),
            Some((p, _)) => format!("{} (changed)", p.name),
            None => "Custom".to_owned(),
        };
        let muted = self.theme.color(&["muted"], Color32::GRAY);

        // Loudness balance and limiter work on their own, the equalizer does not have to be on.
        ui.horizontal(|ui| {
            ui.label("Loudness balance");
            egui::ComboBox::from_id_salt("leveling").selected_text(LEVELING[settings.leveling as usize]).width(90.0).show_ui(ui, |ui| {
                for (level, name) in LEVELING.iter().enumerate() {
                    if ui.selectable_label(settings.leveling as usize == level, *name).clicked() {
                        settings.leveling = level as u8;
                        ui.close();
                    }
                }
            });
            ui.add_space(8.0);
            ui.checkbox(&mut settings.limiter, "Limiter").on_hover_text("Keeps loud peaks from clipping");
        });
        ui.label(rich("Loudness balance evens out quiet and loud parts, for late evenings or a noisy room.", 11.0, muted));
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label("Fade between songs");
            ui.add(egui::Slider::new(&mut settings.fade, 0..=equalizer::MAX_FADE).custom_formatter(fade_text).clamping(egui::SliderClamping::Always));
        });
        ui.label(rich("A song fades out at its end and the next one fades in. They do not play over each other: the player of Spotify only plays one song at a time.", 11.0, muted));
        ui.add_space(10.0);

        ui.horizontal(|ui| {
            ui.checkbox(&mut settings.enabled, "Equalizer");
            ui.add_space(8.0);
            egui::ComboBox::from_id_salt("eq preset").selected_text(shown).width(190.0).show_ui(ui, |ui| {
                for (n, (preset, own)) in presets.iter().enumerate() {
                    if n > 0 && *own && !presets[n - 1].1 {
                        ui.separator();
                    }
                    let label = if *own { format!("{} (mine)", preset.name) } else { preset.name.clone() };
                    if ui.selectable_label(settings.preset == preset.name && !modified, label).clicked() {
                        settings = settings.with_preset(preset);
                        self.eq_message = None;
                        ui.close();
                    }
                }
            });
            if ui.button("Reset").on_hover_text("Back to flat").clicked() {
                let flat = equalizer::built_in_presets().remove(0);
                settings = settings.with_preset(&flat);
            }
        });

        ui.add_space(6.0);
        ui.add_enabled_ui(settings.enabled, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().slider_width = 120.0;
                ui.spacing_mut().item_spacing.x = 6.0;
                let column = |ui: &mut egui::Ui, value: &mut f32, top: String, bottom: String| {
                    ui.vertical(|ui| {
                        ui.set_width(40.0);
                        ui.vertical_centered(|ui| {
                            ui.label(rich(top, 11.0, muted));
                            ui.add(egui::Slider::new(value, -MAX_DB..=MAX_DB).vertical().show_value(false).step_by(0.5));
                            ui.label(rich(bottom, 11.0, muted));
                        });
                    });
                };
                let top = gain_label(settings.preamp);
                column(ui, &mut settings.preamp, top, "Pre".into());
                ui.separator();
                for (i, hz) in BANDS.iter().enumerate() {
                    let top = gain_label(settings.gains[i]);
                    column(ui, &mut settings.gains[i], top, band_label(*hz));
                }
            });
        });

        // Presets of your own.
        ui.add_space(6.0);
        let own_selected = current.as_ref().is_some_and(|(_, own)| *own);
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.eq_name).hint_text("Name for a new preset").desired_width(170.0));
            if ui.button("Save as").clicked() {
                let name = self.eq_name.clone();
                match self.save_preset_as(&name) {
                    Ok(()) => {
                        self.eq_name.clear();
                        self.eq_message = Some(format!("Saved \"{}\"", name.trim()));
                        // `settings` below would overwrite the new preset name, so take it over.
                        settings.preset = name.trim().to_owned();
                    }
                    Err(why) => self.eq_message = Some(why.to_owned()),
                }
            }
            if own_selected && modified && ui.button("Save changes").clicked() {
                let name = settings.preset.clone();
                if self.save_preset_as(&name).is_ok() {
                    self.eq_message = Some(format!("Updated \"{name}\""));
                }
            }
            if own_selected && ui.button("Delete").clicked() {
                let name = settings.preset.clone();
                self.delete_preset(&name);
                settings.preset = "Custom".into();
                self.eq_message = Some(format!("Deleted \"{name}\""));
            }
        });
        if let Some(message) = &self.eq_message {
            ui.label(rich(message, 12.0, muted));
        }

        if settings != before {
            self.set_eq_settings(settings);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_short() {
        assert_eq!([32, 1000, 16000].map(band_label), ["32", "1k", "16k"]);
        assert_eq!([0.0, 3.0, -1.5].map(gain_label), ["0", "+3.0", "-1.5"]);
    }
}
