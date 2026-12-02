//! The home page: sections one under the other (what plays now, new releases, playlists,
//! albums, artists, top artists, top tracks). "Edit home" lets the user hide sections and
//! move them up and down; the choice is saved by [`HomeLayout`].

use super::home_layout::HomeItem;
use super::*;
use crate::stats::{Range, RangeStats};
use crate::tui::app::StatsState;

/// How many playlists the mixes are made of.
const MIX_PLAYLISTS: usize = 30;
/// How many songs "Recently played" offers.
const RECENT_SONGS: usize = 20;

/// The time range the top sections of the home page show.
const HOME_RANGE: Range = Range::Months6;

/// What the editing buttons of a section asked for.
enum Change {
    Up,
    Down,
    Toggle,
}

pub fn top_artist_cards(stats: &RangeStats) -> Vec<Card> {
    stats
        .artists
        .iter()
        .map(|a| Card { title: a.name.clone(), subtitle: "Artist".into(), uri: a.uri.clone(), image: image_url(&a.images) })
        .collect()
}

pub fn top_track_cards(stats: &RangeStats) -> Vec<Card> {
    stats
        .tracks
        .iter()
        .map(|t| Card {
            title: t.name.clone(),
            subtitle: t.artist_names(),
            uri: t.uri.clone(),
            image: t.album.as_ref().and_then(|a| image_url(&a.images)),
        })
        .collect()
}

impl GuiApp {
    pub(super) fn draw_home_page(&mut self, ui: &mut egui::Ui) {
        let th = self.theme.clone();
        let title_color = th.color(&["title"], Color32::WHITE);
        let muted = th.color(&["muted"], Color32::GRAY);
        let accent = th.color(&["accent"], Color32::GREEN);
        let mut actions = Vec::new();

        // The statistics sections load their data the first time they are shown.
        self.refresh_mixes();
        // The mixes are made of the start of the playlists: read them once the list is there.
        if self.home.shows(HomeItem::Mixes) && self.app.mix_source.is_none() && !self.mix_source_asked && !self.app.playlists.is_empty() && !cfg!(test) {
            self.mix_source_asked = true;
            // What an earlier day read is there at once, a newer reading replaces it.
            let fresh = match crate::mixes::load_cache() {
                Some((day, list)) => {
                    self.app.apply(Msg::MixSource(std::sync::Arc::new(list)));
                    day == crate::release_radar::today()
                }
                None => false,
            };
            if !fresh {
                let playlists = self.app.playlists.iter().filter_map(|p| Some((p.id.clone()?, p.name.clone()))).take(MIX_PLAYLISTS).collect();
                actions.push(Action::LoadMixSource { playlists });
            }
        }
        // Older liked songs for "Rediscover": the ones of an earlier day are there at once.
        if self.home.shows(HomeItem::Rediscover) && !self.rediscover_asked && self.app.liked_total > 0 && !cfg!(test) {
            self.rediscover_asked = true;
            let fresh = match crate::rediscover::load_cache() {
                Some((day, list)) => {
                    self.app.apply(Msg::Rediscover(std::sync::Arc::new(list)));
                    day == crate::release_radar::today()
                }
                None => false,
            };
            if !fresh {
                actions.push(Action::LoadRediscover { total: self.app.liked_total });
            }
        }
        self.refresh_rediscover();
        let wants_stats = self.home.shows(HomeItem::TopArtists) || self.home.shows(HomeItem::TopTracks) || self.home.shows(HomeItem::Mixes);
        if wants_stats && matches!(self.app.stats, StatsState::Idle) {
            self.app.stats = StatsState::Loading;
            actions.push(Action::LoadStats);
        }

        let edit = self.home_edit;
        let bar = vec2(ui.available_width(), 28.0);
        ui.allocate_ui_with_layout(bar, egui::Layout::right_to_left(Align::Center), |ui| {
            if ui.button(if edit { "Done" } else { "Edit home" }).clicked() {
                self.home_edit = !self.home_edit;
            }
            if edit {
                ui.label(rich("Move the sections up and down, hide what you do not need.", 12.0, muted));
            }
        });
        ui.add_space(6.0);

        let layout = self.home.clone();
        let mut change: Option<(usize, Change)> = None;
        let mut show_releases = false;
        egui::ScrollArea::vertical().id_salt("home sections").auto_shrink([false, false]).show(ui, |ui| {
            for (n, (item, shown)) in layout.items.iter().copied().enumerate() {
                // The Spotube layout shows what plays in the player bar.
                if item == HomeItem::NowPlaying && self.spotube() {
                    continue;
                }
                let cards = self.section_cards(item);
                if !edit && (!shown || (cards.as_ref().is_some_and(|c| c.is_empty()) && item != HomeItem::NowPlaying)) {
                    continue;
                }
                let has_header = item != HomeItem::NowPlaying || edit;
                if has_header {
                    ui.horizontal(|ui| {
                        let color = if shown { title_color } else { muted };
                        ui.label(rich(item.title(), 22.0, color));
                        if item == HomeItem::Radar && shown && !edit {
                            ui.add_space(6.0);
                            if ui.add(egui::Button::new("Show all").small()).on_hover_text("The list of the releases of the artists you follow").clicked() {
                                show_releases = true;
                            }
                        }
                        if item == HomeItem::Radar && shown && self.radar_due() {
                            // The Friday reminder, until a release of the radar was opened.
                            ui.label(rich("NEW", 12.0, accent));
                        }
                        if edit {
                            ui.add_space(10.0);
                            if ui.add_enabled(n > 0, egui::Button::new("Up").small()).clicked() {
                                change = Some((n, Change::Up));
                            }
                            if ui.add_enabled(n + 1 < layout.items.len(), egui::Button::new("Down").small()).clicked() {
                                change = Some((n, Change::Down));
                            }
                            if ui.add(egui::Button::new(if shown { "Hide" } else { "Show" }).small()).clicked() {
                                change = Some((n, Change::Toggle));
                            }
                        }
                    });
                    ui.add_space(8.0);
                }
                if !shown {
                    ui.add_space(10.0);
                    continue;
                }
                match item {
                    HomeItem::NowPlaying => self.draw_now_playing(ui, &mut actions),
                    _ => self.draw_section_body(ui, item, n, cards, &mut actions),
                }
                ui.add_space(18.0);
            }
        });
        if show_releases {
            self.open_releases();
        }
        if let Some((n, what)) = change {
            match what {
                Change::Up => self.home.move_up(n),
                Change::Down => self.home.move_down(n),
                Change::Toggle => self.home.toggle(n),
            }
            self.home.save();
        }
        self.run(actions);
    }

