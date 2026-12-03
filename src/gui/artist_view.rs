//! The page of an artist: the best known songs and the releases as cards. It opens from a
//! search suggestion, a top artist in the statistics or on the home page and the followed
//! artists, and takes the place of the normal content like the lyrics do.

use super::*;
use crate::models::Artist;
use crate::tui::app::artist_id;

/// How many songs the "Popular" list shows.
const POPULAR: usize = 5;

/// Which releases the discography shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Disco {
    #[default]
    All,
    /// Albums, EPs and compilations.
    Albums,
    Singles,
}

/// Spotify calls EPs "single" as well, so a release with four songs or more counts as an EP.
pub(super) fn is_single(album: &Album) -> bool {
    album.album_type.as_deref() == Some("single") && album.total_tracks.unwrap_or(1) <= 3
}

impl Disco {
    pub(super) fn shows(self, album: &Album) -> bool {
        match self {
            Disco::All => true,
            Disco::Albums => !is_single(album),
            Disco::Singles => is_single(album),
        }
    }
}

/// "2024  \u{b7}  Album".
fn release_line(album: &Album) -> String {
    let year = album.release_date.as_deref().and_then(|d| d.get(..4)).unwrap_or("");
    let kind = match album.album_type.as_deref() {
        Some("single") if is_single(album) => "Single",
        Some("single") => "EP",
        Some("compilation") => "Compilation",
        _ => "Album",
    };
    if year.is_empty() { kind.to_owned() } else { format!("{year}  \u{b7}  {kind}") }
}

impl GuiApp {
    pub(super) fn overlay_open(&self) -> bool {
        self.show_lyrics || self.show_stats || self.show_artist || self.show_releases || self.show_now || self.show_settings
    }

    /// Shows the page of `artist` and loads what it needs.
    pub(super) fn open_artist_page(&mut self, artist: &Artist, image: Option<String>) {
        self.close_overlays();
        self.show_artist = true;
        let actions = self.app.open_artist(artist, image);
        self.run(actions);
    }

    /// The page of an artist known by a card or a suggestion: only name, URI and picture.
    pub(super) fn open_artist_by_uri(&mut self, uri: &str, name: &str, image: Option<String>) {
        if artist_id(uri).is_none() {
            return;
        }
        let artist = Artist { id: artist_id(uri).map(str::to_owned), name: name.to_owned(), uri: uri.to_owned(), genres: Vec::new(), images: Vec::new() };
        self.open_artist_page(&artist, image);
    }

    /// Opens an album from any place: it takes over the Albums tab.
    pub(super) fn open_album_by_uri(&mut self, id: String, name: String, uri: String, image: Option<String>) {
        if let Some(image) = image {
            self.album_covers.insert(uri.clone(), image);
        }
        self.close_overlays();
        self.library_tab = Tab::Albums;
        let mut actions = self.app.switch_tab(Tab::Albums);
        actions.push(Action::LoadAlbum { id, name, uri, offset: 0 });
        self.run(actions);
    }

