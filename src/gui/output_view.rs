//! The audio output section of the settings window: which speakers or headphones the built-in
//! player plays on. The choice goes to the player page through
//! [`crate::webplayer::SharedOutput`]; the page lists the devices and switches to the chosen
//! one. It is remembered by the name of the device, in `output-device.txt` in the config
//! directory. An empty file (or none) means the system default, which Windows decides.

use super::*;

fn output_file() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("cr1tify").join("output-device.txt"))
}

/// The name of the saved output device, empty for the system default.
pub(super) fn read_saved_output() -> String {
    output_file().and_then(|p| std::fs::read_to_string(p).ok()).map(|t| t.trim().to_owned()).unwrap_or_default()
}

fn save_output(name: &str) {
    let Some(path) = output_file() else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, name);
}

const DEFAULT_LABEL: &str = "System default";

impl GuiApp {
    fn output_lock(&self) -> std::sync::MutexGuard<'_, crate::webplayer::Output> {
        self.output.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Asks the player page for a fresh list of devices.
    pub(super) fn refresh_outputs(&self) {
        self.output_lock().refresh += 1;
    }

    pub(super) fn draw_output_settings(&mut self, ui: &mut egui::Ui) {
        ui.label(rich("Audio output", 15.0, ui.visuals().strong_text_color()));
        ui.add_space(2.0);
        if self.player_view.is_none() {
            ui.label(rich("The built-in player is not running. Pick the speakers in Spotify's own device list.", 12.0, Color32::GRAY));
            return;
        }
        if !self.output_listed {
            self.output_listed = true;
            self.refresh_outputs();
        }
        // The page answers on its own time, so look again while the settings are open.
        ui.ctx().request_repaint_after(Duration::from_millis(700));
        let (selected, devices, problem) = {
            let out = self.output_lock();
            (out.selected.clone(), out.devices.clone(), out.problem.clone())
        };
        let mut choice = None;
        ui.horizontal(|ui| {
            let shown = if selected.is_empty() { DEFAULT_LABEL } else { selected.as_str() };
            egui::ComboBox::from_id_salt("audio output").width(300.0).selected_text(shown).show_ui(ui, |ui| {
                if ui.selectable_label(selected.is_empty(), DEFAULT_LABEL).clicked() {
                    choice = Some(String::new());
                }
                for device in &devices {
                    if ui.selectable_label(device.label == selected, &device.label).clicked() {
                        choice = Some(device.label.clone());
                    }
                }
            });
            if ui.button("Refresh").on_hover_text("Look for outputs again, for example after plugging in headphones").clicked() {
                self.refresh_outputs();
            }
        });
        if let Some(problem) = problem {
            ui.label(rich(problem, 12.0, Color32::from_rgb(255, 107, 107)));
        } else if devices.is_empty() {
            ui.label(rich("Looking for outputs...", 12.0, Color32::GRAY));
        }
        if let Some(name) = choice {
            self.choose_output(&name);
        }
    }

    /// Switches the player to the output with this name (empty for the system default).
    pub(super) fn choose_output(&mut self, name: &str) {
        self.output_lock().selected = name.to_owned();
        save_output(name);
    }
}
