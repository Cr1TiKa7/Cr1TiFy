//! A native window for the client, built with egui.
//!
//! It shares its state with the terminal UI: [`App`] holds the lists and the playback
//! state, the same [`Action`]s are executed against the API in background tasks, and
//! the answers come back as [`Msg`]. This module only draws that state and turns
//! clicks into calls on [`App`].

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use eframe::egui::{self, Align, Color32, Layout, RichText};
use tokio::sync::mpsc;

use crate::{
    client::Client,
    error::{Error, Result},
    models::format_duration,
    tui::{
        self,
        app::{Action, App, Msg, Tab},
    },
};

/// Playback is re-read from Spotify this often.
const POLL_EVERY: Duration = Duration::from_secs(3);
/// The window repaints at least this often, so answers from the network show up.
const REPAINT_EVERY: Duration = Duration::from_millis(200);
const ROW_HEIGHT: f32 = 26.0;
const ACCENT: Color32 = Color32::from_rgb(30, 215, 96);

/// Opens the window and blocks until it is closed. Needs a running tokio runtime
/// entered on this thread, because the API calls are spawned on it.
pub fn run(client: Client) -> Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Cr1TiFy")
            .with_inner_size([960.0, 640.0])
            .with_min_inner_size([640.0, 420.0]),
        ..Default::default()
    };
    let client = Arc::new(client);
    eframe::run_native(
        "Cr1TiFy",
        options,
        Box::new(move |_cc| Ok(Box::new(GuiApp::new(client)))),
    )
    .map_err(|e| Error::Io(std::io::Error::other(e.to_string())))
}

/// One line of a list: a main text and a smaller grey one next to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub title: String,
    pub detail: String,
}

fn track_row(t: &crate::models::Track) -> Row {
    Row {
        title: t.name.clone(),
        detail: format!("{}  {}", t.artist_names(), format_duration(t.duration_ms)).trim().to_owned(),
    }
}

/// The rows of the list of the current tab, or of the opened playlist or album.
pub fn rows(app: &App) -> Vec<Row> {
    if let Some(v) = app.detail_view() {
        return v.tracks.iter().map(track_row).collect();
    }
    match app.tab {
        Tab::Playing => Vec::new(),
        Tab::Playlists => app
            .playlists
            .iter()
            .map(|p| Row {
                title: p.name.clone(),
                detail: p.tracks.as_ref().map(|t| format!("{} tracks", t.total)).unwrap_or_default(),
            })
            .collect(),
        Tab::Albums => app
            .albums
            .iter()
            .map(|a| {
                let artists = a.artists.iter().map(|x| x.name.as_str()).collect::<Vec<_>>().join(", ");
                let year = a.release_date.as_deref().and_then(|d| d.get(..4)).unwrap_or("");
                Row { title: a.name.clone(), detail: format!("{artists}  {year}").trim().to_owned() }
            })
            .collect(),
        Tab::Liked => app.liked.iter().map(track_row).collect(),
        Tab::Artists => app
            .artists
            .iter()
            .map(|a| Row { title: a.name.clone(), detail: String::new() })
            .collect(),
        Tab::Queue => app
            .queue
            .as_ref()
            .map(|q| q.queue.iter().map(track_row).collect())
            .unwrap_or_default(),
        Tab::Search => app.search_results.iter().map(track_row).collect(),
    }
}

/// Copies a decoded cover into an image egui can upload as a texture.
pub fn color_image(img: &image::RgbImage) -> egui::ColorImage {
    egui::ColorImage::from_rgb([img.width() as usize, img.height() as usize], img.as_raw())
}

struct GuiApp {
    app: App,
    client: Arc<Client>,
    tx: mpsc::UnboundedSender<Msg>,
    rx: mpsc::UnboundedReceiver<Msg>,
    last_poll: Instant,
    /// The cover as a texture, with the URL it was made from.
    texture: Option<(String, egui::TextureHandle)>,
}

