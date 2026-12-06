//! The playlists in the sidebar and the pins that keep favourites at the top. Both layouts
//! of the sidebar use the same list: a "Pinned" group (in the order they were pinned) above
//! all the others.

use std::path::Path;

use super::*;

const PINS_FILE: &str = "pinned-playlists.txt";
/// An empty list is asked for again this often, this many times.
const RETRY_AFTER: Duration = Duration::from_secs(5);
const RETRIES: u8 = 3;

/// The pinned playlists (their URIs, one per line) saved in `dir`.
pub(super) fn load_pins(dir: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(dir.join(PINS_FILE)).unwrap_or_default();
    let mut pins: Vec<String> = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if !pins.iter().any(|p| p == line) {
            pins.push(line.to_owned());
        }
    }
    pins
}

pub(super) fn save_pins(dir: &Path, pins: &[String]) {
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::write(dir.join(PINS_FILE), pins.join("\n"));
}

/// Splits the playlists (`uris`, in library order) into the pinned ones, in the order of the
/// pins, and all others. A pin of a playlist that is not in the library any more is skipped.
pub(super) fn split_pinned(uris: &[String], pinned: &[String]) -> (Vec<usize>, Vec<usize>) {
    let first: Vec<usize> = pinned.iter().filter_map(|p| uris.iter().position(|u| u == p)).collect();
    let rest = (0..uris.len()).filter(|i| !first.contains(i)).collect();
    (first, rest)
}

/// Adds `uri` to the pins, or removes it when it is pinned already.
fn toggle(pins: &mut Vec<String>, uri: &str) {
    match pins.iter().position(|p| p == uri) {
        Some(i) => {
            pins.remove(i);
        }
        None => pins.push(uri.to_owned()),
    }
}

impl GuiApp {
    /// Pins the playlist, or takes the pin away.
    pub(super) fn toggle_pin(&mut self, uri: &str) {
        toggle(&mut self.pinned, uri);
        if let Some(dir) = &self.eq_dir {
            save_pins(dir, &self.pinned);
        }
    }

