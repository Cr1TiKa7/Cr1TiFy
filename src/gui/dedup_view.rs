//! The duplicate finder of a playlist: a small window that scans the playlist, lists the
//! songs that are in it more than once and removes the extra copies on request.

use super::*;
use crate::duplicates::{self, Report};

/// Where the window stands.
pub(super) enum DedupState {
    Scanning,
    Found(Report),
    Removing,
    Failed(String),
}

/// The window of one playlist.
pub(super) struct Dedup {
    id: String,
    uri: String,
    name: String,
    state: DedupState,
}

/// What a background job reports: the playlist id and the outcome.
pub(super) enum DedupEvent {
    Scanned(std::result::Result<Report, String>),
    Removed(std::result::Result<usize, String>),
}

pub(super) type DedupAnswer = (String, DedupEvent);

impl Dedup {
    #[cfg(test)]
    pub(super) fn new(id: &str, uri: &str, name: &str) -> Self {
        Self { id: id.into(), uri: uri.into(), name: name.into(), state: DedupState::Scanning }
    }
}

impl GuiApp {
    /// Opens the window for a playlist and starts reading it.
    pub(super) fn start_dedup(&mut self, uri: &str, name: &str) {
        let Some(id) = duplicates::playlist_id(uri) else { return };
        self.dedup = Some(Dedup { id: id.clone(), uri: uri.to_owned(), name: name.to_owned(), state: DedupState::Scanning });
        let (client, tx) = (self.client.clone(), self.dedup_tx.clone());
        tokio::spawn(async move {
            let result = duplicates::scan(&client, &id).await.map_err(|e| e.to_string());
            let _ = tx.send((id, DedupEvent::Scanned(result)));
        });
    }

    /// Reads the playlist again right before removing, so the plan fits what is there now.
    fn remove_duplicates(&mut self) {
        let Some(d) = self.dedup.as_mut() else { return };
        d.state = DedupState::Removing;
        let (client, tx, id) = (self.client.clone(), self.dedup_tx.clone(), d.id.clone());
        tokio::spawn(async move {
            let result = async {
                let report = duplicates::scan(&client, &id).await?;
                duplicates::remove_extra_copies(&client, &id, &report).await
            }
            .await
            .map_err(|e| e.to_string());
            let _ = tx.send((id, DedupEvent::Removed(result)));
        });
    }

    /// Takes in what the background jobs report.
    pub(super) fn collect_dedup(&mut self) {
        while let Ok((id, event)) = self.dedup_rx.try_recv() {
            let Some(d) = self.dedup.as_mut().filter(|d| d.id == id) else { continue };
            match event {
                DedupEvent::Scanned(Ok(report)) => d.state = DedupState::Found(report),
                DedupEvent::Scanned(Err(e)) | DedupEvent::Removed(Err(e)) => d.state = DedupState::Failed(e),
                DedupEvent::Removed(Ok(n)) => {
                    let text = format!("Removed {n} extra cop{} from {}", if n == 1 { "y" } else { "ies" }, d.name);
                    let reload = Action::LoadPlaylist { id: d.id.clone(), name: d.name.clone(), uri: d.uri.clone(), offset: 0 };
                    self.dedup = None;
                    self.app.apply(Msg::Notice(text));
                    self.run(vec![reload]);
                }
            }
        }
    }

    pub(super) fn draw_dedup(&mut self, ctx: &egui::Context) {
        let Some(d) = &self.dedup else { return };
        let title = format!("Duplicates in {}", d.name);
        let mut close = false;
        let mut remove = false;
        egui::Window::new(title)
            .id(egui::Id::NULL.with("dedup"))
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .default_width(460.0)
            .show(ctx, |ui| {
                match &d.state {
                    DedupState::Scanning => {
                        ui.label("Reading the playlist...");
                    }
                    DedupState::Removing => {
                        ui.label("Removing the extra copies...");
                    }
                    DedupState::Failed(error) => {
                        ui.colored_label(Color32::LIGHT_RED, error);
                    }
                    DedupState::Found(report) => {
                        if report.is_clean() {
                            ui.label(format!("No duplicates in {} entries.", report.entries));
                        }
                        egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                            if !report.exact.is_empty() {
                                ui.strong(format!("Same track more than once ({} extra)", report.extra_copies()));
                                for e in &report.exact {
                                    ui.label(format!("{} x  {} - {}", e.positions.len(), e.name, e.artists));
                                }
                            }
                            if !report.similar.is_empty() {
                                ui.add_space(8.0);
                                ui.strong("Same song from different releases (kept)");
                                for s in &report.similar {
                                    ui.label(format!("{} - {}  [{}]", s.name, s.artists, s.albums.join(" / ")));
                                }
                            }
                        });
                        if report.extra_copies() > 0 {
                            ui.add_space(8.0);
                            ui.label("The first copy of each track stays where it is.");
                        }
                    }
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if let DedupState::Found(report) = &d.state
                        && report.extra_copies() > 0
                        && ui.button(format!("Remove {} extra", report.extra_copies())).clicked()
                    {
                        remove = true;
                    }
                    if !matches!(d.state, DedupState::Removing) && ui.button("Close").clicked() {
                        close = true;
                    }
                });
            });
        if remove {
            self.remove_duplicates();
        } else if close {
            self.dedup = None;
        }
    }
}
