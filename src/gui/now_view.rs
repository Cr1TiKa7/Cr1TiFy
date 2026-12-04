//! The Now Playing page: the big cover with title and artist, and the lyrics next to it when
//! there are some. It can fill the whole screen (Fullscreen button or F11), then the title bar,
//! the sidebar and the queue are hidden and only the player bar stays. Also here: the blurred
//! cover behind the window for themes that ask for it (`--backdrop: cover;`).

use super::lyrics_view::LyricsState;
use super::*;

const MARGIN: f32 = 48.0;

impl GuiApp {
    /// Opens the page, or closes it when it is open.
    pub(super) fn toggle_now(&mut self, fullscreen: bool) {
        if self.show_now {
            self.close_overlays();
            return;
        }
        self.close_overlays();
        self.show_now = true;
        if fullscreen {
            self.set_now_fullscreen(true);
        }
    }

    /// Switches the page between the window and the whole screen.
    pub(super) fn set_now_fullscreen(&mut self, on: bool) {
        if self.now_fullscreen != on {
            self.now_fullscreen = on;
            self.fullscreen_request = Some(on);
        }
    }

    /// The blurred cover over the whole window, for themes with `--backdrop: cover;`.
    pub(super) fn paint_backdrop(&self, ui: &egui::Ui) {
        if !self.theme.backdrop {
            return;
        }
        let rect = ui.ctx().content_rect();
        let body = self.theme.style(&["body"], false).background.map_or(Color32::from_rgb(12, 12, 18), Fill::color);
        ui.painter().rect_filled(rect, 0.0, body);
        if let Some(tex) = &self.cover_blur {
            egui::Image::new(tex).fit_to_exact_size(rect.size()).tint(Color32::from_gray(135)).paint_at(ui, rect);
        }
    }

    pub(super) fn draw_now(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let th = self.theme.clone();
        let bright = th.color(&["lyrics"], Color32::WHITE);
        let dim = th.color(&["lyrics-dim"], bright.gamma_multiply(0.45));
        let muted = th.color(&["muted"], Color32::from_gray(190));

        // The page always takes the colors of the cover, whatever the setting says.
        if !th.backdrop
            && let Some((_, p)) = &self.cover_palette
        {
            let bottom = th.style(&["body"], false).background.map_or(Color32::from_rgb(18, 18, 18), Fill::color);
            paint_fill(ui.painter(), rect, 0.0, Fill::Gradient(p.tint, bottom), None);
        }

        let accent = th.color(&["accent"], Color32::WHITE);
        self.draw_visualizer(ui, rect, accent);
        let Some(track) = self.app.current_track().cloned() else {
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, "Play a song to see it here", FontId::proportional(20.0), dim);
            self.draw_now_buttons(ui, rect);
            return;
        };

        // Lyrics go to the right when there are some, otherwise the cover is centered.
        let lyrics = self.ensure_lyrics().and_then(|key| match self.lyrics.get(&key) {
            Some(LyricsState::Ready(l)) if !l.lines.is_empty() && !l.instrumental => Some(l.clone()),
            _ => None,
        });
        let (left, right) = match lyrics {
            Some(_) => {
                let split = rect.left() + rect.width() * 0.46;
                (Rect::from_min_max(rect.min, pos2(split, rect.bottom())), Some(Rect::from_min_max(pos2(split, rect.top()), rect.max)))
            }
            None => (rect, None),
        };

        let text_h = 96.0;
        let side = (left.width() - 2.0 * MARGIN).min((left.height() - text_h) * 0.86).clamp(120.0, 620.0);
        let top = left.top() + ((left.height() - side - text_h) / 2.0).max(MARGIN * 0.5);
        let cover = Rect::from_center_size(pos2(left.center().x, top + side / 2.0), vec2(side, side));
        let radius = corner(14.0, cover);
        ui.painter().add(
            egui::epaint::Shadow { offset: [0, 14], blur: 42, spread: 2, color: Color32::from_black_alpha(150) }.as_shape(cover, radius),
        );
        match &self.texture {
            Some((_, tex)) => {
                egui::Image::new(tex).corner_radius(radius).fit_to_exact_size(cover.size()).paint_at(ui, cover);
            }
            None => {
                ui.painter().rect_filled(cover, radius, Color32::from_white_alpha(20));
            }
        }

        let clip = Rect::from_min_max(pos2(left.left() + MARGIN * 0.5, cover.bottom()), pos2(left.right() - MARGIN * 0.5, cover.bottom() + text_h + 30.0));
        let painter = ui.painter().with_clip_rect(clip);
        let x = cover.center().x;
        painter.text(pos2(x, cover.bottom() + 26.0), Align2::CENTER_CENTER, &track.name, FontId::proportional(26.0), bright);
        painter.text(pos2(x, cover.bottom() + 56.0), Align2::CENTER_CENTER, track.artist_names(), FontId::proportional(16.0), muted);
        if let Some(album) = &track.album {
            painter.text(pos2(x, cover.bottom() + 80.0), Align2::CENTER_CENTER, &album.name, FontId::proportional(13.0), dim);
        }

        if let (Some(lyrics), Some(right)) = (lyrics, right) {
            // Below the buttons in the corner.
            let lines = Rect::from_min_max(pos2(right.left(), right.top() + 56.0), right.max);
            self.draw_lyric_lines(ui, lines, &lyrics, bright, dim);
        }
        self.draw_now_buttons(ui, rect);
    }

    /// Fullscreen and Close in the top right corner.
    fn draw_now_buttons(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let size = vec2(110.0, 30.0);
        let y = rect.top() + 14.0;
        let close = Rect::from_min_size(pos2(rect.right() - 16.0 - size.x, y), size);
        let full = Rect::from_min_size(pos2(close.left() - 8.0 - size.x, y), size);
        let viz = Rect::from_min_size(pos2(full.left() - 8.0 - size.x, y), size);
        let label = if self.viz_panel { "Close options" } else { "Visualizer" };
        if ui.put(viz, egui::Button::new(label)).on_hover_text("Style and colors of the visualizer, for the built-in player").clicked() {
            self.viz_panel = !self.viz_panel;
        }
        self.draw_viz_panel(ui.ctx());
        let label = if self.now_fullscreen { "Exit fullscreen" } else { "Fullscreen" };
        if ui.put(full, egui::Button::new(label)).clicked() {
            self.set_now_fullscreen(!self.now_fullscreen);
        }
        if ui.put(close, egui::Button::new("Close")).clicked() {
            self.close_overlays();
        }
    }
}
