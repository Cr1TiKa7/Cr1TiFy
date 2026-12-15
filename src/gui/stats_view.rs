//! The statistics page: numbers about your library, your top tracks and artists, genres,
//! decades and what you played last, for three time ranges. Its second page, "Wrapped",
//! walks through the same data as a row of colorful slides, like the yearly Spotify Wrapped.
//! That one is Spotify's own campaign with no API, so these slides are built from the top
//! items of the account instead (see [`crate::stats`]).

use std::sync::Arc;

use super::*;
use crate::stats::{self, Range, RangeStats, Stats};
use crate::tui::app::StatsState;

/// How many rows the lists show before "Show all".
const SHORT_LIST: usize = 10;
pub(super) const ROW_HEIGHT: f32 = 44.0;
const OFFICIAL_WRAPPED: &str = "https://www.spotify.com/wrapped/";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum StatsPage {
    Overview,
    History,
    Year,
    Wrapped,
}

/// The colors of the Wrapped slides, top and bottom, one pair after the other.
type Rgb = (u8, u8, u8);
const PALETTE: [(Rgb, Rgb); 6] = [
    ((91, 43, 216), (232, 80, 155)),
    ((255, 122, 24), (175, 0, 45)),
    ((17, 153, 142), (22, 70, 90)),
    ((29, 38, 113), (195, 55, 100)),
    ((233, 150, 30), (150, 40, 20)),
    ((30, 130, 76), (10, 40, 50)),
];

/// One slide of the Wrapped page.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Slide {
    Intro,
    TopArtist,
    TopArtists,
    TopTrack,
    TopTracks,
    Genres,
    Sound,
    Outro,
}

/// The slides that have data behind them, in order.
fn slides_for(range: &RangeStats) -> Vec<Slide> {
    let mut slides = vec![Slide::Intro];
    if !range.artists.is_empty() {
        slides.extend([Slide::TopArtist, Slide::TopArtists]);
    }
    if !range.tracks.is_empty() {
        slides.extend([Slide::TopTrack, Slide::TopTracks]);
    }
    if !range.genres(1).is_empty() {
        slides.push(Slide::Genres);
    }
    if range.persona().is_some() || !range.decades().is_empty() {
        slides.push(Slide::Sound);
    }
    slides.push(Slide::Outro);
    slides
}

