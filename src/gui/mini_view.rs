//! The mini player: the same window, made small and kept above the other windows. It shows
//! the cover, the song and the playback controls, and nothing else. Going back restores the
//! size and place the window had.

use egui::ViewportCommand;

use super::*;

const SIZE: egui::Vec2 = vec2(460.0, 160.0);
const MIN_SIZE: egui::Vec2 = vec2(380.0, 150.0);
/// The size the normal window must not go below (set again when it is restored).
const FULL_MIN_SIZE: egui::Vec2 = vec2(760.0, 480.0);
const BAR: f32 = 26.0;
const BUTTON: f32 = 34.0;
const COVER: f32 = 100.0;
const EXPAND: f32 = 28.0;

/// Where the normal window was.
#[derive(Clone, Copy)]
pub(super) struct Restore {
    size: egui::Vec2,
    pos: Option<egui::Pos2>,
}

impl GuiApp {
    /// Asks for the mini player or the normal window, whichever is not shown now.
    pub(super) fn toggle_mini(&mut self) {
        self.mini_request = Some(!self.mini);
    }

    /// Carries out a request made earlier (the commands need the context).
    pub(super) fn apply_mini_request(&mut self, ctx: &egui::Context) {
        let Some(on) = self.mini_request.take() else { return };
        if on == self.mini {
            return;
        }
        self.mini = on;
        if on {
            let size = ctx.input(|i| i.viewport().inner_rect.map(|r| r.size())).unwrap_or(vec2(1180.0, 760.0));
            let pos = ctx.input(|i| i.viewport().outer_rect.map(|r| r.min));
            self.mini_restore = Some(Restore { size, pos });
            self.close_overlays();
            self.show_queue = false;
            for command in [
                ViewportCommand::Fullscreen(false),
                ViewportCommand::Maximized(false),
                ViewportCommand::MinInnerSize(MIN_SIZE),
                ViewportCommand::InnerSize(SIZE),
                ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop),
            ] {
                ctx.send_viewport_cmd(command);
            }
        } else {
            ctx.send_viewport_cmd(ViewportCommand::WindowLevel(egui::WindowLevel::Normal));
            ctx.send_viewport_cmd(ViewportCommand::MinInnerSize(FULL_MIN_SIZE));
            if let Some(Restore { size, pos }) = self.mini_restore.take() {
                ctx.send_viewport_cmd(ViewportCommand::InnerSize(size));
                if let Some(pos) = pos {
                    ctx.send_viewport_cmd(ViewportCommand::OuterPosition(pos));
                }
            }
        }
    }

    pub(super) fn draw_mini(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let th = self.theme.clone();
        let rect = ui.max_rect();
        let text = th.color(&["player"], Color32::WHITE);
        let muted = th.color(&["muted"], Color32::GRAY);
        let bar = Rect::from_min_size(rect.min, vec2(rect.width(), BAR));

        // The strip on top moves the window, its buttons are on the right.
        let drag = Rect::from_min_max(bar.min, pos2(bar.right() - 3.0 * BUTTON, bar.bottom()));
        let resp = ui.interact(drag, ui.scope_id().with("mini drag"), Sense::click_and_drag());
        if resp.hovered() && ctx.input(|i| i.pointer.primary_pressed()) {
            Self::begin_move(&ctx);
        }
        Self::continue_move(&ctx);
        ui.painter().text(pos2(bar.left() + 14.0, bar.center().y), Align2::LEFT_CENTER, "Cr1TiFy", FontId::proportional(11.5), muted);
        let mut leave = false;
        for (i, label) in ["Minimize", "Back to the full window", "Close"].into_iter().enumerate() {
            let cell = Rect::from_min_size(pos2(bar.right() - (3 - i) as f32 * BUTTON, bar.top()), vec2(BUTTON, BAR));
            let resp = ui.interact(cell, ui.scope_id().with(("mini button", i)), Sense::click()).on_hover_text(label);
            if resp.hovered() {
                let fill = if i == 2 { Color32::from_rgb(232, 17, 35) } else { Color32::from_white_alpha(28) };
                ui.painter().rect_filled(cell, 0.0, fill);
            }
            let stroke = Stroke::new(1.2, if resp.hovered() && i == 2 { Color32::WHITE } else { text });
            let c = cell.center();
            match i {
                0 => {
                    ui.painter().hline(c.x - 5.0..=c.x + 5.0, c.y, stroke);
                }
                1 => {
                    ui.painter().rect_stroke(Rect::from_center_size(c, vec2(10.0, 10.0)), 0.0, stroke, egui::StrokeKind::Inside);
                }
                _ => {
                    ui.painter().line_segment([pos2(c.x - 5.0, c.y - 5.0), pos2(c.x + 5.0, c.y + 5.0)], stroke);
                    ui.painter().line_segment([pos2(c.x - 5.0, c.y + 5.0), pos2(c.x + 5.0, c.y - 5.0)], stroke);
                }
            }
            if resp.clicked() {
                match i {
                    0 => ctx.send_viewport_cmd(ViewportCommand::Minimized(true)),
                    1 => leave = true,
                    _ => ctx.send_viewport_cmd(ViewportCommand::Close),
                }
            }
        }
        if leave {
            self.mini_request = Some(false);
        }

        // Cover on the left, the song above the controls on the right.
        let body = Rect::from_min_max(pos2(rect.left(), bar.bottom()), rect.max);
        let cover = Rect::from_min_size(pos2(body.left() + 14.0, body.center().y - COVER / 2.0), vec2(COVER, COVER));
        match &self.texture {
            Some((_, tex)) => {
                egui::Image::new(tex).corner_radius(corner(6.0, cover)).fit_to_exact_size(cover.size()).paint_at(ui, cover);
            }
            None => {
                ui.painter().rect_filled(cover, 6.0, Color32::from_white_alpha(18));
            }
        }
        let text_x = cover.right() + 14.0;
        let width = (rect.right() - 14.0 - text_x).max(60.0);
        let (name, artists) = match self.app.current_track() {
            Some(t) => (t.name.clone(), t.artist_names()),
            None => ("Nothing is playing".to_owned(), String::new()),
        };

        // The button that makes the player big again, top right of the body.
        let expand = Rect::from_min_size(pos2(rect.right() - 14.0 - EXPAND, body.top() + 6.0), vec2(EXPAND, EXPAND));
        let resp = ui.interact(expand, ui.scope_id().with("mini expand"), Sense::click()).on_hover_text("Back to the full window");
        if resp.hovered() {
            ui.painter().rect_filled(expand, 6.0, Color32::from_white_alpha(28));
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        icons::paint(ui.painter(), expand.shrink(6.0), Icon::Mini, if resp.hovered() { text } else { muted }, false);
        if resp.clicked() {
            self.mini_request = Some(false);
        }

        // Song and artist sit centered over the controls below them, and start at the left
        // edge when they are too long to fit.
        let room = (width - 2.0 * (EXPAND + 8.0)).max(40.0);
        let cx = text_x + width / 2.0;
        let clip = Rect::from_center_size(pos2(cx, body.top() + 28.0), vec2(room, 44.0));
        let painter = ui.painter().with_clip_rect(clip);
        for (line, font, color, y) in [(name, 15.0, text, 16.0), (artists, 12.5, muted, 36.0)] {
            let galley = painter.layout_no_wrap(line, FontId::proportional(font), color);
            let left = if galley.size().x <= clip.width() { cx - galley.size().x / 2.0 } else { clip.left() };
            painter.galley(pos2(left, body.top() + y - galley.size().y / 2.0), galley, color);
        }

        let controls = Rect::from_min_max(pos2(text_x, body.bottom() - 84.0), pos2(rect.right() - 14.0, body.bottom() - 4.0));
        ui.scope_builder(UiBuilder::new().max_rect(controls), |ui| self.player_center(ui));
    }
}