    /// Makes the mixes again when what they are made of changed (the statistics arrived, more
    /// liked songs or followed artists were loaded).
    pub(super) fn refresh_mixes(&mut self) {
        let (StatsState::Ready(stats), Some(source)) = (&self.app.stats, &self.app.mix_source) else { return };
        let key = (std::sync::Arc::as_ptr(stats) as usize, std::sync::Arc::as_ptr(source) as usize);
        if self.mixes_key == key {
            return;
        }
        self.mixes_key = key;
        self.mixes = std::sync::Arc::new(crate::mixes::build(stats, source, crate::release_radar::today()));
        if std::env::var_os("CR1TIFY_DEBUG").is_some() {
            eprintln!("mixes: {} made of {} playlists", self.mixes.len(), source.len());
        }
    }

    /// Picks the songs of "Rediscover" again when what they come from changed.
    pub(super) fn refresh_rediscover(&mut self) {
        let mix_ptr = self.app.mix_source.as_ref().map_or(0, |s| std::sync::Arc::as_ptr(s) as usize);
        let old_ptr = self.app.rediscover.as_ref().map_or(0, |s| std::sync::Arc::as_ptr(s) as usize);
        let day = crate::release_radar::today();
        let key = (mix_ptr, old_ptr, self.history.len(), self.app.liked.len(), day);
        if self.rediscover_key == key {
            return;
        }
        self.rediscover_key = key;
        let mut pool: Vec<crate::models::Track> = self.app.rediscover.iter().flat_map(|l| l.iter().cloned()).collect();
        pool.extend(self.app.mix_source.iter().flat_map(|s| s.iter()).filter(|p| p.liked).flat_map(|p| p.tracks.iter().cloned()));
        pool.extend(self.app.liked.iter().cloned());
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        self.rediscover_picks = crate::rediscover::pick(&pool, &self.history, now, day, crate::rediscover::LIMIT);
    }

