//! The page of an artist: the best known songs and the releases as cards. It opens from a
//! search suggestion, a top artist in the statistics or on the home page and the followed
//! artists, and takes the place of the normal content like the lyrics do.

use super::*;
use crate::models::{Artist, Track};
use crate::queue_playlist::DIRECT_LIMIT;
use crate::tui::app::{AlbumSongs, artist_id};
use crate::history;
use std::collections::HashMap;

/// How many songs the "Popular" list shows.
const POPULAR: usize = 5;
/// How many releases of the list are asked for their songs at the same time (Spotify limits
/// the app hard).
const SONGS_IN_FLIGHT: usize = 3;
const SONG_ROW: f32 = 30.0;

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

/// What starting a song of the list plays: the rest of its release and all releases after
/// it that the filter shows.
#[derive(Debug, PartialEq)]
pub(super) enum Queue {
    /// Some release after it has not loaded yet.
    Waiting,
    Ready(Vec<String>),
}

/// A song that was started in the list while the releases after it were still loading.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct DiscoPlay {
    pub artist: String,
    pub disco: Disco,
    /// ID of the release and the place of the song in it.
    pub album: String,
    pub track: usize,
}

/// The songs to play when song `track` (0-based) of release `album` is started in the list.
/// A release whose songs could not be loaded is left out.
pub(super) fn queue_from(albums: &[Album], disco: Disco, songs: &HashMap<String, AlbumSongs>, album: &str, track: usize) -> Queue {
    let mut uris = Vec::new();
    let mut started = false;
    for release in albums.iter().filter(|a| disco.shows(a)) {
        let Some(id) = release.id.as_deref() else { continue };
        if !started && id != album {
            continue;
        }
        let skip = if started { 0 } else { track };
        started = true;
        match songs.get(id) {
            Some(AlbumSongs::Ready(tracks)) => uris.extend(tracks.iter().skip(skip).filter(|t| !t.uri.is_empty()).map(|t| t.uri.clone())),
            Some(AlbumSongs::Failed(_)) => {}
            _ => return Queue::Waiting,
        }
    }
    Queue::Ready(uris)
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
                let mine = self.artist_numbers(&view);
                if mine.plays > 0 {
                    self.draw_artist_numbers(ui, &mine, &mut actions);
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
                    ui.horizontal_wrapped(|ui| {
                        ui.label(rich("Discography", 22.0, title));
                        ui.add_space(12.0);
                        for (kind, label) in [(Disco::All, "All"), (Disco::Albums, "Albums & EPs"), (Disco::Singles, "Singles")] {
                            if ui.selectable_label(self.disco == kind, rich(label, 14.0, Color32::PLACEHOLDER)).clicked() {
                                self.disco = kind;
                            }
                        }
                        ui.add_space(12.0);
                        for (list, label, hint) in [(false, "Cards", "The releases as covers"), (true, "List", "All releases one below the other, with their songs")] {
                            if ui.selectable_label(self.disco_list == list, rich(label, 14.0, Color32::PLACEHOLDER)).on_hover_text(hint).clicked() {
                                self.disco_list = list;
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
                    if self.disco_list {
                        let mut start = None;
                        self.draw_release_list(ui, &shown, &mut actions, &mut open_album, &mut start);
                        if let Some((album, track)) = start {
                            self.disco_play = Some(DiscoPlay { artist: view.id.clone(), disco: self.disco, album, track });
                        }
                    }
                    let cards = if self.disco_list { &[][..] } else { &shown[..] };
                    for (r, chunk) in cards.chunks(cols).enumerate() {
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
        self.play_pending_song(ui.ctx(), &view, &mut actions);
        self.run(actions);
        if let Some((id, name, uri, image)) = open_album {
            self.open_album_by_uri(id, name, uri, image);
        }
    }

    /// The history of the artist, worked out again only when a play was noted or the page
    /// changed.
    fn artist_numbers(&mut self, view: &crate::tui::app::ArtistView) -> std::sync::Arc<history::ArtistSummary> {
        let key = (view.id.clone(), self.history.len());
        if let Some((k, summary)) = &self.artist_cache
            && *k == key
        {
            return summary.clone();
        }
        let summary = std::sync::Arc::new(history::artist_summary(&self.history, &view.name, 3));
        self.artist_cache = Some((key, summary.clone()));
        summary
    }

    /// "Your listening": plays, time and since when, and the songs of the artist you played
    /// most. Only for artists you have played.
    fn draw_artist_numbers(&mut self, ui: &mut egui::Ui, mine: &history::ArtistSummary, actions: &mut Vec<Action>) {
        let th = self.theme.clone();
        let title = th.color(&["title"], Color32::WHITE);
        let muted = th.color(&["muted"], Color32::GRAY);
        let offset = history::local_offset_secs();
        ui.label(rich("Your listening", 22.0, title));
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
            stat_tile(ui, &mine.plays.to_string(), if mine.plays == 1 { "Play" } else { "Plays" }, title, muted);
            stat_tile(ui, &history::format_listening(mine.listened_ms), "Listening time", title, muted);
            let date = |ts: u64| {
                let (y, m, d) = history::civil_from_days(history::local_day(ts, offset));
                format!("{d:02}.{m:02}.{y}")
            };
            if let Some(first) = mine.first {
                stat_tile(ui, &date(first), "First heard", title, muted);
            }
            if let Some(last) = mine.last {
                stat_tile(ui, &date(last), "Last heard", title, muted);
            }
        });
        ui.add_space(8.0);
        for (i, top) in mine.tracks.iter().enumerate() {
            let sub = format!("{}  \u{b7}  {}", top.detail, if top.plays == 1 { "1 play".to_owned() } else { format!("{} plays", top.plays) });
            // The history keeps the cover of every play, the newest one will do.
            let image = self.history.iter().rev().find(|e| e.uri == top.uri).and_then(|e| e.image.clone());
            if self.stat_row(ui, ("amine", i), i + 1, image.as_deref(), &top.name, &sub, false, Subject::from_uri(&top.uri, &top.name, image.clone())) {
                let uris = mine.tracks.iter().skip(i).map(|t| t.uri.clone()).collect();
                actions.push(Action::Play(PlayTarget::Uris(uris)));
            }
        }
        ui.add_space(20.0);
    }

    /// Plays the song that was started in the list as soon as the releases after it are
    /// loaded. It is dropped when the page, the filter or the view changes meanwhile.
    fn play_pending_song(&mut self, ctx: &egui::Context, view: &crate::tui::app::ArtistView, actions: &mut Vec<Action>) {
        let Some(want) = self.disco_play.clone() else { return };
        if want.artist != view.id || want.disco != self.disco || !self.disco_list || !self.show_artist {
            self.disco_play = None;
            return;
        }
        match queue_from(&view.albums, want.disco, &self.app.album_songs, &want.album, want.track) {
            Queue::Waiting => {
                self.app.apply(Msg::Notice("Loading the releases to play them one after the other...".into()));
                ctx.request_repaint_after(Duration::from_millis(250));
            }
            Queue::Ready(uris) => {
                self.disco_play = None;
                if uris.is_empty() {
                    return;
                }
                if uris.len() > DIRECT_LIMIT {
                    self.app.apply(Msg::Notice(format!("Playing {} songs through the playlist \"Cr1TiFy queue (temporary)\"", uris.len())));
                }
                actions.push(Action::PlayMany(uris));
            }
        }
    }

    /// The releases one below the other, each with its songs (loaded a few at a time).
    fn draw_release_list(
        &mut self,
        ui: &mut egui::Ui,
        shown: &[&Album],
        actions: &mut Vec<Action>,
        open_album: &mut Option<(String, String, String, Option<String>)>,
        start: &mut Option<(String, usize)>,
    ) {
        let th = self.theme.clone();
        let muted = th.color(&["muted"], Color32::GRAY);
        let title = th.color(&["title"], Color32::WHITE);
        let playing = self.app.current_track().map(|t| t.uri.clone());
        // Nothing arrives while the page is drawn, so the answers can be worked on in here.
        let mut songs = std::mem::take(&mut self.app.album_songs);
        let mut loading = songs.values().filter(|s| matches!(s, AlbumSongs::Loading)).count();
        for id in shown.iter().filter_map(|a| a.id.as_ref()) {
            if loading >= SONGS_IN_FLIGHT {
                break;
            }
            if !songs.contains_key(id) {
                songs.insert(id.clone(), AlbumSongs::Loading);
                actions.push(Action::LoadAlbumTracks { id: id.clone() });
                loading += 1;
            }
        }
        if songs.values().any(|s| matches!(s, AlbumSongs::Loading)) {
            ui.ctx().request_repaint_after(Duration::from_millis(250));
        }
        for (r, album) in shown.iter().enumerate() {
            let Some(id) = album.id.clone() else { continue };
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                let (img, _) = ui.allocate_exact_size(vec2(56.0, 56.0), Sense::hover());
                match image_url(&album.images).and_then(|u| self.thumb(&u)) {
                    Some(tex) => {
                        egui::Image::new(&tex).corner_radius(corner(4.0, img)).fit_to_exact_size(img.size()).paint_at(ui, img);
                    }
                    None => {
                        ui.painter().rect_filled(img, corner(4.0, img), Color32::from_white_alpha(16));
                    }
                }
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    let name = ui.add(egui::Label::new(rich(&album.name, 17.0, title)).truncate().sense(Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand);
                    if name.clicked() {
                        *open_album = Some((id.clone(), album.name.clone(), album.uri.clone(), image_url(&album.images)));
                    }
                    let count = album.total_tracks.map(|n| format!("  \u{b7}  {n} songs")).unwrap_or_default();
                    ui.label(rich(format!("{}{count}", release_line(album)), 12.0, muted));
                });
                ui.add_space(8.0);
                if self.round_play_button(ui, 34.0).on_hover_text("Play this release and the ones after it").clicked() {
                    *start = Some((id.clone(), 0));
                }
            });
            ui.add_space(4.0);
            match songs.get(&id) {
                Some(AlbumSongs::Ready(tracks)) => {
                    for (i, track) in tracks.iter().enumerate() {
                        let now = !track.uri.is_empty() && playing.as_deref() == Some(track.uri.as_str());
                        if self.song_row(ui, (r, i), i + 1, track, now) {
                            *start = Some((id.clone(), i));
                        }
                    }
                }
                Some(AlbumSongs::Failed(error)) => {
                    let error = error.clone();
                    ui.horizontal(|ui| {
                        ui.label(rich(format!("Could not load the songs: {error}"), 13.0, Color32::from_rgb(255, 107, 107)));
                        if ui.small_button("Retry").clicked() {
                            songs.remove(&id);
                        }
                    });
                }
                _ => {
                    ui.label(rich("Loading...", 13.0, muted));
                }
            }
        }
        self.app.album_songs = songs;
    }

    /// One song of a release in the list. True when it was clicked.
    fn song_row(&mut self, ui: &mut egui::Ui, id: (usize, usize), number: usize, track: &Track, playing: bool) -> bool {
        let th = self.theme.clone();
        let body = th.color(&["body"], Color32::WHITE);
        let text = if playing { th.color(&["accent"], body) } else { body };
        let muted = th.color(&["muted"], Color32::GRAY);
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), SONG_ROW), Sense::hover());
        if !ui.is_rect_visible(rect) {
            return false;
        }
        let resp = ui.interact(rect, ui.scope_id().with(("song row", id)), Sense::click());
        if resp.hovered() {
            ui.painter().rect_filled(rect, 4.0, Color32::from_white_alpha(18));
        }
        let painter = ui.painter().with_clip_rect(Rect::from_min_max(pos2(rect.left() + 40.0, rect.top()), pos2(rect.right() - 56.0, rect.bottom())));
        ui.painter().text(pos2(rect.left() + 20.0, rect.center().y), Align2::CENTER_CENTER, number.to_string(), FontId::proportional(13.0), if playing { text } else { muted });
        painter.text(pos2(rect.left() + 44.0, rect.center().y), Align2::LEFT_CENTER, &track.name, FontId::proportional(14.0), text);
        ui.painter().text(pos2(rect.right() - 12.0, rect.center().y), Align2::RIGHT_CENTER, format_duration(track.duration_ms), FontId::proportional(13.0), muted);
        let subject = Subject::from_track(track);
        let (mut actions, mut intent) = (Vec::new(), None);
        resp.context_menu(|ui| self.subject_menu(ui, &subject, &mut actions, &mut intent));
        self.run(actions);
        if intent.is_some() {
            self.menu_intent = intent;
        }
        resp.clicked()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(id: &str, kind: &str, tracks: u32) -> Album {
        serde_json::from_value(serde_json::json!({ "id": id, "name": id, "uri": format!("spotify:album:{id}"), "album_type": kind, "total_tracks": tracks })).unwrap()
    }

    fn songs_of(album: &str, n: usize) -> AlbumSongs {
        let track = |i: usize| -> Track {
            serde_json::from_value(serde_json::json!({ "name": format!("{album} {i}"), "uri": format!("spotify:track:{album}{i}"), "duration_ms": 1000 })).unwrap()
        };
        AlbumSongs::Ready((0..n).map(track).collect())
    }

    #[test]
    fn a_song_of_the_list_plays_on_through_the_releases_that_match_the_filter() {
        // Newest first: a single, an album, a single, an EP.
        let albums = [release("s1", "single", 1), release("a1", "album", 3), release("s2", "single", 2), release("e1", "single", 5)];
        let songs: HashMap<String, AlbumSongs> = [("s1", 1), ("a1", 3), ("s2", 2), ("e1", 4)].iter().map(|(id, n)| (id.to_string(), songs_of(id, *n))).collect();
        let play = |disco, album: &str, track| match queue_from(&albums, disco, &songs, album, track) {
            Queue::Ready(uris) => uris.iter().map(|u| u.trim_start_matches("spotify:track:").to_owned()).collect::<Vec<_>>(),
            Queue::Waiting => panic!("everything is loaded"),
        };
        // The first song of the newest release plays through everything.
        assert_eq!(play(Disco::All, "s1", 0), ["s10", "a10", "a11", "a12", "s20", "s21", "e10", "e11", "e12", "e13"]);
        // From the middle of an album the rest of it, then the releases after it.
        assert_eq!(play(Disco::All, "a1", 1), ["a11", "a12", "s20", "s21", "e10", "e11", "e12", "e13"]);
        // The filter leaves releases out: singles only skips the album and the EP.
        assert_eq!(play(Disco::Singles, "s1", 0), ["s10", "s20", "s21"]);
        assert_eq!(play(Disco::Albums, "a1", 0), ["a10", "a11", "a12", "e10", "e11", "e12", "e13"]);
    }

    #[test]
    fn playing_waits_for_the_releases_after_the_song_and_skips_the_ones_that_failed() {
        let albums = [release("a", "album", 2), release("b", "album", 2), release("c", "album", 2)];
        let mut songs: HashMap<String, AlbumSongs> = HashMap::new();
        songs.insert("a".into(), songs_of("a", 2));
        // "b" was not asked for yet, "c" is loading.
        assert_eq!(queue_from(&albums, Disco::All, &songs, "a", 0), Queue::Waiting);
        songs.insert("b".into(), AlbumSongs::Loading);
        assert_eq!(queue_from(&albums, Disco::All, &songs, "a", 0), Queue::Waiting);
        songs.insert("b".into(), AlbumSongs::Failed("429".into()));
        songs.insert("c".into(), songs_of("c", 2));
        assert_eq!(
            queue_from(&albums, Disco::All, &songs, "a", 1),
            Queue::Ready(vec!["spotify:track:a1".into(), "spotify:track:c0".into(), "spotify:track:c1".into()])
        );
        // A release before the song does not matter.
        songs.remove("a");
        assert_eq!(queue_from(&albums, Disco::All, &songs, "c", 0), Queue::Ready(vec!["spotify:track:c0".into(), "spotify:track:c1".into()]));
    }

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
