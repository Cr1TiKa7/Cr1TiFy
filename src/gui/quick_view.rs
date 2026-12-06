//! Two small popups on the player bar: one click on the equalizer icon or the headphones icon
//! switches the equalizer, its preset and the loudness balance, or the audio output, without
//! going to the settings page. The full controls (sliders, own presets) stay in Settings.

use super::*;
use crate::equalizer::LEVELING;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Quick {
    Equalizer,
    Output,
}

/// Which popup is open and the icon that opened it.
pub(super) struct QuickOpen {
    kind: Quick,
    icon: Rect,
}

const WIDTH: f32 = 280.0;
const LIST_HEIGHT: f32 = 190.0;

impl GuiApp {
    pub(super) fn quick_is(&self, kind: Quick) -> bool {
        self.quick.as_ref().is_some_and(|q| q.kind == kind)
    }

    /// Opens the popup above `icon`, or closes it when it is open already.
    pub(super) fn toggle_quick(&mut self, kind: Quick, icon: Rect) {
        if self.quick_is(kind) {
            self.quick = None;
            return;
        }
        if kind == Quick::Output && self.player_view.is_some() {
            self.refresh_outputs();
        }
        self.quick = Some(QuickOpen { kind, icon });
    }

    pub(super) fn draw_quick(&mut self, ctx: &egui::Context) {
        let Some(open) = &self.quick else { return };
        let (kind, icon) = (open.kind, open.icon);
        let th = self.theme.clone();
        let fill = th.style(&["popup"], false).background.map_or(Color32::from_rgb(40, 40, 40), Fill::color);
        let mut close = false;

        let area = egui::Area::new(egui::Id::NULL.with("quick popup"))
            .order(egui::Order::Foreground)
            .pivot(Align2::RIGHT_BOTTOM)
            .fixed_pos(pos2((icon.right() + 14.0).min(ctx.content_rect().right() - 8.0), icon.top() - 10.0))
            .show(ctx, |ui| {
                egui::Frame::NONE
                    .fill(over(Color32::from_rgb(20, 20, 20), fill))
                    .corner_radius(10.0)
                    .stroke(Stroke::new(1.0, Color32::from_white_alpha(36)))
                    .inner_margin(12.0)
                    .shadow(egui::epaint::Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(110) })
                    .show(ui, |ui| {
                        ui.set_width(WIDTH);
                        match kind {
                            Quick::Equalizer => self.draw_eq_quick(ui, &mut close),
                            Quick::Output => self.draw_output_quick(ui),
                        }
                    });
            });

        // A press anywhere else closes the popup, a press on its icon toggles it (see the icon).
        let pressed = ctx.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten());
        if let Some(p) = pressed
            && !area.response.rect.contains(p)
            && !icon.contains(p)
        {
            close = true;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            close = true;
        }
        if close {
            self.quick = None;
        }
    }

    /// The equalizer and the output belong to the built-in player. When the sound comes from
    /// another device (often the Spotify app on this computer), say so and offer the way over,
    /// otherwise the controls seem to do nothing.
    pub(super) fn draw_player_hint(&mut self, ui: &mut egui::Ui) {
        if self.player_view.is_none() {
            return;
        }
        let Some(device) = self.app.playback.as_ref().and_then(|p| p.device.as_ref()) else { return };
        if device.name == crate::webplayer::DEVICE_NAME {
            return;
        }
        let name = device.name.clone();
        ui.label(rich(
            format!("The sound plays on \"{name}\". The equalizer and the output only change the built-in player."),
            12.0,
            Color32::from_rgb(255, 190, 90),
        ));
        if let Some(id) = self.client.fallback_device_id()
            && ui.button(format!("Play on {} instead", crate::webplayer::DEVICE_NAME)).clicked()
        {
            self.run(vec![Action::Transfer { id, name: crate::webplayer::DEVICE_NAME.into() }]);
        }
        ui.add_space(6.0);
    }

    /// Equalizer on or off, the preset, the loudness balance and the limiter.
    fn draw_eq_quick(&mut self, ui: &mut egui::Ui, close: &mut bool) {
        self.draw_player_hint(ui);
        let muted = self.theme.color(&["muted"], Color32::GRAY);
        let mut settings = self.eq_settings();
        let before = settings.clone();
        ui.checkbox(&mut settings.enabled, "Equalizer");
        ui.add_space(4.0);

        ui.add_enabled_ui(settings.enabled, |ui| {
            ui.label(rich("Preset", 12.0, muted));
            egui::ScrollArea::vertical().max_height(LIST_HEIGHT).auto_shrink([false, true]).show(ui, |ui| {
                for (preset, own) in self.all_presets() {
                    let current = settings.preset == preset.name && preset.matches(&settings);
                    let label = if own { format!("{} (mine)", preset.name) } else { preset.name.clone() };
                    if ui.selectable_label(current, label).clicked() {
                        settings = settings.with_preset(&preset);
                    }
                }
            });
        });

        ui.add_space(8.0);
        ui.label(rich("Loudness balance", 12.0, muted));
        ui.horizontal(|ui| {
            for (level, name) in LEVELING.iter().enumerate() {
                if ui.selectable_label(settings.leveling as usize == level, *name).clicked() {
                    settings.leveling = level as u8;
                }
            }
        });
        ui.checkbox(&mut settings.limiter, "Limiter").on_hover_text("Keeps loud peaks from clipping");

        ui.add_space(8.0);
        ui.label(rich("Fade between songs", 12.0, muted));
        ui.add(egui::Slider::new(&mut settings.fade, 0..=crate::equalizer::MAX_FADE).custom_formatter(super::eq_view::fade_text).clamping(egui::SliderClamping::Always));

        ui.add_space(6.0);
        if ui.link("All equalizer settings").clicked() {
            *close = true;
            if !self.show_settings {
                self.toggle_settings();
            }
        }
        if settings != before {
            self.set_eq_settings(settings);
        }
    }

    /// The speakers or headphones the built-in player plays on.
    fn draw_output_quick(&mut self, ui: &mut egui::Ui) {
        let muted = self.theme.color(&["muted"], Color32::GRAY);
        ui.label(rich("Audio output", 14.0, ui.visuals().strong_text_color()));
        ui.add_space(4.0);
        if self.player_view.is_none() {
            ui.label(rich("The built-in player is not running. Pick the speakers in Spotify's own device list.", 12.0, muted));
            return;
        }
        self.draw_player_hint(ui);
        // The page answers on its own time.
        ui.ctx().request_repaint_after(Duration::from_millis(700));
        let (selected, devices, problem) = {
            let out = self.output.lock().unwrap_or_else(|e| e.into_inner());
            (out.selected.clone(), out.devices.clone(), out.problem.clone())
        };
        let mut choice = None;
        egui::ScrollArea::vertical().max_height(LIST_HEIGHT).auto_shrink([false, true]).show(ui, |ui| {
            if ui.selectable_label(selected.is_empty(), "System default").clicked() {
                choice = Some(String::new());
            }
            for device in &devices {
                if ui.selectable_label(device.label == selected, &device.label).clicked() {
                    choice = Some(device.label.clone());
                }
            }
        });
        if let Some(problem) = problem {
            ui.label(rich(problem, 12.0, Color32::from_rgb(255, 107, 107)));
        } else if devices.is_empty() {
            ui.label(rich("Looking for outputs...", 12.0, muted));
        }
        ui.add_space(4.0);
        if ui.button("Refresh").on_hover_text("Look for outputs again, for example after plugging in headphones").clicked() {
            self.refresh_outputs();
        }
        if let Some(name) = choice {
            self.choose_output(&name);
        }
    }
}