impl GuiApp {
    fn new(client: Arc<Client>) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        tui::spawn_playback_poll(client.clone(), tx.clone(), Duration::ZERO);
        Self {
            app: App::new(),
            client,
            tx,
            rx,
            last_poll: Instant::now(),
            texture: None,
        }
    }

    fn run(&mut self, actions: Vec<Action>) {
        for action in actions {
            tui::dispatch(self.client.clone(), self.tx.clone(), action);
        }
    }

    /// Takes in the answers that arrived and polls the playback now and then.
    fn pump(&mut self) {
        while let Ok(msg) = self.rx.try_recv() {
            self.app.apply(msg);
            if let Some(url) = self.app.take_cover_request() {
                tui::spawn_cover_load(self.client.clone(), self.tx.clone(), url);
            }
        }
        if self.last_poll.elapsed() >= POLL_EVERY {
            self.last_poll = Instant::now();
            tui::spawn_playback_poll(self.client.clone(), self.tx.clone(), Duration::ZERO);
        }
    }

    /// Keeps the texture in step with the cover in the app state.
    fn sync_texture(&mut self, ctx: &egui::Context) {
        match (&self.app.cover, &self.texture) {
            (Some(c), Some((url, _))) if c.url == *url => {}
            (Some(c), _) => {
                let tex = ctx.load_texture("cover", color_image(&c.image), egui::TextureOptions::LINEAR);
                self.texture = Some((c.url.clone(), tex));
            }
            (None, _) => self.texture = None,
        }
    }

    fn draw(&mut self, ui: &mut egui::Ui) {
        self.pump();
        self.sync_texture(&ui.ctx().clone());

        egui::Panel::top("tabs").show(ui, |ui| self.draw_tabs(ui));
        egui::Panel::bottom("status").show(ui, |ui| self.draw_status(ui));
        egui::Panel::bottom("player").show(ui, |ui| self.draw_player(ui));
        egui::CentralPanel::default().show(ui, |ui| match self.app.tab {
            Tab::Playing => self.draw_playing(ui),
            Tab::Search => self.draw_search(ui),
            _ => self.draw_list(ui),
        });
        self.draw_picker(&ui.ctx().clone());

        let ctx = ui.ctx();
        if !ctx.egui_wants_keyboard_input() && ctx.input(|i| i.key_pressed(egui::Key::Space)) {
            let actions = self.app.toggle_play();
            self.run(actions);
        }
        ctx.request_repaint_after(REPAINT_EVERY);
    }

    fn draw_tabs(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            for tab in Tab::ALL {
                let text = RichText::new(tab.title()).size(15.0);
                if ui.selectable_label(self.app.tab == tab, text).clicked() {
                    let actions = self.app.switch_tab(tab);
                    self.run(actions);
                }
            }
        });
    }

    fn draw_status(&mut self, ui: &mut egui::Ui) {
        let (text, color) = match &self.app.status {
            Some(s) if s.error => (s.text.as_str(), Color32::LIGHT_RED),
            Some(s) => (s.text.as_str(), ACCENT),
            None => ("", Color32::GRAY),
        };
        ui.label(RichText::new(if text.is_empty() { " " } else { text }).color(color));
    }

    fn draw_playing(&mut self, ui: &mut egui::Ui) {
        let Some(track) = self.app.current_track().cloned() else {
            ui.centered_and_justified(|ui| ui.label("Nothing is playing"));
            return;
        };
        ui.horizontal_top(|ui| {
            if let Some((_, tex)) = &self.texture {
                ui.add(egui::Image::new(tex).fit_to_exact_size(egui::vec2(280.0, 280.0)));
            }
            ui.vertical(|ui| {
                ui.label(RichText::new(&track.name).size(26.0).strong());
                ui.label(RichText::new(track.artist_names()).size(18.0));
                if let Some(album) = &track.album {
                    ui.label(RichText::new(&album.name).size(15.0).color(Color32::GRAY));
                }
                if let Some(device) = self.app.playback.as_ref().and_then(|p| p.device.as_ref()) {
                    ui.add_space(8.0);
                    ui.label(RichText::new(format!("on {} ({})", device.name, device.kind)).color(Color32::GRAY));
                }
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui.button("Add to queue").clicked() {
                        let actions = self.app.queue_selected();
                        self.run(actions);
                    }
                    if ui.button("Like").clicked() {
                        let actions = self.app.like_selected();
                        self.run(actions);
                    }
                    if ui.button("Unlike").clicked() {
                        let actions = self.app.unlike_selected();
                        self.run(actions);
                    }
                });
            });
        });
    }

    fn draw_search(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let edit = ui.add(
                egui::TextEdit::singleline(&mut self.app.search_input)
                    .hint_text("Search tracks")
                    .desired_width(ui.available_width() - 90.0),
            );
            let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if ui.button("Search").clicked() || enter {
                let actions = self.app.submit_search();
                self.run(actions);
            }
        });
        ui.separator();
        self.draw_list(ui);
    }

    fn draw_list(&mut self, ui: &mut egui::Ui) {
        if let Some(view) = self.app.detail_view() {
            let (name, shown, total) = (view.name.clone(), view.tracks.len(), view.total);
            ui.horizontal(|ui| {
                if ui.button("< Back").clicked() {
                    self.app.go_back();
                }
                ui.label(RichText::new(name).size(18.0).strong());
                ui.label(RichText::new(format!("{shown} of {total}")).color(Color32::GRAY));
            });
            ui.separator();
        }
        let rows = rows(&self.app);
        if rows.is_empty() {
            let text = if self.app.tab == Tab::Search { "No results yet" } else { "Nothing here yet" };
            ui.label(RichText::new(text).color(Color32::GRAY));
            return;
        }
        let selected = self.app.selection();
        let opens = self.app.detail_view().is_none() && matches!(self.app.tab, Tab::Playlists | Tab::Albums);
        let mut actions = Vec::new();
        let out = egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(
            ui,
            ROW_HEIGHT,
            rows.len(),
            |ui, range| {
                for i in range.clone() {
                    let row = &rows[i];
                    let text = if row.detail.is_empty() {
                        row.title.clone()
                    } else {
                        format!("{}      {}", row.title, row.detail)
                    };
                    let resp = ui.add_sized(
                        [ui.available_width(), ROW_HEIGHT - 2.0],
                        egui::Button::selectable(i == selected, text).wrap_mode(egui::TextWrapMode::Truncate),
                    );
                    if resp.double_clicked() {
                        actions.extend(self.app.select(i));
                        actions.extend(self.app.activate());
                    } else if resp.clicked() {
                        actions.extend(self.app.select(i));
                    }
                    resp.context_menu(|ui| {
                        actions.extend(self.app.select(i));
                        if ui.button(if opens { "Open" } else { "Play" }).clicked() {
                            actions.extend(self.app.activate());
                            ui.close();
                        }
                        if !opens && self.app.tab != Tab::Artists {
                            if ui.button("Add to queue").clicked() {
                                actions.extend(self.app.queue_selected());
                                ui.close();
                            }
                            if ui.button("Like").clicked() {
                                actions.extend(self.app.like_selected());
                                ui.close();
                            }
                            if ui.button("Unlike").clicked() {
                                actions.extend(self.app.unlike_selected());
                                ui.close();
                            }
                        }
                    });
                }
                range.end
            },
        );
        // Scrolling to the end of what is loaded pulls in the next page.
        actions.extend(self.app.load_more_near(out.inner.saturating_sub(1)));
        self.run(actions);
    }

    fn draw_player(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if let Some((_, tex)) = &self.texture {
                ui.add(egui::Image::new(tex).fit_to_exact_size(egui::vec2(72.0, 72.0)));
            }
            ui.vertical(|ui| {
                self.draw_now_playing(ui);
                self.draw_seek(ui);
                self.draw_controls(ui);
            });
        });
        ui.add_space(4.0);
    }

    fn draw_now_playing(&mut self, ui: &mut egui::Ui) {
        match self.app.current_track() {
            Some(t) => {
                ui.label(RichText::new(&t.name).strong().size(15.0));
                ui.label(RichText::new(t.artist_names()).color(Color32::GRAY));
            }
            None => {
                ui.label(RichText::new("Nothing is playing").size(15.0));
            }
        }
    }

    fn draw_seek(&mut self, ui: &mut egui::Ui) {
        let Some(duration) = self.app.current_track().map(|t| t.duration_ms).filter(|d| *d > 0) else {
            return;
        };
        let mut pos = self.app.progress_ms() as f64;
        ui.horizontal(|ui| {
            ui.label(format_duration(pos as u64));
            ui.spacing_mut().slider_width = (ui.available_width() - 60.0).max(80.0);
            let resp = ui.add(egui::Slider::new(&mut pos, 0.0..=duration as f64).show_value(false));
            if resp.drag_stopped() || (resp.changed() && !resp.dragged()) {
                let actions = self.app.seek_to(pos as u64);
                self.run(actions);
            }
            ui.label(format_duration(duration));
        });
    }

    fn draw_controls(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.button("Prev").clicked() {
                self.run(vec![Action::Previous]);
            }
            let label = if self.app.is_playing() { "Pause" } else { "Play" };
            if ui.button(RichText::new(label).strong()).clicked() {
                let actions = self.app.toggle_play();
                self.run(actions);
            }
            if ui.button("Next").clicked() {
                self.run(vec![Action::Next]);
            }
            ui.separator();
            let shuffle = self.app.playback.as_ref().and_then(|p| p.shuffle_state).unwrap_or(false);
            if ui.selectable_label(shuffle, "Shuffle").clicked() {
                let actions = self.app.toggle_shuffle();
                self.run(actions);
            }
            let repeat = self.app.playback.as_ref().and_then(|p| p.repeat_state.clone()).unwrap_or_else(|| "off".into());
            if ui.selectable_label(repeat != "off", format!("Repeat: {repeat}")).clicked() {
                let actions = self.app.cycle_repeat();
                self.run(actions);
            }
            ui.separator();
            if ui.button("Devices").clicked() {
                self.run(vec![Action::LoadDevices]);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(vol) = self.app.volume() {
                    let mut v = vol as f64;
                    ui.spacing_mut().slider_width = 110.0;
                    let resp = ui.add(egui::Slider::new(&mut v, 0.0..=100.0).show_value(false));
                    if resp.drag_stopped() || (resp.changed() && !resp.dragged()) {
                        let actions = self.app.set_volume_to(v as u8);
                        self.run(actions);
                    }
                    ui.label("Volume");
                }
            });
        });
    }

    fn draw_picker(&mut self, ctx: &egui::Context) {
        let Some(picker) = &self.app.picker else { return };
        let devices: Vec<_> = picker
            .devices
            .iter()
            .map(|d| (d.name.clone(), d.kind.clone(), d.is_active))
            .collect();
        let mut chosen = None;
        let mut close = false;
        egui::Window::new("Playback device")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                for (i, (name, kind, active)) in devices.iter().enumerate() {
                    let mark = if *active { "  (active)" } else { "" };
                    if ui.selectable_label(*active, format!("{name}  [{kind}]{mark}")).clicked() {
                        chosen = Some(i);
                    }
                }
                ui.separator();
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        if let Some(i) = chosen {
            let actions = self.app.choose_device(i);
            self.run(actions);
        } else if close {
            self.app.close_picker();
        }
    }
}