    /// The scrolling list of playlists. `compact` is the Spotube layout: one line per playlist
    /// in the shape of the other menu entries.
    pub(super) fn draw_sidebar_playlists(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>, compact: bool) {
        // A failed first request leaves the list empty: ask again a few times.
        if self.app.playlists.is_empty() && !cfg!(test) && self.playlist_retry.1 < RETRIES && self.playlist_retry.0.elapsed() > RETRY_AFTER {
            self.playlist_retry = (Instant::now(), self.playlist_retry.1 + 1);
            actions.push(Action::LoadPlaylists);
        }
        let th = self.theme.clone();
        let muted = th.style(&["sidebar"], false).color.unwrap_or(Color32::GRAY);
        let heading = th.style(&["sidebar-heading"], false);
        let (head_size, head_color) = (heading.font_size.unwrap_or(11.0), heading.color.unwrap_or(muted));
        let uris: Vec<String> = self.app.playlists.iter().map(|p| p.uri.clone()).collect();
        let names: Vec<String> = self.app.playlists.iter().map(|p| p.name.clone()).collect();
        let (pinned, others) = split_pinned(&uris, &self.pinned);

        // The bar stays visible, so it is clear that the list goes on.
        ui.style_mut().spacing.scroll = egui::style::ScrollStyle::solid();
        ui.style_mut().spacing.scroll.foreground_color = false;
        ui.style_mut().visuals.widgets.inactive.bg_fill = Color32::from_white_alpha(60);
        ui.style_mut().visuals.widgets.hovered.bg_fill = Color32::from_white_alpha(110);
        ui.style_mut().visuals.widgets.active.bg_fill = Color32::from_white_alpha(140);
        ui.style_mut().visuals.extreme_bg_color = Color32::from_white_alpha(12);

        let mut open = None;
        let mut toggle = None;
        egui::ScrollArea::vertical()
            .id_salt("sidebar playlists")
            .min_scrolled_height(0.0)
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (title, list, is_pinned) in [("PINNED", &pinned, true), ("PLAYLISTS", &others, false)] {
                    if list.is_empty() && (is_pinned || !pinned.is_empty() || !names.is_empty()) {
                        continue;
                    }
                    ui.horizontal(|ui| {
                        ui.add_space(if compact { 20.0 } else { 24.0 });
                        ui.label(rich(format!("{title}  ({})", list.len()), head_size, head_color));
                    });
                    ui.add_space(2.0);
                    for &i in list {
                        let (opened, pin) = self.playlist_row(ui, i, &names[i], is_pinned, compact);
                        if pin {
                            toggle = Some(uris[i].clone());
                        } else if opened {
                            open = Some(i);
                        }
                    }
                    ui.add_space(8.0);
                }
            });
        if let Some(uri) = toggle {
            self.toggle_pin(&uri);
        }
        if let Some(i) = open {
            self.close_overlays();
            actions.extend(self.open_playlist(i));
        }
    }

    /// One playlist. Returns whether the row was clicked and whether its pin was.
    fn playlist_row(&self, ui: &mut egui::Ui, id: usize, name: &str, pinned: bool, compact: bool) -> (bool, bool) {
        let height = if compact { 34.0 } else { 46.0 };
        let (full, resp) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
        let pin_rect = Rect::from_center_size(pos2(full.right() - 20.0, full.center().y), vec2(24.0, 24.0));
        let pin = ui.interact(pin_rect, ui.scope_id().with(("pin", id)), Sense::click());
        let hovered = resp.hovered() || pin.hovered();
        let pin = pin.on_hover_text(if pinned { "Unpin" } else { "Pin to the top" });

        let th = &self.theme;
        let st = th.style(&["sidebar-item"], hovered);
        let rect = if compact { full.shrink2(vec2(10.0, 1.0)) } else { full };
        if let Some(bg) = st.background {
            paint_fill(ui.painter(), rect, if compact { st.radius.unwrap_or(0.0) } else { 0.0 }, bg, None);
        }
        let color = st.color.unwrap_or(Color32::GRAY);
        let text_clip = Rect::from_min_max(rect.min, pos2(pin_rect.left(), rect.max.y));
        let painter = ui.painter().with_clip_rect(text_clip);
        let (x, y) = if compact { (rect.left() + 12.0, rect.center().y) } else { (rect.left() + 24.0, rect.top() + 15.0) };
        let title = elided(&painter, name, FontId::proportional(14.0), color, text_clip.right() - 4.0 - x);
        painter.galley(pos2(x, y - title.size().y / 2.0), title, color);
        if !compact {
            let cap = th.style(&["sidebar-caption"], false);
            painter.text(
                pos2(rect.left() + 24.0, rect.top() + 33.0),
                Align2::LEFT_CENTER,
                "PLAYLIST",
                FontId::proportional(cap.font_size.unwrap_or(10.0)),
                cap.color.unwrap_or(color),
            );
        }
        if hovered || pinned {
            let tint = if pinned { th.color(&["accent"], Color32::GREEN) } else { color.gamma_multiply(0.8) };
            icons::paint(ui.painter(), pin_rect.shrink(4.0), Icon::Pin, tint, pinned);
        }
        (resp.clicked(), pin.clicked())
    }

    /// Switches to the playlists and opens the playlist at `idx` of the loaded ones.
    pub(super) fn open_playlist(&mut self, idx: usize) -> Vec<Action> {
        self.library_tab = Tab::Playlists;
        // A playlist that is open is left first: its rows would take the click (select a song
        // of it and play that) instead of the list of playlists.
        if self.app.detail.as_ref().is_some_and(|d| d.tab == Tab::Playlists) {
            self.app.detail = None;
        }
        let mut actions = self.app.switch_tab(Tab::Playlists);
        actions.extend(self.app.select(idx));
        actions.extend(self.app.activate());
        actions
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn pinned_playlists_come_first_in_the_order_of_the_pins() {
        let uris = list(&["a", "b", "c", "d"]);
        assert_eq!(split_pinned(&uris, &[]), (vec![], vec![0, 1, 2, 3]));
        assert_eq!(split_pinned(&uris, &list(&["c", "a"])), (vec![2, 0], vec![1, 3]));
        // A pin of a playlist that is gone is skipped.
        assert_eq!(split_pinned(&uris, &list(&["x", "b"])), (vec![1], vec![0, 2, 3]));
    }

    #[test]
    fn a_second_toggle_removes_the_pin() {
        let mut pins = list(&["a"]);
        toggle(&mut pins, "b");
        assert_eq!(pins, list(&["a", "b"]));
        toggle(&mut pins, "a");
        assert_eq!(pins, list(&["b"]));
    }

    #[test]
    fn pins_are_saved_and_loaded_without_duplicates() {
        let dir = std::env::temp_dir().join(format!("cr1tify-pins-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(load_pins(&dir).is_empty());
        save_pins(&dir, &list(&["spotify:playlist:1", "spotify:playlist:2"]));
        assert_eq!(load_pins(&dir), list(&["spotify:playlist:1", "spotify:playlist:2"]));
        std::fs::write(dir.join(PINS_FILE), "x\n\n x \ny\n").unwrap();
        assert_eq!(load_pins(&dir), list(&["x", "y"]));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