fn color((r, g, b): (u8, u8, u8)) -> Color32 {
    Color32::from_rgb(r, g, b)
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Text centered on `x` whose top is at `y`. Returns its height.
fn centered(painter: &Painter, x: f32, y: f32, text: &str, size: f32, color: Color32, wrap: f32) -> f32 {
    let mut job = egui::text::LayoutJob::simple(text.to_owned(), FontId::proportional(size), color, wrap);
    job.halign = Align::Center;
    job.wrap.max_rows = 2;
    let galley = painter.layout_job(job);
    let height = galley.size().y;
    painter.galley(pos2(x, y), galley, color);
    height
}

impl GuiApp {
    /// Closes the lyrics and the statistics, which take the place of the normal content.
    pub(super) fn close_overlays(&mut self) {
        self.show_lyrics = false;
        self.show_stats = false;
        self.show_artist = false;
        self.show_releases = false;
        self.show_now = false;
        self.show_settings = false;
        if self.now_fullscreen {
            self.now_fullscreen = false;
            self.fullscreen_request = Some(false);
        }
    }

    /// Opens the statistics page and loads the data if it is not there yet.
    pub(super) fn open_stats(&mut self) {
        self.close_overlays();
        self.show_stats = true;
        if matches!(self.app.stats, StatsState::Idle | StatsState::Failed(_)) {
            self.app.stats = StatsState::Loading;
            self.run(vec![Action::LoadStats]);
        }
    }

    pub(super) fn draw_stats(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let inner = rect.shrink(28.0);
        ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| {
            self.draw_heading(ui, "Statistics", "Your top items from Spotify and your own listening history");
            ui.horizontal(|ui| {
                for (page, label) in [(StatsPage::Overview, "Overview"), (StatsPage::History, "History"), (StatsPage::Year, "Your year"), (StatsPage::Wrapped, "Wrapped")] {
                    if ui.selectable_label(self.stats_page == page, rich(label, 15.0, Color32::PLACEHOLDER)).clicked() {
                        self.stats_page = page;
                        self.wrapped_slide = 0;
                    }
                }
            });
            ui.add_space(8.0);
            if self.stats_page == StatsPage::History {
                self.draw_history_page(ui);
                return;
            }
            if self.stats_page == StatsPage::Year {
                self.draw_year_page(ui);
                return;
            }
            match self.app.stats.clone() {
                StatsState::Ready(stats) => self.draw_stats_ready(ui, stats),
                StatsState::Denied => {
                    ui.label(rich(
                        "Statistics need two more permissions (top items and recently played). Your login does not have them yet.",
                        14.0,
                        self.theme.color(&["muted"], Color32::GRAY),
                    ));
                    ui.add_space(10.0);
                    if ui.button("Allow access in the browser").clicked() {
                        self.app.stats = StatsState::Loading;
                        self.run(vec![Action::GrantStats]);
                    }
                }
                StatsState::Failed(e) => {
                    ui.label(rich(format!("Could not load the statistics: {e}"), 14.0, Color32::from_rgb(255, 107, 107)));
                    if ui.button("Try again").clicked() {
                        self.app.stats = StatsState::Loading;
                        self.run(vec![Action::LoadStats]);
                    }
                }
                StatsState::Idle | StatsState::Loading => {
                    ui.label(rich("Loading your statistics...", 14.0, self.theme.color(&["muted"], Color32::GRAY)));
                }
            }
        });
    }

    fn draw_stats_ready(&mut self, ui: &mut egui::Ui, stats: Arc<Stats>) {
        let th = self.theme.clone();
        let muted = th.color(&["muted"], Color32::GRAY);
        // Page and time range choice.
        ui.horizontal(|ui| {
            for range in Range::ALL {
                if ui.selectable_label(self.stats_range == range, range.label()).clicked() {
                    self.stats_range = range;
                    self.wrapped_slide = 0;
                }
            }
        });
        ui.add_space(12.0);
        let range = stats.range(self.stats_range);
        if range.tracks.is_empty() && range.artists.is_empty() {
            ui.label(rich("Spotify has no top items for this time range yet. Listen a little more.", 14.0, muted));
            return;
        }
        match self.stats_page {
            StatsPage::Overview => self.draw_overview(ui, &stats),
            StatsPage::Wrapped => self.draw_wrapped(ui, range),
            StatsPage::History | StatsPage::Year => {}
        }
    }

    fn draw_overview(&mut self, ui: &mut egui::Ui, stats: &Arc<Stats>) {
        let th = self.theme.clone();
        let title = th.color(&["title"], Color32::WHITE);
        let muted = th.color(&["muted"], Color32::GRAY);
        let range = stats.range(self.stats_range).clone();
        let mut actions = Vec::new();
        egui::ScrollArea::vertical().id_salt("stats overview").auto_shrink([false, false]).show(ui, |ui| {
            // Tiles with the big numbers.
            let mut tiles = vec![
                (self.app.liked_total.to_string(), "Liked songs"),
                (self.app.playlists.len().to_string(), "Playlists"),
                (self.app.albums_total.to_string(), "Saved albums"),
                (self.app.artists_total.to_string(), "Artists followed"),
            ];
            if let Some((name, _)) = range.persona() {
                tiles.push((name.to_owned(), "Your type"));
            }
            if let Some(m) = range.mainstream() {
                tiles.push((format!("{m}/100"), "Mainstream"));
            }
            if let Some(e) = range.explicit_percent() {
                tiles.push((format!("{e}%"), "Explicit"));
            }
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
                for (value, label) in &tiles {
                    stat_tile(ui, value, label, title, muted);
                }
            });
            ui.add_space(18.0);

            let show = if self.stats_all { 50 } else { SHORT_LIST };
            let half = ((ui.available_width() - 24.0) / 2.0).max(240.0);
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(half);
                    ui.label(rich("Top tracks", 20.0, title));
                    ui.add_space(6.0);
                    for (i, track) in range.tracks.iter().take(show).enumerate() {
                        let image = track.album.as_ref().and_then(|a| crate::models::pick_image(&a.images, 64)).map(|i| i.url.clone());
                        let sub = track.artist_names();
                        if self.stat_row(ui, ("track", i), i + 1, image.as_deref(), &track.name, &sub, false, Some(Subject::from_track(track))) {
                            actions.push(Action::Play(PlayTarget::Uris(vec![track.uri.clone()])));
                        }
                    }
                });
                ui.add_space(24.0);
                ui.vertical(|ui| {
                    ui.set_width(half);
                    ui.label(rich("Top artists", 20.0, title));
                    ui.add_space(6.0);
                    for (i, artist) in range.artists.iter().take(show).enumerate() {
                        let image = crate::models::pick_image(&artist.images, 64).map(|i| i.url.clone());
                        let sub = artist.genres.first().cloned().unwrap_or_default();
                        if self.stat_row(ui, ("artist", i), i + 1, image.as_deref(), &artist.name, &sub, true, Some(Subject::from_artist(artist))) {
                            self.open_artist_page(artist, image.clone());
                        }
                    }
                });
            });
            if range.tracks.len() > SHORT_LIST || range.artists.len() > SHORT_LIST {
                ui.add_space(6.0);
                if ui.button(if self.stats_all { "Show fewer" } else { "Show all 50" }).clicked() {
                    self.stats_all = !self.stats_all;
                }
            }
            ui.add_space(22.0);

            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(half);
                    let genres = range.genres(8);
                    if genres.is_empty() {
                        // Spotify no longer sends genres: the scenes of your playlists say the same thing.
                        ui.label(rich("Your scenes", 20.0, title));
                        ui.add_space(6.0);
                        let scenes: Vec<&crate::mixes::Mix> = self.mixes.iter().filter(|m| m.weight > 0.0).collect();
                        let top = scenes.iter().map(|m| m.weight).fold(0.0_f32, f32::max).max(0.001);
                        for mix in &scenes {
                            // The scene is named after its seed artist, like its mix on Home.
                            let label = mix.name.strip_suffix(" Mix").unwrap_or(&mix.name);
                            bar(ui, label, mix.weight / top, &format!("{} of your top artists", mix.favorites.len()), half, self.accent_color());
                        }
                        if scenes.is_empty() {
                            ui.label(rich("Your scenes show up when the mixes are made (see Home).", 13.0, muted));
                        } else {
                            ui.label(rich("Artists that share your playlists, the most heard first.", 12.0, muted));
                        }
                    } else {
                        ui.label(rich("Genres", 20.0, title));
                        ui.add_space(6.0);
                        let top = genres.first().map_or(1, |g| g.1).max(1);
                        for (name, weight) in &genres {
                            bar(ui, name, *weight as f32 / top as f32, "", half, self.accent_color());
                        }
                    }
                });
                ui.add_space(24.0);
                ui.vertical(|ui| {
                    ui.set_width(half);
                    ui.label(rich("Decades", 20.0, title));
                    ui.add_space(6.0);
                    let decades = range.decades();
                    let top = decades.iter().map(|d| d.1).max().unwrap_or(1).max(1);
                    for (decade, count) in &decades {
                        bar(ui, &format!("{decade}s"), *count as f32 / top as f32, &count.to_string(), half, self.accent_color());
                    }
                    if decades.is_empty() {
                        ui.label(rich("Spotify sent no release dates.", 13.0, muted));
                    }
                });
            });
            ui.add_space(22.0);

            if !stats.recent.is_empty() {
                ui.label(rich("Recently played", 20.0, title));
                ui.add_space(6.0);
                let now = now_secs();
                for (i, played) in stats.recent.iter().take(SHORT_LIST).enumerate() {
                    let image = played.track.album.as_ref().and_then(|a| crate::models::pick_image(&a.images, 64)).map(|i| i.url.clone());
                    let sub = format!("{}  \u{b7}  {}", played.track.artist_names(), stats::ago(&played.played_at, now));
                    if self.stat_row(ui, ("recent", i), i + 1, image.as_deref(), &played.track.name, &sub, false, Some(Subject::from_track(&played.track))) {
                        actions.push(Action::Play(PlayTarget::Uris(vec![played.track.uri.clone()])));
                    }
                }
            }
            ui.add_space(20.0);
        });
        self.run(actions);
    }

    fn accent_color(&self) -> Color32 {
        self.theme.color(&["accent"], Color32::GREEN)
    }

    /// One numbered row with a small image and the right-click menu of `subject` (what the
    /// row shows). Returns whether it was clicked.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn stat_row(&mut self, ui: &mut egui::Ui, id: (&str, usize), rank: usize, image: Option<&str>, title: &str, subtitle: &str, round: bool, subject: Option<Subject>) -> bool {
        let th = self.theme.clone();
        let text = th.color(&["body"], Color32::WHITE);
        let muted = th.color(&["muted"], Color32::GRAY);
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::hover());
        let resp = ui.interact(rect, ui.scope_id().with(id), Sense::click());
        if resp.hovered() {
            ui.painter().rect_filled(rect, 4.0, Color32::from_white_alpha(18));
        }
        let painter = ui.painter();
        if rank > 0 {
            painter.text(pos2(rect.left() + 18.0, rect.center().y), Align2::CENTER_CENTER, rank.to_string(), FontId::proportional(14.0), muted);
        }
        let img = Rect::from_center_size(pos2(rect.left() + 58.0, rect.center().y), vec2(34.0, 34.0));
        let radius = if round { 17.0 } else { 3.0 };
        match image.and_then(|u| self.thumb(u)) {
            Some(tex) => {
                egui::Image::new(&tex).corner_radius(corner(radius, img)).fit_to_exact_size(img.size()).paint_at(ui, img);
            }
            None => {
                ui.painter().rect_filled(img, corner(radius, img), Color32::from_white_alpha(16));
            }
        }
        for (line, size, color, dy) in [(title, 14.0, text, -8.0), (subtitle, 12.0, muted, 9.0)] {
            let galley = elided(ui.painter(), line, FontId::proportional(size), color, rect.right() - 8.0 - (rect.left() + 84.0));
            ui.painter().galley(pos2(rect.left() + 84.0, rect.center().y + dy - galley.size().y / 2.0), galley, color);
        }
        if let Some(subject) = subject {
            let (mut actions, mut intent) = (Vec::new(), None);
            resp.context_menu(|ui| self.subject_menu(ui, &subject, &mut actions, &mut intent));
            self.run(actions);
            if intent.is_some() {
                self.menu_intent = intent;
            }
        }
        resp.clicked()
    }

    // ---- Wrapped ----

    fn draw_wrapped(&mut self, ui: &mut egui::Ui, range: &RangeStats) {
        let slides = slides_for(range);
        let last = slides.len() - 1;
        self.wrapped_slide = self.wrapped_slide.min(last);
        if !ui.ctx().egui_wants_keyboard_input() {
            let (left, right) = ui.input(|i| (i.key_pressed(egui::Key::ArrowLeft), i.key_pressed(egui::Key::ArrowRight)));
            if left && self.wrapped_slide > 0 {
                self.wrapped_slide -= 1;
            }
            if right && self.wrapped_slide < last {
                self.wrapped_slide += 1;
            }
        }
        let width = ui.available_width().min(760.0);
        let height = (ui.available_height() - 64.0).clamp(300.0, 480.0);
        let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        let (top, bottom) = PALETTE[self.wrapped_slide % PALETTE.len()];
        paint_fill(ui.painter(), rect, 0.0, Fill::Gradient(color(top), color(bottom)), None);
        self.paint_slide(ui, rect, slides[self.wrapped_slide], range);

        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if ui.add_enabled(self.wrapped_slide > 0, egui::Button::new("Previous")).clicked() {
                self.wrapped_slide -= 1;
            }
            if ui.add_enabled(self.wrapped_slide < last, egui::Button::new("Next")).clicked() {
                self.wrapped_slide += 1;
            }
            ui.add_space(10.0);
            ui.label(rich(format!("{} / {}", self.wrapped_slide + 1, slides.len()), 13.0, Color32::GRAY));
            ui.add_space(20.0);
            if ui.button("Open the official Spotify Wrapped").clicked() {
                let _ = webbrowser::open(OFFICIAL_WRAPPED);
            }
        });
    }

    fn paint_slide(&mut self, ui: &mut egui::Ui, rect: Rect, slide: Slide, range: &RangeStats) {
        let painter = ui.painter_at(rect);
        let white = Color32::WHITE;
        let soft = Color32::from_white_alpha(200);
        let cx = rect.center().x;
        let wrap = rect.width() - 80.0;
        let mut y = rect.top() + 36.0;
        let label = |text: &str, y: f32| {
            painter.text(pos2(cx, y), Align2::CENTER_TOP, text, FontId::proportional(14.0), soft);
        };
        match slide {
            Slide::Intro => {
                let mid = rect.center().y;
                centered(&painter, cx, mid - 70.0, "Your", 28.0, soft, wrap);
                centered(&painter, cx, mid - 40.0, "Wrapped", 64.0, white, wrap);
                centered(&painter, cx, mid + 44.0, self.stats_range.label(), 20.0, soft, wrap);
                centered(&painter, cx, rect.bottom() - 50.0, "Built from your top tracks and artists", 13.0, soft, wrap);
            }
            Slide::TopArtist => {
                label("Your top artist", y);
                let artist = &range.artists[0];
                let img = Rect::from_center_size(pos2(cx, y + 150.0), vec2(200.0, 200.0));
                let url = crate::models::pick_image(&artist.images, 300).map(|i| i.url.clone());
                match url.and_then(|u| self.thumb(&u)) {
                    Some(tex) => {
                        egui::Image::new(&tex).corner_radius(CornerRadius::same(100)).fit_to_exact_size(img.size()).paint_at(ui, img);
                    }
                    None => {
                        painter.circle_filled(img.center(), 100.0, Color32::from_white_alpha(40));
                    }
                }
                centered(&painter, cx, img.bottom() + 18.0, &artist.name, 40.0, white, wrap);
                if let Some(g) = artist.genres.first() {
                    centered(&painter, cx, img.bottom() + 70.0, g, 16.0, soft, wrap);
                }
            }
            Slide::TopArtists => {
                label("Your top 5 artists", y);
                y += 50.0;
                for (i, artist) in range.artists.iter().take(5).enumerate() {
                    let size = if i == 0 { 34.0 } else { 26.0 };
                    centered(&painter, cx, y, &format!("{}  {}", i + 1, artist.name), size, if i == 0 { white } else { soft }, wrap);
                    y += size + 14.0;
                }
            }
            Slide::TopTrack => {
                label("Your top song", y);
                let track = &range.tracks[0];
                let img = Rect::from_center_size(pos2(cx, y + 150.0), vec2(200.0, 200.0));
                let url = track.album.as_ref().and_then(|a| crate::models::pick_image(&a.images, 300)).map(|i| i.url.clone());
                match url.and_then(|u| self.thumb(&u)) {
                    Some(tex) => {
                        egui::Image::new(&tex).corner_radius(CornerRadius::same(8)).fit_to_exact_size(img.size()).paint_at(ui, img);
                    }
                    None => {
                        painter.rect_filled(img, 8.0, Color32::from_white_alpha(40));
                    }
                }
                let h = centered(&painter, cx, img.bottom() + 18.0, &track.name, 34.0, white, wrap);
                centered(&painter, cx, img.bottom() + 24.0 + h, &track.artist_names(), 18.0, soft, wrap);
            }
            Slide::TopTracks => {
                label("Your top 5 songs", y);
                y += 50.0;
                for (i, track) in range.tracks.iter().take(5).enumerate() {
                    let size = if i == 0 { 28.0 } else { 22.0 };
                    centered(&painter, cx, y, &format!("{}  {}", i + 1, track.name), size, if i == 0 { white } else { soft }, wrap);
                    y += size + 2.0;
                    centered(&painter, cx, y, &track.artist_names(), 13.0, Color32::from_white_alpha(150), wrap);
                    y += 22.0;
                }
            }
            Slide::Genres => {
                label("Your top genres", y);
                y += 50.0;
                let genres = range.genres(5);
                let top = genres.first().map_or(1, |g| g.1).max(1) as f32;
                let bar_left = rect.left() + 40.0;
                let max_w = rect.width() - 80.0;
                for (name, weight) in &genres {
                    painter.text(pos2(bar_left, y), Align2::LEFT_TOP, name, FontId::proportional(18.0), white);
                    let w = max_w * (*weight as f32 / top);
                    let bar = Rect::from_min_size(pos2(bar_left, y + 26.0), vec2(w.max(6.0), 8.0));
                    painter.rect_filled(bar, 4.0, Color32::from_white_alpha(210));
                    y += 56.0;
                }
            }
            Slide::Sound => {
                label("Your sound", y);
                y += 60.0;
                if let Some((name, line)) = range.persona() {
                    y += centered(&painter, cx, y, name, 52.0, white, wrap) + 8.0;
                    y += centered(&painter, cx, y, line, 18.0, soft, wrap) + 22.0;
                }
                if let Some(m) = range.mainstream() {
                    y += centered(&painter, cx, y, &format!("Mainstream score {m} / 100"), 20.0, white, wrap) + 8.0;
                }
                let decades = range.decades();
                if let Some((decade, _)) = decades.iter().max_by_key(|d| d.1) {
                    centered(&painter, cx, y, &format!("Most of your favorites are from the {decade}s"), 18.0, soft, wrap);
                }
            }
            Slide::Outro => {
                label("That is a wrap", y);
                y += 56.0;
                if let Some(a) = range.artists.first() {
                    y += centered(&painter, cx, y, &format!("Top artist: {}", a.name), 24.0, white, wrap) + 10.0;
                }
                if let Some(t) = range.tracks.first() {
                    y += centered(&painter, cx, y, &format!("Top song: {}", t.name), 24.0, white, wrap) + 10.0;
                }
                if let Some((g, _)) = range.genres(1).first() {
                    y += centered(&painter, cx, y, &format!("Top genre: {g}"), 24.0, white, wrap) + 10.0;
                }
                if range.total_minutes() > 0 {
                    centered(&painter, cx, y + 10.0, &format!("Your top songs alone are {} minutes of music", range.total_minutes()), 16.0, soft, wrap);
                }
            }
        }
    }
}