impl eframe::App for GuiApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.draw(ui);
    }
}

#[cfg(test)]
mod tests {
    use image::{Rgb, RgbImage};

    use super::*;
    use crate::{
        models::{Album, Artist, Device, Playlist, PlaylistTracksRef, Queue},
        tui::app::tests_support::{playing_state, track},
    };

    fn album(n: &str) -> Album {
        Album {
            id: Some(n.into()),
            name: format!("Album {n}"),
            uri: format!("spotify:album:{n}"),
            artists: vec![Artist {
                id: None,
                name: "Daft Punk".into(),
                uri: String::new(),
                genres: Vec::new(),
            }],
            release_date: Some("2013-05-17".into()),
            total_tracks: Some(13),
            images: Vec::new(),
        }
    }

    fn playlist(n: &str) -> Playlist {
        Playlist {
            id: Some(n.into()),
            name: format!("PL {n}"),
            uri: format!("spotify:playlist:{n}"),
            description: None,
            owner: None,
            tracks: Some(PlaylistTracksRef { total: 42 }),
        }
    }

    #[test]
    fn rows_describe_every_list() {
        let mut app = App::new();
        assert!(rows(&app).is_empty());

        app.tab = Tab::Albums;
        app.apply(Msg::Albums { albums: vec![album("1")], total: 1, offset: 1, append: false });
        assert_eq!(
            rows(&app),
            vec![Row { title: "Album 1".into(), detail: "Daft Punk  2013".into() }]
        );

        app.tab = Tab::Playlists;
        app.apply(Msg::Playlists(vec![playlist("p")]));
        assert_eq!(rows(&app), vec![Row { title: "PL p".into(), detail: "42 tracks".into() }]);

        app.tab = Tab::Liked;
        app.apply(Msg::Liked { tracks: vec![track("x")], total: 1, offset: 1, append: false });
        // 200 s without artists: the detail is only the duration.
        assert_eq!(rows(&app), vec![Row { title: "x".into(), detail: "3:20".into() }]);

        app.tab = Tab::Queue;
        app.apply(Msg::Queue(Queue { currently_playing: None, queue: vec![track("q1"), track("q2")] }));
        assert_eq!(rows(&app).len(), 2);

        app.tab = Tab::Search;
        app.apply(Msg::SearchResults(vec![track("s")]));
        assert_eq!(rows(&app)[0].title, "s");
    }