    pub(super) fn draw_artist(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let Some(view) = self.app.artist.clone() else { return };
        let th = self.theme.clone();
        let title_st = th.style(&["title"], false);
        let muted = th.color(&["muted"], Color32::GRAY);
        let title = th.color(&["title"], Color32::WHITE);
        let mut actions = Vec::new();
        let mut open_album: Option<(String, String, String, Option<String>)> = None;
        ui.scope_builder(UiBuilder::new().max_rect(rect.shrink(28.0)), |ui| {
            egui::ScrollArea::vertical().id_salt("artist page").auto_shrink([false, false]).show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    let size = 168.0;
                    let (img, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
                    match view.image.as_deref().and_then(|u| self.thumb(u)) {
                        Some(tex) => {
                            egui::Image::new(&tex).corner_radius(CornerRadius::same(255)).fit_to_exact_size(img.size()).paint_at(ui, img);
                        }
                        None => {
                            ui.painter().circle_filled(img.center(), size / 2.0, Color32::from_white_alpha(18));
                        }
                    }
                    ui.add_space(18.0);
                    ui.vertical(|ui| {
                        ui.add_space(14.0);
                        ui.label(rich("ARTIST", 11.0, muted));
                        ui.label(rich(&view.name, title_st.font_size.unwrap_or(30.0) + 12.0, title_st.color.unwrap_or(Color32::WHITE)));
                        if !view.genres.is_empty() {
                            ui.label(rich(view.genres.iter().take(3).cloned().collect::<Vec<_>>().join(", "), 14.0, muted));
                        }
                        ui.add_space(10.0);
                        if self.round_play_button(ui, 48.0).clicked() {
                            actions.push(Action::Play(PlayTarget::Context(view.uri.clone())));
                        }
                    });
                });
                ui.add_space(20.0);

                if view.loading {
                    ui.label(rich("Loading...", 14.0, muted));
                } else if let Some(error) = &view.error {
                    ui.label(rich(format!("Could not load this artist: {error}"), 14.0, Color32::from_rgb(255, 107, 107)));
                }
                if !view.tracks.is_empty() {
                    ui.label(rich("Popular", 22.0, title));
                    ui.add_space(6.0);
                    for (i, track) in view.tracks.iter().take(POPULAR).enumerate() {
                        let image = track.album.as_ref().and_then(|a| image_url(&a.images));
                        let album = track.album.as_ref().map(|a| a.name.as_str()).unwrap_or("");
                        if self.stat_row(ui, ("atrack", i), i + 1, image.as_deref(), &track.name, album, false, Some(Subject::from_track(track))) {
                            let uris = view.tracks.iter().skip(i).map(|t| t.uri.clone()).collect();
                            actions.push(Action::Play(PlayTarget::Uris(uris)));
                        }
                    }
                    ui.add_space(20.0);
                }
                if !view.albums.is_empty() {
                    ui.horizontal(|ui| {
                        ui.label(rich("Discography", 22.0, title));
                        ui.add_space(12.0);
                        for (kind, label) in [(Disco::All, "All"), (Disco::Albums, "Albums & EPs"), (Disco::Singles, "Singles")] {
                            if ui.selectable_label(self.disco == kind, rich(label, 14.0, Color32::PLACEHOLDER)).clicked() {
                                self.disco = kind;
                            }
                        }
                    });
                    ui.add_space(8.0);
                    let cols = self.card_columns(ui.available_width());
                    let h = self.card_height();
                    let shown: Vec<&Album> = view.albums.iter().filter(|a| self.disco.shows(a)).collect();
                    if shown.is_empty() {
                        ui.label(rich("Nothing of this kind", 14.0, muted));
                    }
                    for (r, chunk) in shown.chunks(cols).enumerate() {
                        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
                        for (c, album) in chunk.iter().enumerate() {
                            let card = Card { title: album.name.clone(), subtitle: release_line(album), uri: album.uri.clone(), image: image_url(&album.images) };
                            let rect = self.card_rect(row, c);
                            match self.card(ui, rect, 5000 + r * cols + c, &card, false) {
                                Some(CardEvent::Open) => {
                                    if let Some(id) = album.id.clone() {
                                        open_album = Some((id, album.name.clone(), album.uri.clone(), card.image.clone()));
                                    }
                                }
                                Some(CardEvent::Play) => actions.push(Action::Play(PlayTarget::Context(album.uri.clone()))),
                                None => {}
                            }
                        }
                        ui.add_space(CARD_GAP);
                    }
                }
                ui.add_space(20.0);
            });
        });
        self.run(actions);
        if let Some((id, name, uri, image)) = open_album {
            self.open_album_by_uri(id, name, uri, image);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_release_line_has_year_and_kind() {
        let album = |date: Option<&str>, kind: Option<&str>| -> Album {
            serde_json::from_value(serde_json::json!({ "name": "x", "release_date": date, "album_type": kind })).unwrap()
        };
        assert_eq!(release_line(&album(Some("2024-05-03"), Some("single"))), "2024  \u{b7}  Single");
        assert_eq!(release_line(&album(Some("1999"), Some("album"))), "1999  \u{b7}  Album");
        assert_eq!(release_line(&album(None, None)), "Album");
    }

    #[test]
    fn eps_count_with_the_albums_and_the_discography_can_be_filtered() {
        let release = |kind: &str, tracks: u32| -> Album {
            serde_json::from_value(serde_json::json!({ "name": "x", "album_type": kind, "total_tracks": tracks })).unwrap()
        };
        let (single, ep, album, compilation) = (release("single", 2), release("single", 5), release("album", 12), release("compilation", 20));
        assert_eq!(release_line(&ep), "EP");
        for a in [&single, &ep, &album, &compilation] {
            assert!(Disco::All.shows(a));
        }
        assert!(Disco::Singles.shows(&single) && !Disco::Singles.shows(&ep) && !Disco::Singles.shows(&album));
        assert!(!Disco::Albums.shows(&single) && Disco::Albums.shows(&ep) && Disco::Albums.shows(&album) && Disco::Albums.shows(&compilation));
    }
}
