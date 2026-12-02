//! The search field in the title bar, always visible like in Spotify, and the list of
//! suggestions that drops down under it while typing. A suggestion opens the item (plays a
//! song, opens an album or playlist); Enter shows the full results page.

use super::*;
use crate::models::SearchResults;

/// How long after the last key the suggestions are asked for.
const SUGGEST_DELAY: Duration = Duration::from_millis(250);
const ROW_HEIGHT: f32 = 40.0;
const FIELD_HEIGHT: f32 = 26.0;
/// How many suggestions of each kind are shown.
const PER_KIND: [(Kind, usize); 4] = [(Kind::Artist, 2), (Kind::Track, 4), (Kind::Album, 2), (Kind::Playlist, 2)];

#[derive(Default)]
pub(super) struct SearchBox {
    /// The text the suggestions were asked for last, so a text is asked once.
    asked: String,
    /// When the typing has paused long enough to ask.
    due: Option<Instant>,
    /// Where the suggestions were drawn in the last frame, `None` while they are closed.
    dropdown: Option<Rect>,
    /// The suggestion chosen with the arrow keys (0 is the plain search).
    selected: Option<usize>,
    /// Set by the command palette to put the cursor into the field.
    pub(super) focus: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Search for the typed text.
    Query,
    Artist,
    Track,
    Album,
    Playlist,
}

impl Kind {
    fn heading(self) -> &'static str {
        match self {
            Kind::Query => "",
            Kind::Artist => "Artists",
            Kind::Track => "Songs",
            Kind::Album => "Albums",
            Kind::Playlist => "Playlists",
        }
    }
}

/// One line of the suggestion list.
#[derive(Debug, Clone)]
struct Row {
    kind: Kind,
    title: String,
    subtitle: String,
    uri: String,
    id: Option<String>,
    image: Option<String>,
}

/// The lines for the typed `text`: the plain search first, then what Spotify suggested.
fn rows(text: &str, results: Option<&SearchResults>) -> Vec<Row> {
    let mut rows = vec![Row {
        kind: Kind::Query,
        title: format!("Search for \"{text}\""),
        subtitle: String::new(),
        uri: String::new(),
        id: None,
        image: None,
    }];
    let Some(results) = results else { return rows };
    for (kind, count) in PER_KIND {
        match kind {
            Kind::Artist => rows.extend(results.artists.iter().flat_map(|p| &p.items).take(count).map(|a| Row {
                kind,
                title: a.name.clone(),
                subtitle: "Artist".into(),
                uri: a.uri.clone(),
                id: a.id.clone(),
                image: image_url(&a.images),
            })),
            Kind::Track => rows.extend(results.tracks.iter().flat_map(|p| &p.items).take(count).map(|t| Row {
                kind,
                title: t.name.clone(),
                subtitle: format!("Song \u{b7} {}", t.artist_names()),
                uri: t.uri.clone(),
                id: None,
                image: t.album.as_ref().and_then(|a| image_url(&a.images)),
            })),
            Kind::Album => rows.extend(results.albums.iter().flat_map(|p| &p.items).take(count).map(|a| Row {
                kind,
                title: a.name.clone(),
                subtitle: format!("Album \u{b7} {}", a.artists.iter().map(|x| x.name.as_str()).collect::<Vec<_>>().join(", ")),
                uri: a.uri.clone(),
                id: a.id.clone(),
                image: image_url(&a.images),
            })),
            Kind::Playlist => rows.extend(results.playlists.iter().flat_map(|p| &p.items).take(count).map(|p| Row {
                kind,
                title: p.name.clone(),
                subtitle: match p.owner.as_ref().and_then(|o| o.display_name.as_deref()) {
                    Some(owner) => format!("Playlist \u{b7} {owner}"),
                    None => "Playlist".into(),
                },
                uri: p.uri.clone(),
                id: p.id.clone(),
                image: image_url(&p.images),
            })),
            Kind::Query => {}
        }
    }
    rows
}

