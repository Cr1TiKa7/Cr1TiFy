//! The lyrics page, laid out like the one in the Spotify app: big lines on a colored
//! background, the line that is sung now is bright and kept near the middle while the others
//! are dimmed, a click on a line jumps to it, and the mouse wheel scrolls on your own for a
//! few seconds. Lyrics are fetched (see [`crate::lyrics`]) only when this page is opened.

use super::*;
use crate::lyrics::{self, Lyrics, Query};

/// Where the lyrics of one song stand.
pub(super) enum LyricsState {
    Loading,
    Ready(Arc<Lyrics>),
    Missing,
    Failed(String),
}

/// What a finished lookup reports: the key of the song and the outcome.
pub(super) type LyricsAnswer = (String, std::result::Result<Option<Lyrics>, String>);

const LINE_GAP: f32 = 22.0;
const LINE_SIZE: f32 = 30.0;
/// After scrolling with the wheel the page stays where it is for this long.
const FREE_SCROLL: Duration = Duration::from_secs(4);

fn key_of(track: &crate::models::Track) -> String {
    if track.uri.is_empty() { format!("{}|{}", track.name, track.artist_names()) } else { track.uri.clone() }
}

/// The scroll offset that puts the middle of a line at the reading position.
fn scroll_target(top: f32, height: f32, view_height: f32) -> f32 {
    top + height / 2.0 - view_height * 0.42
}

impl GuiApp {
    /// Takes in the lookups that finished.
    pub(super) fn collect_lyrics(&mut self) {
        while let Ok((key, result)) = self.lyrics_rx.try_recv() {
            let state = match result {
                Ok(Some(lyrics)) => LyricsState::Ready(Arc::new(lyrics)),
                Ok(None) => LyricsState::Missing,
                Err(e) => LyricsState::Failed(e),
            };
            self.lyrics.insert(key, state);
        }
    }

    /// Opens or closes the lyrics page. Opening again retries a failed lookup.
    pub(super) fn toggle_lyrics(&mut self) {
        self.show_lyrics = !self.show_lyrics;
        self.show_stats = false;
        if self.show_lyrics {
            self.show_queue = false;
        }
        self.lyrics.retain(|_, state| !matches!(state, LyricsState::Failed(_)));
    }

    /// Starts the lookup for the playing song if there is none yet. Returns the song's key.
    pub(super) fn ensure_lyrics(&mut self) -> Option<String> {
        let track = self.app.current_track()?.clone();
        let key = key_of(&track);
        if self.lyrics_key.as_deref() != Some(key.as_str()) {
            self.lyrics_key = Some(key.clone());
            self.lyrics_scroll = 0.0;
            self.lyrics_free_until = None;
        }
        if !self.lyrics.contains_key(&key) {
            self.lyrics.insert(key.clone(), LyricsState::Loading);
            let query = Query {
                track: track.name.clone(),
                artist: track.artists.first().map(|a| a.name.clone()).unwrap_or_default(),
                album: track.album.as_ref().map(|a| a.name.clone()).unwrap_or_default(),
                duration_ms: track.duration_ms,
            };
            let (tx, base, answer_key) = (self.lyrics_tx.clone(), self.lyrics_base.clone(), key.clone());
            tokio::spawn(async move {
                let result = lyrics::fetch(&base, &query).await.map_err(|e| e.to_string());
                let _ = tx.send((answer_key, result));
            });
        }
        Some(key)
    }

    /// Draws the page over the whole content area `rect`.
    pub(super) fn draw_lyrics(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let th = self.theme.clone();
        let st = th.style(&["lyrics"], false);
        let background = st
            .background
            .or_else(|| th.style(&["content"], false).background)
            .unwrap_or(Fill::Solid(Color32::from_rgb(40, 40, 40)));
        paint_fill(ui.painter(), rect, 0.0, self.tinted(background), None);
        let bright = st.color.unwrap_or(Color32::WHITE);
        let dim = th.color(&["lyrics-dim"], bright.gamma_multiply(0.45));
        let say = |ui: &egui::Ui, text: &str| {
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, FontId::proportional(20.0), dim);
        };

