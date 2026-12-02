//! The window's own title bar and resize edges. The window has no system frame, so the
//! bar draws the icon, the title and the minimize, maximize and close buttons, moves the
//! window when dragged and maximizes it on a double click.

use egui::{CursorIcon, ResizeDirection, ViewportCommand};

use super::*;

pub(super) const BAR_HEIGHT: f32 = 34.0;
const BUTTON_WIDTH: f32 = 46.0;
/// Width of the invisible border that resizes the window.
const EDGE: f32 = 5.0;
const CLOSE_HOVER: Color32 = Color32::from_rgb(232, 17, 35);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Button {
    Minimize,
    Maximize,
    Close,
}

impl GuiApp {
    pub(super) fn draw_titlebar(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        let th = self.theme.clone();
        let rect = ui.max_rect();
        let own = th.style(&["titlebar"], false);
        let body = th.style(&["body"], false);
        let bg = own.background.or(body.background).map_or(Color32::from_rgb(24, 24, 24), Fill::color);
        let text = own.color.or(body.color).unwrap_or(Color32::WHITE);
        ui.painter().rect_filled(rect, 0.0, bg);

        // The icon and the title, and everything left of the buttons moves the window.
        let drag = Rect::from_min_max(rect.min, pos2(rect.right() - 3.0 * BUTTON_WIDTH, rect.bottom()));
        let resp = ui.interact(drag, ui.scope_id().with("titlebar drag"), Sense::click_and_drag());
        if resp.drag_started_by(egui::PointerButton::Primary) {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }
        if resp.double_clicked() {
            ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
        }
        let icon = self.brand_texture(&ctx);
        let icon_rect = Rect::from_center_size(pos2(rect.left() + 20.0, rect.center().y), vec2(16.0, 16.0));
        egui::Image::new(&icon).fit_to_exact_size(icon_rect.size()).paint_at(ui, icon_rect);
        ui.painter().text(
            pos2(rect.left() + 36.0, rect.center().y),
            Align2::LEFT_CENTER,
            "Cr1TiFy",
            FontId::proportional(12.5),
            text.gamma_multiply(0.85),
        );

        for (i, button) in [Button::Minimize, Button::Maximize, Button::Close].into_iter().enumerate() {
            let x = rect.right() - (3 - i) as f32 * BUTTON_WIDTH;
            let cell = Rect::from_min_size(pos2(x, rect.top()), vec2(BUTTON_WIDTH, rect.height()));
            let resp = ui.interact(cell, ui.scope_id().with(("titlebar button", i)), Sense::click());
            let hover = resp.hovered();
            if hover {
                let fill = if button == Button::Close { CLOSE_HOVER } else { Color32::from_white_alpha(28) };
                ui.painter().rect_filled(cell, 0.0, fill);
            }
            let color = if hover && button == Button::Close { Color32::WHITE } else { text };
            paint_button(ui.painter(), cell.center(), button, maximized, color);
            if resp.clicked() {
                ctx.send_viewport_cmd(match button {
                    Button::Minimize => ViewportCommand::Minimized(true),
                    Button::Maximize => ViewportCommand::Maximized(!maximized),
                    Button::Close => ViewportCommand::Close,
                });
            }
        }
    }

    /// Lets the window be resized from its edges and corners, which the missing system
    /// frame does not do.
    pub(super) fn handle_resize_edges(&self, ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().maximized.unwrap_or(false) || i.viewport().fullscreen.unwrap_or(false)) {
            return;
        }
        let screen = ctx.content_rect();
        let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else { return };
        let left = pos.x < screen.left() + EDGE;
        let right = pos.x > screen.right() - EDGE;
        let top = pos.y < screen.top() + EDGE;
        let bottom = pos.y > screen.bottom() - EDGE;
        let (direction, cursor) = match (left, right, top, bottom) {
            (true, _, true, _) => (ResizeDirection::NorthWest, CursorIcon::ResizeNwSe),
            (_, true, true, _) => (ResizeDirection::NorthEast, CursorIcon::ResizeNeSw),
            (true, _, _, true) => (ResizeDirection::SouthWest, CursorIcon::ResizeNeSw),
            (_, true, _, true) => (ResizeDirection::SouthEast, CursorIcon::ResizeNwSe),
            (true, ..) => (ResizeDirection::West, CursorIcon::ResizeHorizontal),
            (_, true, ..) => (ResizeDirection::East, CursorIcon::ResizeHorizontal),
            (_, _, true, _) => (ResizeDirection::North, CursorIcon::ResizeVertical),
            (_, _, _, true) => (ResizeDirection::South, CursorIcon::ResizeVertical),
            _ => return,
        };
        ctx.set_cursor_icon(cursor);
        if ctx.input(|i| i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(ViewportCommand::BeginResize(direction));
        }
    }
}

/// The glyph of a window button, centered on `c`.
fn paint_button(painter: &egui::Painter, c: egui::Pos2, button: Button, maximized: bool, color: Color32) {
    let stroke = Stroke::new(1.2, color);
    match button {
        Button::Minimize => {
            painter.hline(c.x - 5.0..=c.x + 5.0, c.y, stroke);
        }
        Button::Maximize if maximized => {
            // Two overlapping squares: the window can be restored.
            painter.rect_stroke(Rect::from_min_size(pos2(c.x - 5.0, c.y - 2.0), vec2(7.0, 7.0)), 0.0, stroke, egui::StrokeKind::Inside);
            painter.line_segment([pos2(c.x - 2.0, c.y - 2.0), pos2(c.x - 2.0, c.y - 5.0)], stroke);
            painter.line_segment([pos2(c.x - 2.0, c.y - 5.0), pos2(c.x + 5.0, c.y - 5.0)], stroke);
            painter.line_segment([pos2(c.x + 5.0, c.y - 5.0), pos2(c.x + 5.0, c.y + 2.0)], stroke);
            painter.line_segment([pos2(c.x + 5.0, c.y + 2.0), pos2(c.x + 2.0, c.y + 2.0)], stroke);
        }
        Button::Maximize => {
            painter.rect_stroke(Rect::from_center_size(c, vec2(10.0, 10.0)), 0.0, stroke, egui::StrokeKind::Inside);
        }
        Button::Close => {
            painter.line_segment([pos2(c.x - 5.0, c.y - 5.0), pos2(c.x + 5.0, c.y + 5.0)], stroke);
            painter.line_segment([pos2(c.x - 5.0, c.y + 5.0), pos2(c.x + 5.0, c.y - 5.0)], stroke);
        }
    }
}