    /// The cover of a song from what is loaded (the plays from before the history kept covers have none).
    fn cover_of_song(&self, uri: &str) -> Option<String> {
        let from = |t: &crate::models::Track| t.album.as_ref().and_then(|a| image_url(&a.images));
        let source = self.app.mix_source.iter().flat_map(|s| s.iter()).flat_map(|p| p.tracks.iter());
        source.chain(self.app.liked.iter()).find(|t| t.uri == uri).and_then(from)
    }

    /// Opens one of our own mixes as a list of songs, like a playlist.
    pub(super) fn open_mix(&mut self, uri: &str) -> Vec<Action> {
        let Some(mix) = self.mixes.iter().find(|m| m.uri == uri).cloned() else { return Vec::new() };
        self.close_overlays();
        self.library_tab = Tab::Playlists;
        let actions = self.app.switch_tab(Tab::Playlists);
        if let Some(image) = mix.image.clone() {
            self.album_covers.insert(mix.uri.clone(), image);
        }
        let total = mix.tracks.len() as u32;
        self.app.apply(Msg::DetailTracks { tab: Tab::Playlists, name: mix.name, uri: mix.uri, tracks: mix.tracks, total, offset: total, append: false });
        actions
    }

    /// The cards of a section, `None` for the ones that are not a row of cards.
    pub(super) fn section_cards(&self, item: HomeItem) -> Option<Vec<Card>> {
        Some(match item {
            HomeItem::NowPlaying => return None,
            HomeItem::Radar => radar_cards(&self.app),
            HomeItem::Recent => crate::history::recent(&self.history, RECENT_SONGS)
                .into_iter()
                .map(|e| Card { title: e.name.clone(), subtitle: e.artists.join(", "), uri: e.uri.clone(), image: e.image.clone().or_else(|| self.cover_of_song(&e.uri)) })
                .collect(),
            HomeItem::Rediscover => self
                .rediscover_picks
                .iter()
                .map(|t| Card { title: t.name.clone(), subtitle: t.artist_names(), uri: t.uri.clone(), image: t.album.as_ref().and_then(|a| image_url(&a.images)) })
                .collect(),
            HomeItem::Mixes => self
                .mixes
                .iter()
                .map(|m| Card { title: m.name.clone(), subtitle: format!("{} songs", m.tracks.len()), uri: m.uri.clone(), image: m.image.clone() })
                .collect(),
            HomeItem::Playlists => playlist_cards(&self.app),
            HomeItem::Albums => album_cards(&self.app),
            HomeItem::Artists => artist_cards(&self.app),
            HomeItem::TopArtists => match &self.app.stats {
                StatsState::Ready(stats) => top_artist_cards(stats.range(HOME_RANGE)),
                _ => Vec::new(),
            },
            HomeItem::TopTracks => match &self.app.stats {
                StatsState::Ready(stats) => top_track_cards(stats.range(HOME_RANGE)),
                _ => Vec::new(),
            },
        })
    }