    #[test]
    fn an_opened_playlist_shows_its_tracks() {
        let mut app = App::new();
        app.tab = Tab::Playlists;
        app.apply(Msg::Playlists(vec![playlist("p")]));
        app.apply(Msg::DetailTracks {
            tab: Tab::Playlists,
            name: "PL p".into(),
            uri: "spotify:playlist:p".into(),
            tracks: vec![track("t1"), track("t2"), track("t3")],
            total: 3,
            offset: 3,
            append: false,
        });
        assert_eq!(rows(&app).len(), 3);
        app.go_back();
        assert_eq!(rows(&app).len(), 1);
    }

    #[test]
    fn color_image_keeps_size_and_pixels() {
        let mut img = RgbImage::new(3, 2);
        img.put_pixel(2, 1, Rgb([10, 20, 30]));
        let c = color_image(&img);
        assert_eq!(c.resolution(), [3, 2]);
        assert_eq!(c.pixels()[5], Color32::from_rgb(10, 20, 30));
        assert_eq!(c.pixels()[0], Color32::from_rgb(0, 0, 0));
    }

    fn gui() -> GuiApp {
        // Nothing listens on port 1: background requests fail, the window must still work.
        let session = crate::Session {
            client_id: "cid".into(),
            redirect_uri: "http://127.0.0.1:8888/callback".into(),
            token: crate::auth::Token {
                access_token: "t".into(),
                refresh_token: None,
                expires_at: u64::MAX,
                scope: String::new(),
            },
        };
        let client = Client::new(session, None).with_base_urls("http://127.0.0.1:1", "http://127.0.0.1:1");
        GuiApp::new(Arc::new(client))
    }