        let Some(key) = self.ensure_lyrics() else {
            return say(ui, "Play a song to see its lyrics");
        };
        let state = match self.lyrics.get(&key) {
            Some(LyricsState::Ready(lyrics)) => Ok(lyrics.clone()),
            Some(LyricsState::Failed(e)) => Err(format!("Lyrics are not available: {e}")),
            Some(LyricsState::Missing) => Err("No lyrics found for this song".to_owned()),
            _ => Err("Loading lyrics...".to_owned()),
        };
        match state {
            Err(text) => say(ui, &text),
            Ok(lyrics) if lyrics.instrumental && lyrics.lines.is_empty() => say(ui, "This song is instrumental"),
            Ok(lyrics) => self.draw_lyric_lines(ui, rect, &lyrics, bright, dim),
        }
    }

    pub(super) fn draw_lyric_lines(&mut self, ui: &mut egui::Ui, rect: Rect, lyrics: &Lyrics, bright: Color32, dim: Color32) {
        let width = (rect.width() - 112.0).clamp(200.0, 820.0);
        let left = rect.left() + 56.0;
        let view_h = rect.height();
        let scale = self.lyrics_size.lyrics_scale();
        let (line_size, line_gap) = (LINE_SIZE * scale, LINE_GAP * scale);

        // Lay out every line once: where it starts and how tall it is.
        let mut y = view_h * 0.30;
        let mut lines = Vec::with_capacity(lyrics.lines.len());
        for line in &lyrics.lines {
            let text = if line.text.is_empty() { "\u{266a}" } else { line.text.as_str() };
            let galley = ui.painter().layout(text.to_owned(), FontId::proportional(line_size), Color32::WHITE, width);
            lines.push((y, galley));
            y += lines.last().map_or(0.0, |(_, g)| g.size().y) + line_gap;
        }
        let total = y + view_h * 0.5;
        let active = lyrics.active_line(self.app.progress_ms());

        // Follow the song, unless the wheel was used a moment ago.
        let now = Instant::now();
        let (wheel, over, dt) = ui.input(|i| (i.smooth_scroll_delta.y, i.pointer.hover_pos().is_some_and(|p| rect.contains(p)), i.stable_dt.min(0.1)));
        if over && wheel != 0.0 {
            self.lyrics_scroll -= wheel;
            self.lyrics_free_until = Some(now + FREE_SCROLL);
        } else if self.lyrics_free_until.is_none_or(|t| now >= t) {
            let target = match active {
                Some(i) => scroll_target(lines[i].0, lines[i].1.size().y, view_h),
                None => 0.0,
            };
            self.lyrics_scroll += (target - self.lyrics_scroll) * (1.0 - (-dt * 7.0).exp());
        }
        self.lyrics_scroll = self.lyrics_scroll.clamp(0.0, (total - view_h).max(0.0));

        // With a line count only the lines around the sung one are shown; they fade in and out.
        let limit = usize::from(self.lyrics_lines);
        let window = (limit > 0 && lyrics.synced).then(|| {
            let start = active.unwrap_or(0).saturating_sub((limit - 1) / 2);
            start..start + limit
        });

        let painter = ui.painter().with_clip_rect(rect);
        let mut actions = Vec::new();
        for (i, (top, galley)) in lines.into_iter().enumerate() {
            let alpha = window.as_ref().map_or(1.0, |w| ui.ctx().animate_bool_with_time(ui.scope_id().with(("lyric shown", i)), w.contains(&i), 0.35));
            if alpha <= 0.01 {
                continue;
            }
            let top = rect.top() + top - self.lyrics_scroll;
            let height = galley.size().y;
            if top + height < rect.top() || top > rect.bottom() {
                continue;
            }
            let hit = Rect::from_min_size(pos2(left - 10.0, top - line_gap / 2.0), vec2(width + 20.0, height + line_gap)).intersect(rect);
            let resp = ui.interact(hit, ui.scope_id().with(("lyric", i)), if lyrics.synced && alpha > 0.5 { Sense::click() } else { Sense::hover() });
            let color = if !lyrics.synced {
                bright.gamma_multiply(0.92)
            } else if active == Some(i) {
                bright
            } else if resp.hovered() {
                bright.gamma_multiply(0.8)
            } else {
                dim
            };
            if lyrics.synced && alpha > 0.5 && resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            painter.galley_with_override_text_color(pos2(left, top), galley, color.gamma_multiply(alpha));
            if resp.clicked()
                && let Some(ms) = lyrics.lines[i].time_ms
            {
                actions.extend(self.app.seek_to(ms));
            }
        }
        self.run(actions);
        // The scroll animates, so redraw right away.
        ui.ctx().request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_current_line_is_scrolled_to_the_reading_position() {
        // A line of 40 px at 1000 in a view of 700 px: its middle sits at 42% of the view.
        let offset = scroll_target(1000.0, 40.0, 700.0);
        assert_eq!(1000.0 + 20.0 - offset, 700.0 * 0.42);
    }
}
