//! The window of the smart playlists (see [`crate::smart`]): rules over the listening history
//! that fill a private playlist, on a button and, when a rule says so, once a day.

use super::*;
use crate::{
    history,
    smart::{self, Rule, Sort},
};

/// What a refresh reports: the ID of the rule and the ID of the playlist with the number of
/// songs in it and whether Spotify still has to allow the cover, or why it failed.
pub(super) type SmartAnswer = (String, std::result::Result<(String, usize, bool), String>);

/// The count of matching songs, worked out again only when the rule, the history or the day
/// changed.
pub(super) type SmartPreview = (Rule, usize, u64, usize);

fn now_secs() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl GuiApp {
    /// Fills the playlist of a rule from the history now.
    pub(super) fn refresh_smart(&mut self, id: &str) {
        let Some(rule) = self.smart.rules.iter().find(|r| r.id == id).cloned() else { return };
        if self.smart_busy.contains(id) {
            return;
        }
        let uris = smart::pick(&self.history, &rule, now_secs());
        if uris.is_empty() {
            self.smart_notes.insert(rule.id, "No song of your history matches this rule yet, the playlist was not touched.".into());
            return;
        }
        self.smart_busy.insert(rule.id.clone());
        self.smart_notes.insert(rule.id.clone(), "Updating the playlist...".into());
        let (client, tx) = (self.client.clone(), self.smart_tx.clone());
        tokio::spawn(async move {
            let count = uris.len();
            let result = match smart::refresh(&client, &rule, &uris).await {
                Ok(playlist) => {
                    // The songs are in; a cover that fails (too few albums) does not undo that.
                    let blocked = rule.cover && crate::mosaic::apply(&client, &playlist).await.is_err_and(|e| crate::mosaic::needs_permission(&e));
                    Ok((playlist, count, blocked))
                }
                Err(e) => Err(e.to_string()),
            };
            let _ = tx.send((rule.id, result));
        });
    }

    /// Takes in the answers of the refreshes.
    pub(super) fn collect_smart(&mut self) {
        while let Ok((id, result)) = self.smart_rx.try_recv() {
            self.smart_busy.remove(&id);
            let Some(rule) = self.smart.rules.iter_mut().find(|r| r.id == id) else { continue };
            match result {
                Ok((playlist, count, blocked)) => {
                    rule.playlist = Some(playlist);
                    rule.last_run = now_secs();
                    let text = format!("{} now has {count} songs", rule.playlist_name());
                    let note = if blocked { format!("{text}. For the cover, press \"New cover\" on the playlist once, so Spotify can allow it.") } else { text.clone() };
                    self.smart_notes.insert(id, note);
                    self.smart.save();
                    self.app.apply(Msg::Notice(text));
                }
                Err(e) => {
                    self.smart_notes.insert(id, format!("Could not update the playlist: {e}"));
                }
            }
        }
    }

    /// Once a day, refreshes the rules that ask for it (after the login, not in tests).
    pub(super) fn smart_auto(&mut self) {
        if self.smart_auto_done || cfg!(test) || self.app.user_name.is_none() {
            return;
        }
        self.smart_auto_done = true;
        for id in self.smart.due(now_secs(), history::local_offset_secs()) {
            self.refresh_smart(&id);
        }
    }

    pub(super) fn draw_smart(&mut self, ctx: &egui::Context) {
        if !self.show_smart {
            return;
        }
        let mut open = true;
        egui::Window::new("Smart playlists").id(egui::Id::NULL.with("smart")).open(&mut open).collapsible(false).default_width(520.0).anchor(Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            let muted = self.theme.color(&["muted"], Color32::GRAY);
            ui.label(rich("Rules over what Cr1TiFy noted about your listening (the History page) fill a private playlist of yours, for example the songs of an artist you played five times this month, or songs you have not played for a year.", 13.0, muted));
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                let mut pick = None;
                for rule in &self.smart.rules {
                    if ui.selectable_label(self.smart_sel.as_deref() == Some(rule.id.as_str()), &rule.name).clicked() {
                        pick = Some(rule.id.clone());
                    }
                }
                if ui.button("+ New").clicked() {
                    let id = self.smart.add(now_secs()).id.clone();
                    self.smart.save();
                    pick = Some(id);
                }
                if pick.is_some() {
                    self.smart_sel = pick;
                    self.smart_delete = false;
                }
            });
            ui.separator();
            let Some(index) = self.smart_sel.as_ref().and_then(|id| self.smart.rules.iter().position(|r| &r.id == id)) else {
                ui.label(rich("Pick a smart playlist above or make a new one.", 13.0, muted));
                return;
            };
            self.draw_smart_rule(ui, index);
        });
        if !open {
            self.show_smart = false;
        }
    }

    /// The fields of one rule, the count of songs it takes now and the buttons.
    fn draw_smart_rule(&mut self, ui: &mut egui::Ui, index: usize) {
        let muted = self.theme.color(&["muted"], Color32::GRAY);
        let mut rule = self.smart.rules[index].clone();
        egui::Grid::new("smart rule").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
            ui.label("Name");
            ui.add(egui::TextEdit::singleline(&mut rule.name).desired_width(260.0));
            ui.end_row();
            ui.label("Artist contains");
            ui.add(egui::TextEdit::singleline(&mut rule.artist).hint_text("any artist").desired_width(260.0));
            ui.end_row();
            ui.label("Played at least");
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut rule.min_plays).range(0..=1000).suffix(" times"));
                ui.label("in the last");
                ui.add(egui::DragValue::new(&mut rule.within_days).range(0..=3650).suffix(" days"));
                ui.label(rich("(0 is no limit)", 12.0, muted));
            });
            ui.end_row();
            ui.label("Not played for");
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut rule.quiet_days).range(0..=3650).suffix(" days"));
                ui.label(rich("(0 is no limit)", 12.0, muted));
            });
            ui.end_row();
            ui.label("Order");
            egui::ComboBox::from_id_salt("smart sort").selected_text(rule.sort.label()).show_ui(ui, |ui| {
                for sort in Sort::ALL {
                    ui.selectable_value(&mut rule.sort, sort, sort.label());
                }
            });
            ui.end_row();
            ui.label("At most");
            ui.add(egui::DragValue::new(&mut rule.limit).range(1..=smart::MAX_LIMIT).suffix(" songs"));
            ui.end_row();
        });
        ui.checkbox(&mut rule.auto, "Update once a day while Cr1TiFy is open");
        ui.checkbox(&mut rule.cover, "Cover made of its albums").on_hover_text("Replaces the cover of the playlist after each update");

        // The count of songs the rule takes now.
        let now = now_secs();
        let key = (self.history.len(), now / 86_400);
        let count = match &self.smart_preview {
            Some((r, n, day, count)) if *r == rule && (*n, *day) == key => *count,
            _ => {
                let count = smart::pick(&self.history, &rule, now).len();
                self.smart_preview = Some((rule.clone(), key.0, key.1, count));
                count
            }
        };
        ui.add_space(6.0);
        let found = if count == 1 { "1 song matches now".to_owned() } else { format!("{count} songs match now") };
        ui.label(rich(found, 13.0, muted));
        if self.history.is_empty() {
            ui.label(rich("Nothing noted in the history yet: listen to some songs first.", 12.0, muted));
        }

        let busy = self.smart_busy.contains(&rule.id);
        let (mut update, mut delete, mut really) = (false, false, false);
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let label = if rule.playlist.is_some() { "Update the playlist now" } else { "Make the playlist" };
            update = ui.add_enabled(!busy && count > 0, egui::Button::new(label)).clicked();
            if self.smart_delete {
                really = ui.button("Really delete this rule").clicked();
                if ui.button("Keep").clicked() {
                    self.smart_delete = false;
                }
            } else {
                delete = ui.button("Delete rule").on_hover_text("The playlist stays in your library").clicked();
            }
        });
        if let Some(note) = self.smart_notes.get(&rule.id) {
            ui.label(rich(note, 12.0, muted));
        }
        if rule.playlist.is_some() {
            ui.label(rich(format!("Playlist: {}. It is private and only this rule writes to it.", rule.playlist_name()), 12.0, muted));
        }

        if delete {
            self.smart_delete = true;
        }
        if really {
            let id = rule.id.clone();
            self.smart.rules.retain(|r| r.id != id);
            self.smart.save();
            self.smart_sel = None;
            self.smart_delete = false;
            return;
        }
        if rule != self.smart.rules[index] {
            self.smart.rules[index] = rule.clone();
            self.smart.save();
        }
        if update {
            self.refresh_smart(&rule.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_window_draws_every_state_and_edits_the_rules() {
        let ctx = egui::Context::default();
        let mut gui = super::super::tests::gui();
        gui.show_smart = true;
        super::super::tests::frame(&mut gui, &ctx);
        let play = |ts: u64, uri: &str| history::Entry { ts, uri: format!("spotify:track:{uri}"), name: uri.into(), artists: vec!["Band".into()], album: String::new(), duration_ms: 200_000, listened_ms: 120_000, image: None };
        gui.history = vec![play(1_800_000_000, "a"), play(1_800_000_100, "a"), play(1_800_000_200, "b")];
        let id = gui.smart.add(1_800_000_000).id.clone();
        gui.smart_sel = Some(id.clone());
        super::super::tests::frame(&mut gui, &ctx);
        assert!(gui.smart_preview.is_some());
        // States of a rule: asking for confirmation, a note, a failed answer.
        gui.smart_delete = true;
        gui.smart_notes.insert(id.clone(), "x".into());
        gui.smart.rules[0].playlist = Some("pl".into());
        gui.smart.rules[0].artist = "nobody".into();
        super::super::tests::frame(&mut gui, &ctx);
        gui.smart_tx.send((id.clone(), Err("boom".into()))).unwrap();
        gui.collect_smart();
        assert!(gui.smart_notes[&id].contains("boom"));
        assert_eq!(gui.smart.rules[0].playlist.as_deref(), Some("pl"), "a failure keeps the playlist");
    }

    #[tokio::test]
    async fn an_answer_sets_the_playlist_and_a_rule_without_songs_is_not_sent() {
        let mut gui = super::super::tests::gui();
        let id = gui.smart.add(1_800_000_000).id.clone();
        // Nothing in the history: nothing is written, no job is started.
        gui.refresh_smart(&id);
        assert!(gui.smart_busy.is_empty());
        assert!(gui.smart_notes[&id].contains("not touched"));
        gui.smart_tx.send((id.clone(), Ok(("newlist".into(), 3, false)))).unwrap();
        gui.collect_smart();
        let rule = &gui.smart.rules[0];
        assert_eq!(rule.playlist.as_deref(), Some("newlist"));
        assert!(rule.last_run > 0);
        assert!(gui.smart_notes[&id].contains("3 songs"));
        // An answer for a rule that was deleted meanwhile is dropped.
        gui.smart_tx.send(("gone".into(), Ok(("x".into(), 1, false)))).unwrap();
        gui.collect_smart();
        assert_eq!(gui.smart.rules.len(), 1);
    }
}
