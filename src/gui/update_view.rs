//! The update bar under the title bar and the update section of the settings window.
//! The bar offers a newer version and waits for the user: update now, later, or skip that
//! version. See [`crate::updater`] for what an update does.

use super::*;
use crate::updater::{self, Release};

/// Where the update check and install stand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum UpdateState {
    Idle,
    Checking,
    UpToDate,
    Available(Release),
    Downloading(String),
    /// Installed, waiting for a restart. Holds the version and the program to start again.
    Installed(String, PathBuf),
    Failed(String),
}

/// What the background tasks report.
pub(super) enum UpdateMsg {
    Checked(std::result::Result<Option<Release>, String>),
    Installed(std::result::Result<(String, PathBuf), String>),
}

impl GuiApp {
    /// Asks GitHub for a newer version. A check the user asked for also shows a version
    /// that was skipped before.
    pub(super) fn start_update_check(&mut self, manual: bool) {
        if matches!(self.update, UpdateState::Checking | UpdateState::Downloading(_)) {
            return;
        }
        self.update_manual = manual;
        self.update = UpdateState::Checking;
        let tx = self.update_tx.clone();
        tokio::spawn(async move {
            let answer = updater::check(updater::API_BASE, updater::REPO, updater::CURRENT).await.map_err(|e| e.to_string());
            let _ = tx.send(UpdateMsg::Checked(answer));
        });
    }

    fn start_install(&mut self, release: Release) {
        let Some(download) = release.download.clone() else { return };
        self.update = UpdateState::Downloading(release.version.clone());
        let tx = self.update_tx.clone();
        tokio::spawn(async move {
            let result = async {
                let exe = std::env::current_exe()?;
                let bytes = updater::download(&download, false).await?;
                updater::install(&exe, &bytes)?;
                Ok::<_, crate::error::Error>((release.version, exe))
            }
            .await
            .map_err(|e| e.to_string());
            let _ = tx.send(UpdateMsg::Installed(result));
        });
    }

    /// Takes in what the background tasks found.
    pub(super) fn pump_updates(&mut self) {
        while let Ok(msg) = self.update_rx.try_recv() {
            self.update = match msg {
                UpdateMsg::Checked(Ok(Some(release))) if self.update_manual || self.update_settings.wants(&release) => {
                    UpdateState::Available(release)
                }
                UpdateMsg::Checked(Ok(_)) if self.update_manual => UpdateState::UpToDate,
                UpdateMsg::Checked(Ok(_)) => UpdateState::Idle,
                // A failed check at start is not worth a bar, only the one the user asked for is.
                UpdateMsg::Checked(Err(e)) if self.update_manual => UpdateState::Failed(e),
                UpdateMsg::Checked(Err(_)) => UpdateState::Idle,
                UpdateMsg::Installed(Ok((version, exe))) => UpdateState::Installed(version, exe),
                UpdateMsg::Installed(Err(e)) => UpdateState::Failed(e),
            };
        }
    }

    /// Whether the bar shows.
    pub(super) fn update_bar_visible(&self) -> bool {
        matches!(
            self.update,
            UpdateState::Available(_) | UpdateState::Downloading(_) | UpdateState::Installed(..) | UpdateState::Failed(_)
        )
    }

    pub(super) fn draw_update_bar(&mut self, ui: &mut egui::Ui) {
        let th = self.theme.clone();
        let accent = th.color(&["accent"], Color32::from_rgb(30, 144, 255));
        let ink = if luminance(accent) > 150.0 { Color32::BLACK } else { Color32::WHITE };
        let rect = ui.max_rect();
        ui.painter().rect_filled(rect, 0.0, accent);
        let mut next = None;
        let mut skip = None;
        let mut restart = None;
        ui.scope_builder(UiBuilder::new().max_rect(rect.shrink2(vec2(14.0, 0.0))).layout(egui::Layout::left_to_right(Align::Center)), |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            ui.visuals_mut().override_text_color = Some(ink);
            match self.update.clone() {
                UpdateState::Available(release) => {
                    ui.label(rich(format!("Cr1TiFy {} is available (you have {}).", release.version, updater::CURRENT), 13.0, ink));
                    if release.download.is_some() {
                        if ui.button("Update now").clicked() {
                            self.start_install(release.clone());
                        }
                    } else if ui.button("Open the release page").clicked() {
                        let _ = webbrowser::open(&release.page_url);
                    }
                    if release.download.is_some() && ui.button("What's new").clicked() {
                        let _ = webbrowser::open(&release.page_url);
                    }
                    if ui.button("Later").clicked() {
                        next = Some(UpdateState::Idle);
                    }
                    if ui.button("Skip this version").clicked() {
                        skip = Some(release.version);
                        next = Some(UpdateState::Idle);
                    }
                }
                UpdateState::Downloading(version) => {
                    ui.label(rich(format!("Downloading Cr1TiFy {version}..."), 13.0, ink));
                }
                UpdateState::Installed(version, exe) => {
                    ui.label(rich(format!("Cr1TiFy {version} is installed. Restart to use it."), 13.0, ink));
                    if ui.button("Restart now").clicked() {
                        restart = Some(exe);
                    }
                    if ui.button("Later").clicked() {
                        next = Some(UpdateState::Idle);
                    }
                }
                UpdateState::Failed(message) => {
                    ui.label(rich(format!("Update failed: {message}"), 13.0, ink));
                    if ui.button("Release page").clicked() {
                        let _ = webbrowser::open(&format!("https://github.com/{}/releases/latest", updater::REPO));
                    }
                    if ui.button("Dismiss").clicked() {
                        next = Some(UpdateState::Idle);
                    }
                }
                _ => {}
            }
        });
        if let Some(version) = skip {
            self.update_settings.skipped = Some(version);
            self.update_settings.save();
        }
        if let Some(state) = next {
            self.update = state;
        }
        if let Some(exe) = restart {
            // The new program starts first, then this window closes.
            if std::process::Command::new(exe).args(std::env::args_os().skip(1)).spawn().is_ok() {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    /// The "Updates" part of the settings window.
    pub(super) fn draw_update_settings(&mut self, ui: &mut egui::Ui) {
        ui.label(rich("Updates", 15.0, ui.visuals().strong_text_color()));
        ui.add_space(2.0);
        ui.label(rich(format!("Version {}", updater::CURRENT), 13.0, Color32::GRAY));
        let mut check = self.update_settings.check;
        if ui.checkbox(&mut check, "Look for a new version when the app starts").changed() {
            self.update_settings.check = check;
            self.update_settings.save();
        }
        ui.horizontal(|ui| {
            if ui.add_enabled(!matches!(self.update, UpdateState::Checking | UpdateState::Downloading(_)), egui::Button::new("Check now")).clicked() {
                self.start_update_check(true);
            }
            let status = match &self.update {
                UpdateState::Checking => "Checking...".to_owned(),
                UpdateState::UpToDate => "You have the newest version.".to_owned(),
                UpdateState::Available(r) => format!("Version {} is available, see the bar at the top.", r.version),
                UpdateState::Downloading(v) => format!("Downloading {v}..."),
                UpdateState::Installed(v, _) => format!("{v} is installed, restart to use it."),
                UpdateState::Failed(e) => format!("Could not check: {e}"),
                UpdateState::Idle => String::new(),
            };
            ui.label(rich(status, 12.0, Color32::GRAY));
        });
    }
}
