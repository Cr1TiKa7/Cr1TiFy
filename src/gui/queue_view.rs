//! The queue panel at the right edge: the song that plays and what comes next. It stays
//! current when the song changes and a moment after shuffle or repeat are switched, because
//! Spotify reorders the queue then. Only one panel at a time: opening the lyrics closes it.

use super::*;

pub(super) const PANEL_WIDTH: f32 = 330.0;
/// While the panel is open the queue is read again this often, for changes made elsewhere.
const POLL_EVERY_QUEUE: Duration = Duration::from_secs(5);
/// Spotify needs a moment to reorder the queue after shuffle or repeat changed.
const SETTLE: Duration = Duration::from_millis(800);
/// How many queued songs the panel lists, and the most that start playing on a click.
const LIST_MAX: usize = 100;
const PLAY_BATCH: usize = 50;

/// What the "Save as playlist" button keeps: the song that plays, then the queue.
fn queue_uris(current: Option<&crate::models::Track>, queue: &[crate::models::Track]) -> Vec<String> {
    current.into_iter().chain(queue.iter().take(LIST_MAX)).map(|t| t.uri.clone()).filter(|u| u.starts_with("spotify:track:")).collect()
}

impl GuiApp {
    /// Opens or closes the queue panel. Opening it closes the lyrics.
    pub(super) fn toggle_queue(&mut self) {
        self.show_queue = !self.show_queue;
        if self.show_queue {
            self.show_lyrics = false;
            self.queue_polled = Instant::now();
            self.run(vec![Action::LoadQueue]);
        }
    }

    /// Reads the queue again when it is due, and asks for a repaint to check again later.
    pub(super) fn refresh_queue_when_due(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        let due = self.queue_refresh_at.is_some_and(|t| t <= now) || now.duration_since(self.queue_polled) >= POLL_EVERY_QUEUE;
        if due {
            self.queue_refresh_at = None;
            self.queue_polled = now;
            self.run(vec![Action::LoadQueue]);
        }
        ctx.request_repaint_after(Duration::from_millis(500));
    }

    pub(super) fn toggle_shuffle_and_refresh(&mut self) -> Vec<Action> {
        self.schedule_queue_refresh();
        self.app.toggle_shuffle()
    }

    pub(super) fn cycle_repeat_and_refresh(&mut self) -> Vec<Action> {
        self.schedule_queue_refresh();
        self.app.cycle_repeat()
    }

    /// Reads the queue shortly after a change that reorders it, and once more after that.
    fn schedule_queue_refresh(&mut self) {
        if self.show_queue {
            self.queue_refresh_at = Some(Instant::now() + SETTLE);
            self.queue_polled = Instant::now() - POLL_EVERY_QUEUE + 2 * SETTLE + Duration::from_secs(1);
        }
    }

    pub(super) fn draw_queue_panel(&mut self, ui: &mut egui::Ui) {
        let th = self.theme.clone();
        let rect = ui.max_rect();
        let bg = th.style(&["sidebar"], false).background.or(th.style(&["body"], false).background);
        if let Some(bg) = bg {
            paint_fill(ui.painter(), rect, 0.0, bg, None);
        }
        ui.painter().vline(rect.left(), rect.top()..=rect.bottom(), Stroke::new(1.0, Color32::from_white_alpha(22)));
        let title = th.color(&["title"], Color32::WHITE);
        let muted = th.color(&["muted"], Color32::GRAY);
        let accent = th.color(&["accent"], Color32::GREEN);
        let inner = rect.shrink2(vec2(14.0, 12.0));
        let queue = self.app.queue.clone();
        let (shuffle, repeat) = match &self.app.playback {
            Some(p) => (p.shuffle_state.unwrap_or(false), p.repeat_state.clone().unwrap_or_else(|| "off".into())),
            None => (false, "off".into()),
        };
        let mut actions = Vec::new();
        let mut close = false;
        ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| {
            ui.horizontal(|ui| {
                ui.label(rich("Queue", 20.0, title));
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if ui.small_button("Close").clicked() {
                        close = true;
                    }
                });
            });
            let mode = format!(
                "Shuffle {}  \u{b7}  Repeat {}",
                if shuffle { "on" } else { "off" },
                match repeat.as_str() {
                    "context" => "all",
                    "track" => "one song",
                    _ => "off",
                }
            );
            ui.label(rich(mode, 12.0, if shuffle || repeat != "off" { accent } else { muted }));
            ui.add_space(8.0);
            let tracks_to_save = queue_uris(self.app.current_track(), queue.as_ref().map(|q| q.queue.as_slice()).unwrap_or(&[]));
            if !tracks_to_save.is_empty()
                && ui.small_button("Save as playlist").on_hover_text("A new playlist with the song that plays and the queue").clicked()
            {
                let (y, m, d) = crate::history::civil_from_days(crate::history::local_day(crate::auth::now_secs(), crate::history::local_offset_secs()));
                actions.push(Action::SaveMix { name: format!("Queue {y}-{m:02}-{d:02}"), uris: tracks_to_save });
            }
            ui.add_space(8.0);
            egui::ScrollArea::vertical().id_salt("queue panel list").auto_shrink([false, false]).show(ui, |ui| {
                ui.label(rich("Now playing", 13.0, muted));
                ui.add_space(4.0);
                match self.app.current_track().cloned() {
                    Some(t) => {
                        let image = t.album.as_ref().and_then(|a| crate::models::pick_image(&a.images, 64)).map(|i| i.url.clone());
                        let sub = t.artist_names();
                        self.stat_row(ui, ("queue now", 0), 0, image.as_deref(), &t.name, &sub, false, Some(Subject::from_track(&t)));
                    }
                    None => {
                        ui.label(rich("Nothing is playing.", 13.0, muted));
                    }
                }
                ui.add_space(12.0);
                ui.label(rich("Next up", 13.0, muted));
                ui.add_space(4.0);
                let tracks = queue.as_ref().map(|q| q.queue.as_slice()).unwrap_or(&[]);
                if tracks.is_empty() {
                    ui.label(rich("The queue is empty.", 13.0, muted));
                }
                for (i, t) in tracks.iter().take(LIST_MAX).enumerate() {
                    let image = t.album.as_ref().and_then(|a| crate::models::pick_image(&a.images, 64)).map(|i| i.url.clone());
                    let sub = t.artist_names();
                    if self.stat_row(ui, ("queue", i), i + 1, image.as_deref(), &t.name, &sub, false, Some(Subject::from_track(t))) {
                        let uris: Vec<String> = tracks[i..].iter().take(PLAY_BATCH).map(|t| t.uri.clone()).collect();
                        actions.push(Action::Play(PlayTarget::Uris(uris)));
                    }
                }
            });
        });
        if close {
            self.show_queue = false;
        }
        self.run(actions);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(uri: &str) -> crate::models::Track {
        crate::models::Track { id: None, name: uri.into(), uri: uri.into(), duration_ms: 1, explicit: false, artists: vec![], album: None, popularity: None }
    }

    #[test]
    fn the_saved_queue_is_the_playing_song_then_the_queue_without_episodes() {
        let queue = [track("spotify:track:b"), track("spotify:episode:e"), track("spotify:track:c")];
        assert_eq!(queue_uris(Some(&track("spotify:track:a")), &queue), ["spotify:track:a", "spotify:track:b", "spotify:track:c"]);
        assert!(queue_uris(None, &[]).is_empty());
    }
}
