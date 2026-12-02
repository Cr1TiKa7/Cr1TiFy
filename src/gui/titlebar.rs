//! The window's own title bar and resize edges. The window has no system frame, so the
//! bar draws the icon, the title and the minimize, maximize and close buttons, moves the
//! window when dragged and maximizes it on a double click.

use egui::{CursorIcon, ResizeDirection, ViewportCommand};

use super::*;

pub(super) const BAR_HEIGHT: f32 = 34.0;
const BUTTON_WIDTH: f32 = 46.0;
/// Width of the invisible border that resizes the window.
const EDGE: f32 = 5.0;
/// Two presses on the bar within this many seconds are a double click.
const DOUBLE_CLICK_SECS: f64 = 0.45;
/// Where the start of a window move is kept.
const MOVE_KEY: &str = "cr1tify window move";
/// Room left of the window buttons for the button of the mini player.
const MINI_SLOT: f32 = 40.0;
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
        let drag = Rect::from_min_max(rect.min, pos2(rect.right() - 3.0 * BUTTON_WIDTH - MINI_SLOT, rect.bottom()));
        let resp = ui.interact(drag, ui.scope_id().with("titlebar drag"), Sense::click_and_drag());
        // The window starts moving the moment the button goes down, not after egui has seen a
        // drag: the system takes over the mouse, so a drag that needs movement first can be
        // lost to a slow first move. That swallows egui's own double click, so a second press
        // shortly after the first one is recognized here and maximizes instead.
        let field = self.search_field_rect(rect);
        let on_field = ctx.input(|i| i.pointer.hover_pos()).is_some_and(|p| field.contains(p));
        if resp.hovered() && !on_field && ctx.input(|i| i.pointer.primary_pressed()) {
            let now = ctx.input(|i| i.time);
            let key = ui.scope_id().with("titlebar last press");
            let last: Option<f64> = ctx.data(|d| d.get_temp(key));
            if last.is_some_and(|t| now - t < DOUBLE_CLICK_SECS) {
                ctx.data_mut(|d| d.remove_temp::<f64>(key));
                ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
            } else {
                ctx.data_mut(|d| d.insert_temp(key, now));
                Self::begin_move(&ctx);
            }
        }
        Self::continue_move(&ctx);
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

        self.draw_search_box(ui, rect);

        let slot = Rect::from_min_size(pos2(rect.right() - 3.0 * BUTTON_WIDTH - MINI_SLOT, rect.top()), vec2(MINI_SLOT, rect.height()));
        let mini = ui.interact(slot, ui.scope_id().with("mini button"), Sense::click()).on_hover_text("Mini player");
        let color = if mini.hovered() { text } else { text.gamma_multiply(0.75) };
        icons::paint(ui.painter(), Rect::from_center_size(slot.center(), vec2(16.0, 16.0)), Icon::Mini, color, false);
        if mini.clicked() {
            self.toggle_mini();
        }

        Self::draw_window_buttons(ui, &ctx, rect, text);
    }

    /// Minimize, maximize and close at the right end of the bar `rect`.
    pub(super) fn draw_window_buttons(ui: &mut egui::Ui, ctx: &egui::Context, rect: Rect, text: Color32) {
        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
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

    /// Starts moving the window. The system's own move (`StartDrag`) gets lost when it is
    /// asked for at a bad moment (winit keeps a "dragging" flag that only a finished move
    /// clears, so one failed start can block every later one, for example right after the
    /// window opened). So on Windows the window is moved by hand: the mouse position on the
    /// screen at the start and the window position are kept, and every frame the window goes
    /// to its start position plus how far the mouse has moved.
    pub(super) fn begin_move(ctx: &egui::Context) {
        let outer = ctx.input(|i| i.viewport().outer_rect);
        match (cursor_on_screen(), outer) {
            (Some(cursor), Some(outer)) => {
                ctx.data_mut(|d| d.insert_temp(egui::Id::NULL.with(MOVE_KEY), (cursor, outer.min)));
            }
            _ => ctx.send_viewport_cmd(ViewportCommand::StartDrag),
        }
    }

    pub(super) fn continue_move(ctx: &egui::Context) {
        let key = egui::Id::NULL.with(MOVE_KEY);
        let Some((start, outer)) = ctx.data(|d| d.get_temp::<(egui::Pos2, egui::Pos2)>(key)) else { return };
        if !ctx.input(|i| i.pointer.primary_down()) {
            ctx.data_mut(|d| d.remove_temp::<(egui::Pos2, egui::Pos2)>(key));
            return;
        }
        let Some(now) = cursor_on_screen() else { return };
        let scale = ctx.input(|i| i.viewport().native_pixels_per_point.unwrap_or(1.0)).max(0.1);
        ctx.send_viewport_cmd(ViewportCommand::OuterPosition(outer + (now - start) / scale));
        ctx.request_repaint();
    }

    /// Lets the window be resized from its edges and corners, which the missing system
    /// frame does not do.
    pub(super) fn handle_resize_edges(ctx: &egui::Context) {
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

/// The mouse position on the screen in pixels.
#[cfg(windows)]
fn cursor_on_screen() -> Option<egui::Pos2> {
    use windows_sys::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};
    let mut p = POINT { x: 0, y: 0 };
    // SAFETY: `p` is a valid POINT the call writes to.
    (unsafe { GetCursorPos(&mut p) } != 0).then(|| pos2(p.x as f32, p.y as f32))
}

#[cfg(not(windows))]
fn cursor_on_screen() -> Option<egui::Pos2> {
    None
}
