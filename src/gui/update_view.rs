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
                    if ui.button("What's new").clicked() {
                        self.changelog = Some(release.clone());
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
                self.quitting = true;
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

/// One line of release notes, as the window shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum NoteLine {
    Heading(String),
    Bullet(String),
    Text(String),
    Gap,
}

/// Reads the Markdown a release is written in, just enough for headings, lists and plain
/// paragraphs. Bold marks, code ticks and link syntax are taken out so only the words stay.
pub(super) fn note_lines(notes: &str) -> Vec<NoteLine> {
    let mut lines = Vec::new();
    for raw in notes.lines() {
        let line = raw.trim();
        let kept = if line.is_empty() {
            if !matches!(lines.last(), None | Some(NoteLine::Gap)) {
                lines.push(NoteLine::Gap);
            }
            continue;
        } else if let Some(rest) = line.trim_start_matches('#').strip_prefix(' ').filter(|_| line.starts_with('#')) {
            NoteLine::Heading(plain(rest))
        } else if let Some(rest) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            NoteLine::Bullet(plain(rest))
        } else if line.chars().all(|c| matches!(c, '-' | '_' | '*')) && line.len() >= 3 {
            continue;
        } else {
            NoteLine::Text(plain(line))
        };
        lines.push(kept);
    }
    while matches!(lines.last(), Some(NoteLine::Gap)) {
        lines.pop();
    }
    lines
}

/// Text without Markdown marks: `**bold**`, `` `code` `` and `[name](link)` become words.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '*' | '`' | '_' if chars.get(i + 1).is_none_or(|c| !c.is_alphanumeric()) || i == 0 || !chars[i - 1].is_alphanumeric() => i += 1,
            '[' => {
                // [name](url) keeps the name only.
                let close = chars[i..].iter().position(|&c| c == ']').map(|p| i + p);
                match close {
                    Some(c) if chars.get(c + 1) == Some(&'(') => {
                        let end = chars[c..].iter().position(|&ch| ch == ')').map(|p| c + p);
                        match end {
                            Some(e) => {
                                out.extend(&chars[i + 1..c]);
                                i = e + 1;
                            }
                            None => {
                                out.push('[');
                                i += 1;
                            }
                        }
                    }
                    _ => {
                        out.push('[');
                        i += 1;
                    }
                }
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    out.trim().to_owned()
}

impl GuiApp {
    /// The window with the notes of the offered version, so nobody has to leave the app to
    /// read them.
    pub(super) fn draw_changelog(&mut self, ctx: &egui::Context) {
        let Some(release) = self.changelog.clone() else { return };
        let mut open = true;
        let mut install = false;
        egui::Window::new(format!("What's new in Cr1TiFy {}", release.version))
            .id(egui::Id::NULL.with("changelog"))
            .collapsible(false)
            .resizable(true)
            .open(&mut open)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .default_width(520.0)
            .show(ctx, |ui| {
                ui.label(rich(format!("You have {}.", updater::CURRENT), 12.0, Color32::GRAY));
                ui.add_space(6.0);
                egui::ScrollArea::vertical().max_height(360.0).auto_shrink([false, true]).show(ui, |ui| {
                    let lines = note_lines(&release.notes);
                    if lines.is_empty() {
                        ui.label("This release comes without notes.");
                    }
                    for line in lines {
                        match line {
                            NoteLine::Heading(t) => {
                                ui.add_space(6.0);
                                ui.label(rich(t, 15.0, ui.visuals().strong_text_color()));
                            }
                            NoteLine::Bullet(t) => {
                                ui.horizontal_top(|ui| {
                                    ui.label("\u{2022}");
                                    ui.add(egui::Label::new(t).wrap());
                                });
                            }
                            NoteLine::Text(t) => {
                                ui.add(egui::Label::new(t).wrap());
                            }
                            NoteLine::Gap => ui.add_space(6.0),
                        }
                    }
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if release.download.is_some() && matches!(self.update, UpdateState::Available(_)) && ui.button("Update now").clicked() {
                        install = true;
                    }
                });
            });
        if install {
            self.changelog = None;
            self.start_install(release);
        } else if !open {
            self.changelog = None;
        }
    }
}

#[cfg(test)]
mod notes_tests {
    use super::*;

    #[test]
    fn release_notes_read_as_headings_lists_and_words() {
        let notes = "## What's new\r\n\r\n- **Mini player** with `Ctrl+M`\r\n* See [the guide](https://x.y/z) now\r\n\r\n\r\n---\r\nPlain words here.\r\n";
        let lines = note_lines(notes);
        assert_eq!(
            lines,
            vec![
                NoteLine::Heading("What's new".into()),
                NoteLine::Gap,
                NoteLine::Bullet("Mini player with Ctrl+M".into()),
                NoteLine::Bullet("See the guide now".into()),
                NoteLine::Gap,
                NoteLine::Text("Plain words here.".into()),
            ]
        );
        assert!(note_lines("").is_empty());
        assert!(note_lines("\n\n").is_empty());
        assert_eq!(plain("snake_case_name stays"), "snake_case_name stays");
    }
}