/// A rounded box with a big number and a small label.
pub(super) fn stat_tile(ui: &mut egui::Ui, value: &str, label: &str, value_color: Color32, label_color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(150.0, 72.0), Sense::hover());
    ui.painter().rect_filled(rect, 8.0, Color32::from_white_alpha(14));
    ui.painter().with_clip_rect(rect).text(pos2(rect.left() + 14.0, rect.top() + 12.0), Align2::LEFT_TOP, value, FontId::proportional(24.0), value_color);
    ui.painter().text(pos2(rect.left() + 14.0, rect.bottom() - 12.0), Align2::LEFT_BOTTOM, label, FontId::proportional(12.0), label_color);
}

/// A labelled horizontal bar, `fraction` of the full width.
pub(super) fn bar(ui: &mut egui::Ui, label: &str, fraction: f32, value: &str, width: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 26.0), Sense::hover());
    let label_w = 150.0;
    ui.painter()
        .with_clip_rect(Rect::from_min_size(rect.min, vec2(label_w - 6.0, rect.height())))
        .text(pos2(rect.left(), rect.center().y), Align2::LEFT_CENTER, label, FontId::proportional(13.0), Color32::from_gray(210));
    // Room for the value text after the bar, so it never runs into the next column.
    let galley = (!value.is_empty()).then(|| ui.painter().layout_no_wrap(value.to_owned(), FontId::proportional(12.0), Color32::GRAY));
    let value_w = galley.as_ref().map_or(0.0, |g| g.size().x + 8.0);
    let max_w = (width - label_w - value_w.max(40.0)).max(10.0);
    let bar = Rect::from_min_size(pos2(rect.left() + label_w, rect.center().y - 5.0), vec2((max_w * fraction).max(4.0), 10.0));
    ui.painter().rect_filled(bar, 5.0, color);
    if let Some(galley) = galley {
        let pos = pos2(bar.right() + 8.0, rect.center().y - galley.size().y / 2.0);
        ui.painter().with_clip_rect(rect).galley(pos, galley, Color32::GRAY);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn range_with(tracks: usize, artists: usize) -> RangeStats {
        let mut r = RangeStats::default();
        for i in 0..tracks {
            r.tracks.push(serde_json::from_value(serde_json::json!({ "name": format!("t{i}"), "popularity": 50 })).unwrap());
        }
        for i in 0..artists {
            r.artists.push(serde_json::from_value(serde_json::json!({ "name": format!("a{i}"), "genres": ["metal"] })).unwrap());
        }
        r
    }

    #[test]
    fn slides_exist_only_where_there_is_data() {
        assert_eq!(slides_for(&RangeStats::default()), [Slide::Intro, Slide::Outro]);
        let both = slides_for(&range_with(5, 5));
        assert_eq!(both.first(), Some(&Slide::Intro));
        assert_eq!(both.last(), Some(&Slide::Outro));
        for slide in [Slide::TopArtist, Slide::TopTrack, Slide::Genres, Slide::Sound] {
            assert!(both.contains(&slide), "{slide:?}");
        }
        let only_tracks = slides_for(&range_with(3, 0));
        assert!(only_tracks.contains(&Slide::TopTracks) && !only_tracks.contains(&Slide::TopArtists));
    }
}