impl GuiApp {
    /// Where the search field sits in the title bar: centered, between the title and the
    /// window buttons.
    pub(super) fn search_field_rect(&self, bar: Rect) -> Rect {
        let room = (bar.width() - 360.0).max(140.0);
        let width = (bar.width() * 0.42).clamp(180.0, 460.0).min(room);
        Rect::from_center_size(bar.center(), vec2(width, FIELD_HEIGHT))
    }

    /// Draws the field and, while it is in use, the suggestions.
    pub(super) fn draw_search_box(&mut self, ui: &mut egui::Ui, bar: Rect) {
        let ctx = ui.ctx().clone();
        let th = self.theme.clone();
        let muted = th.color(&["muted"], Color32::GRAY);
        let accent = th.color(&["accent"], Color32::GREEN);
        let field = self.search_field_rect(bar);
        let id = ui.scope_id().with("search field");
        let mut actions = Vec::new();

        let wants_focus = ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::K)) | std::mem::take(&mut self.search.focus);
        let had_focus = ctx.memory(|m| m.has_focus(id));
        let text = self.app.search_input.trim().to_owned();
        let suggested = self.app.suggestions.as_ref().map(|(_, r)| r);
        let list = if text.is_empty() { Vec::new() } else { rows(&text, suggested) };

        // Arrow keys walk through the suggestions while the field has the focus.
        if had_focus && !list.is_empty() {
            let (down, up) = ctx.input_mut(|i| {
                (i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown), i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp))
            });
            let last = list.len() - 1;
            if down {
                self.search.selected = Some(self.search.selected.map_or(0, |s| (s + 1).min(last)));
            }
            if up {
                self.search.selected = match self.search.selected {
                    Some(s) if s > 0 => Some(s - 1),
                    _ => None,
                };
            }
        }

        let painter = ui.painter();
        painter.rect_filled(field, FIELD_HEIGHT / 2.0, Color32::from_white_alpha(if had_focus { 30 } else { 18 }));
        if had_focus {
            painter.rect_stroke(field, FIELD_HEIGHT / 2.0, Stroke::new(1.0, accent), egui::StrokeKind::Inside);
        }
        icons::paint(painter, Rect::from_center_size(pos2(field.left() + 15.0, field.center().y), vec2(14.0, 14.0)), Icon::Search, muted, false);
        let inner = Rect::from_min_max(pos2(field.left() + 30.0, field.top()), pos2(field.right() - 28.0, field.bottom()));
        let edit = ui.put(
            inner,
            egui::TextEdit::singleline(&mut self.app.search_input)
                .id(id)
                .frame(egui::Frame::NONE)
                .hint_text("What do you want to listen to?")
                .font(FontId::proportional(13.0))
                .margin(vec2(0.0, 0.0))
                .min_size(inner.size())
                .align(Align2::LEFT_CENTER)
                .desired_width(inner.width()),
        );
        if wants_focus {
            edit.request_focus();
        }
        if !self.app.search_input.is_empty() {
            let clear = Rect::from_center_size(pos2(field.right() - 14.0, field.center().y), vec2(20.0, 20.0));
            let resp = ui.interact(clear, id.with("clear"), Sense::click());
            let c = clear.center();
            let stroke = Stroke::new(1.2, if resp.hovered() { Color32::WHITE } else { muted });
            ui.painter().line_segment([pos2(c.x - 3.5, c.y - 3.5), pos2(c.x + 3.5, c.y + 3.5)], stroke);
            ui.painter().line_segment([pos2(c.x - 3.5, c.y + 3.5), pos2(c.x + 3.5, c.y - 3.5)], stroke);
            if resp.clicked() {
                self.app.search_input.clear();
                self.app.suggestions = None;
                self.search = SearchBox::default();
                edit.request_focus();
            }
        }

        if edit.changed() {
            self.search.selected = None;
            if self.app.search_input.trim().is_empty() {
                self.app.suggestions = None;
                self.search.asked.clear();
                self.search.due = None;
            } else {
                self.search.due = Some(Instant::now() + SUGGEST_DELAY);
            }
        }
        if let Some(due) = self.search.due {
            let now = Instant::now();
            if now >= due {
                self.search.due = None;
                let query = self.app.search_input.trim().to_owned();
                if !query.is_empty() && query != self.search.asked {
                    self.search.asked = query.clone();
                    actions.push(Action::Suggest(query));
                }
            } else {
                ctx.request_repaint_after(due - now);
            }
        }

        // Enter: the chosen suggestion, otherwise the plain search.
        let enter = edit.lost_focus() && ctx.input(|i| i.key_pressed(egui::Key::Enter));
        let mut choice: Option<Row> = None;
        if enter && !list.is_empty() {
            choice = Some(list[self.search.selected.unwrap_or(0).min(list.len() - 1)].clone());
        }
        if had_focus && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            edit.surrender_focus();
            self.search.dropdown = None;
        }

        // The suggestions stay while the field has the focus, and while the pointer is on
        // them (a click takes the focus away from the field before it counts).
        let on_dropdown = self.search.dropdown.is_some_and(|r| ctx.pointer_hover_pos().is_some_and(|p| r.contains(p)));
        let open = (had_focus || edit.has_focus() || on_dropdown) && !list.is_empty() && choice.is_none();
        if open {
            if let Some(row) = self.draw_suggestions(&ctx, id, field, &list) {
                choice = Some(row);
            }
        } else {
            self.search.dropdown = None;
        }

        if let Some(row) = choice {
            actions.extend(self.choose_suggestion(&ctx, id, &row));
        }
        self.run(actions);
    }

    /// The dropdown under the field. Returns the line that was clicked.
    fn draw_suggestions(&mut self, ctx: &egui::Context, field_id: egui::Id, field: Rect, list: &[Row]) -> Option<Row> {
        let th = self.theme.clone();
        let muted = th.color(&["muted"], Color32::GRAY);
        let title_color = th.color(&["title"], Color32::WHITE);
        let popup = th.style(&["popup"], false);
        let bg = popup.background.map_or(Color32::from_gray(42), Fill::color);
        let max_height = (ctx.content_rect().height() - field.bottom() - 120.0).max(160.0);
        let selected = self.search.selected;
        let mut clicked = None;
        let mut hovered = None;
        let response = egui::Area::new(field_id.with("suggestions"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos2(field.left(), field.bottom() + 6.0))
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(bg)
                    .corner_radius(10.0)
                    .stroke(Stroke::new(1.0, Color32::from_white_alpha(26)))
                    .inner_margin(6.0)
                    .show(ui, |ui| {
                        ui.set_width(field.width() - 12.0);
                        ui.spacing_mut().item_spacing.y = 0.0;
                        egui::ScrollArea::vertical().max_height(max_height).auto_shrink([false, true]).show(ui, |ui| {
                            let mut section = Kind::Query;
                            for (i, row) in list.iter().enumerate() {
                                if row.kind != section {
                                    section = row.kind;
                                    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
                                    ui.painter().text(
                                        pos2(head.left() + 8.0, head.bottom() - 6.0),
                                        Align2::LEFT_BOTTOM,
                                        section.heading(),
                                        FontId::proportional(11.5),
                                        muted,
                                    );
                                }
                                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::click());
                                if resp.hovered() {
                                    hovered = Some(i);
                                }
                                if resp.hovered() || selected == Some(i) {
                                    ui.painter().rect_filled(rect, 6.0, Color32::from_white_alpha(22));
                                }
                                let thumb = Rect::from_min_size(pos2(rect.left() + 6.0, rect.center().y - 15.0), vec2(30.0, 30.0));
                                if row.kind == Kind::Query {
                                    icons::paint(ui.painter(), thumb.shrink(7.0), Icon::Search, muted, false);
                                } else {
                                    let radius = if row.kind == Kind::Artist { 15.0 } else { 4.0 };
                                    match row.image.as_deref().and_then(|u| self.thumb(u)) {
                                        Some(tex) => {
                                            egui::Image::new(&tex)
                                                .corner_radius(corner(radius, thumb))
                                                .fit_to_exact_size(thumb.size())
                                                .paint_at(ui, thumb);
                                        }
                                        None => {
                                            ui.painter().rect_filled(thumb, radius, Color32::from_white_alpha(14));
                                        }
                                    }
                                }
                                let painter = ui.painter().with_clip_rect(Rect::from_min_max(
                                    pos2(thumb.right() + 4.0, rect.top()),
                                    pos2(rect.right() - 6.0, rect.bottom()),
                                ));
                                let x = thumb.right() + 10.0;
                                if row.subtitle.is_empty() {
                                    painter.text(pos2(x, rect.center().y), Align2::LEFT_CENTER, &row.title, FontId::proportional(13.5), title_color);
                                } else {
                                    painter.text(pos2(x, rect.center().y - 8.0), Align2::LEFT_CENTER, &row.title, FontId::proportional(13.5), title_color);
                                    painter.text(pos2(x, rect.center().y + 8.0), Align2::LEFT_CENTER, &row.subtitle, FontId::proportional(11.5), muted);
                                }
                                if resp.clicked() {
                                    clicked = Some(row.clone());
                                }
                            }
                        });
                    });
            });
        self.search.dropdown = Some(response.response.rect);
        if hovered.is_some() {
            self.search.selected = None;
        }
        clicked
    }

    /// Does what a chosen suggestion stands for and closes the list.
    fn choose_suggestion(&mut self, ctx: &egui::Context, field: egui::Id, row: &Row) -> Vec<Action> {
        self.close_overlays();
        self.search.dropdown = None;
        self.search.selected = None;
        ctx.memory_mut(|m| m.surrender_focus(field));
        match row.kind {
            Kind::Query => {
                let mut actions = self.app.switch_tab(Tab::Search);
                actions.extend(self.app.submit_search());
                actions
            }
            Kind::Artist => {
                self.open_artist_by_uri(&row.uri, &row.title, row.image.clone());
                Vec::new()
            }
            Kind::Track => vec![Action::Play(PlayTarget::Uris(vec![row.uri.clone()]))],
            Kind::Album => {
                let Some(id) = row.id.clone() else { return Vec::new() };
                self.library_tab = Tab::Albums;
                let mut actions = self.app.switch_tab(Tab::Albums);
                actions.push(Action::LoadAlbum { id, name: row.title.clone(), uri: row.uri.clone(), offset: 0 });
                actions
            }
            Kind::Playlist => {
                let Some(id) = row.id.clone() else { return Vec::new() };
                self.library_tab = Tab::Playlists;
                let mut actions = self.app.switch_tab(Tab::Playlists);
                actions.push(Action::LoadPlaylist { id, name: row.title.clone(), uri: row.uri.clone(), offset: 0 });
                actions
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn results() -> SearchResults {
        serde_json::from_value(serde_json::json!({
            "artists": { "items": [{"name": "A1", "uri": "spotify:artist:1"}, {"name": "A2"}, {"name": "A3"}] },
            "tracks": { "items": [{"name": "T1", "uri": "spotify:track:1"}] },
            "albums": { "items": [{"name": "Al", "id": "x", "artists": [{"name": "P"}, {"name": "Q"}]}] },
            "playlists": { "items": [{"name": "Pl", "owner": {"id": "o", "display_name": "Me"}}] }
        }))
        .unwrap()
    }

    #[test]
    fn the_plain_search_always_comes_first() {
        let list = rows("daft", None);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].kind, Kind::Query);
        assert_eq!(list[0].title, "Search for \"daft\"");
    }

    #[test]
    fn suggestions_are_grouped_and_limited() {
        let list = rows("x", Some(&results()));
        let kinds: Vec<Kind> = list.iter().map(|r| r.kind).collect();
        assert_eq!(kinds, [Kind::Query, Kind::Artist, Kind::Artist, Kind::Track, Kind::Album, Kind::Playlist]);
        assert_eq!(list[3].subtitle, "Song \u{b7} ");
        assert_eq!(list[4].subtitle, "Album \u{b7} P, Q");
        assert_eq!(list[5].subtitle, "Playlist \u{b7} Me");
        assert_eq!(list[4].id.as_deref(), Some("x"));
    }
}