    /// One row of cards, or the note that explains why there is none.
    fn draw_section_body(&mut self, ui: &mut egui::Ui, item: HomeItem, n: usize, cards: Option<Vec<Card>>, actions: &mut Vec<Action>) {
        let muted = self.theme.color(&["muted"], Color32::GRAY);
        let cards = cards.unwrap_or_default();
        if cards.is_empty() {
            let stats_section = matches!(item, HomeItem::TopArtists | HomeItem::TopTracks | HomeItem::Mixes);
            if !stats_section {
                ui.label(rich("Nothing here yet.", 13.0, muted));
                return;
            }
            match &self.app.stats {
                StatsState::Denied => {
                    ui.label(rich("The statistics need one more permission for this app.", 13.0, muted));
                    if ui.button("Allow access").clicked() {
                        self.app.stats = StatsState::Loading;
                        actions.push(Action::GrantStats);
                    }
                }
                StatsState::Failed(e) => {
                    ui.label(rich(format!("Could not load the statistics: {e}"), 13.0, muted));
                }
                StatsState::Ready(_) => {
                    let text = if item == HomeItem::Mixes {
                        "Not enough of your listening is known yet to make mixes."
                    } else {
                        "Spotify has no top items for you yet."
                    };
                    ui.label(rich(text, 13.0, muted));
                }
                _ => {
                    ui.label(rich("Loading...", 13.0, muted));
                }
            }
            return;
        }
        let cols = self.card_columns(ui.available_width());
        let h = self.card_height();
        // The mixes are all there, in as many rows as they need, the rest is one row.
        let rows = if item == HomeItem::Mixes { cards.len().div_ceil(cols) } else { 1 };
        let round = matches!(item, HomeItem::Artists | HomeItem::TopArtists);
        let mut row = Rect::NOTHING;
        for (i, card) in cards.iter().enumerate().take(rows * cols) {
            if i % cols == 0 {
                if i > 0 {
                    ui.add_space(CARD_GAP);
                }
                row = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover()).0;
            }
            let rect = self.card_rect(row, i % cols);
            // The id has to differ between the rows.
            let event = self.card(ui, rect, n * 1000 + i, card, round);
            let Some(event) = event else { continue };
            match (event, item) {
                (CardEvent::Open, HomeItem::Mixes) => actions.extend(self.open_mix(&card.uri)),
                (CardEvent::Play, HomeItem::Mixes) => {
                    if let Some(mix) = self.mixes.iter().find(|m| m.uri == card.uri) {
                        actions.push(Action::Play(PlayTarget::Uris(mix.tracks.iter().map(|t| t.uri.clone()).collect())));
                    }
                }
                // The song and the ones played before it, one after the other.
                (CardEvent::Open | CardEvent::Play, HomeItem::Recent | HomeItem::Rediscover) => {
                    let uris = cards.iter().skip(i).map(|c| c.uri.clone()).collect();
                    actions.push(Action::Play(PlayTarget::Uris(uris)));
                }
                (CardEvent::Open, HomeItem::Playlists) => actions.extend(self.open_playlist(i)),
                (CardEvent::Open, HomeItem::Albums) => actions.extend(self.open_album(i)),
                (CardEvent::Open, HomeItem::Artists | HomeItem::TopArtists) => {
                    self.open_artist_by_uri(&card.uri, &card.title, card.image.clone());
                }
                (CardEvent::Open, HomeItem::Radar) => actions.extend(self.open_radar_album(i)),
                (CardEvent::Open | CardEvent::Play, HomeItem::TopTracks) => {
                    actions.push(Action::Play(PlayTarget::Uris(vec![card.uri.clone()])));
                }
                (CardEvent::Open, _) | (CardEvent::Play, _) => {
                    actions.push(Action::Play(PlayTarget::Context(card.uri.clone())));
                }
            }
            if item == HomeItem::Radar {
                self.mark_radar_seen();
            }
        }
    }

    /// What plays now: cover, title, artist and a few buttons.
    fn draw_now_playing(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        let th = self.theme.clone();
        let title_st = th.style(&["title"], false);
        let sub_st = th.style(&["subtitle"], false);
        let text = th.color(&["body"], Color32::WHITE);
        let muted = th.color(&["muted"], Color32::GRAY);
        let Some(track) = self.app.current_track().cloned() else {
            self.draw_heading(ui, "Nothing is playing", "Start a track on any device, or pick something from your library.");
            return;
        };
        ui.horizontal_top(|ui| {
            let size = 220.0;
            let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
            match &self.texture {
                Some((_, tex)) => {
                    egui::Image::new(tex).corner_radius(corner(6.0, rect)).fit_to_exact_size(rect.size()).paint_at(ui, rect);
                }
                None => {
                    ui.painter().rect_filled(rect, 6.0, Color32::from_white_alpha(14));
                }
            }
            ui.add_space(14.0);
            ui.vertical(|ui| {
                ui.label(rich("NOW PLAYING", 11.0, muted));
                ui.label(rich(&track.name, title_st.font_size.unwrap_or(30.0), title_st.color.unwrap_or(text)));
                ui.label(rich(track.artist_names(), sub_st.font_size.unwrap_or(15.0) + 2.0, text));
                if let Some(album) = &track.album {
                    ui.label(rich(&album.name, sub_st.font_size.unwrap_or(15.0), muted));
                }
                if let Some(d) = self.app.playback.as_ref().and_then(|p| p.device.as_ref()) {
                    ui.label(rich(format!("on {} ({})", d.name, d.kind), 13.0, muted));
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let liked = self.app.is_current_liked();
                    if ui.button(if liked { "Unlike" } else { "Like" }).clicked() {
                        actions.extend(self.app.toggle_like_current());
                    }
                    if ui.button("Add to queue").clicked() {
                        actions.extend(self.app.queue_current());
                    }
                });
            });
        });
        ui.add_space(8.0);
    }
}