    fn frame(gui: &mut GuiApp, ctx: &egui::Context) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(960.0, 640.0))),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| gui.draw(ui));
        output.textures_delta.clear();
    }

    #[tokio::test]
    async fn every_tab_draws_without_panicking() {
        let ctx = egui::Context::default();
        let mut gui = gui();
        gui.app.apply(Msg::Playback(Some(playing_state())));
        gui.app.apply(Msg::Playlists(vec![playlist("p")]));
        gui.app.apply(Msg::Albums { albums: vec![album("1")], total: 1, offset: 1, append: false });
        gui.app.apply(Msg::Liked {
            tracks: (0..60).map(|i| track(&format!("t{i}"))).collect(),
            total: 60,
            offset: 60,
            append: false,
        });
        gui.app.apply(Msg::SearchResults(vec![track("s")]));
        for tab in Tab::ALL {
            gui.app.tab = tab;
            frame(&mut gui, &ctx);
            frame(&mut gui, &ctx);
        }
    }

    #[tokio::test]
    async fn cover_and_device_picker_draw() {
        let ctx = egui::Context::default();
        let mut gui = gui();
        gui.app.apply(Msg::Playback(Some(playing_state())));
        gui.app.cover = Some(crate::tui::app::CoverImage {
            url: "u".into(),
            image: RgbImage::from_pixel(8, 8, Rgb([1, 2, 3])),
        });
        gui.app.apply(Msg::Devices(vec![Device {
            id: Some("d".into()),
            name: "PC".into(),
            kind: "Computer".into(),
            is_active: true,
            volume_percent: Some(40),
        }]));
        frame(&mut gui, &ctx);
        assert!(gui.texture.as_ref().is_some_and(|(url, _)| url == "u"));
        assert!(gui.app.picker.is_some());
        // The cover disappears with the state.
        gui.app.cover = None;
        frame(&mut gui, &ctx);
        assert!(gui.texture.is_none());
    }
}
