//! Spotify's own playlists (Discover Weekly, Daily Mixes, Release Radar, "Your Top Songs").
//! The official API does not give their songs to apps, so the window opens the web player in
//! a web view of its own, lets the user log in there, and reads what the page itself
//! uses (see [`crate::spotify_site`]). Off until the user switches it on in Settings.

use std::sync::mpsc as std_mpsc;

use super::*;
use crate::spotify_site::{self, Entry, SiteMsg};

/// What the background tasks of this feature report.
pub(super) enum Answer {
    Lists(std::result::Result<spotify_site::Found, String>),
    Saved(String),
    Failed(String),
}

pub(super) struct Site {
    pub(super) on: bool,
    pub(super) view: Option<wry::WebView>,
    pub(super) msg_tx: std_mpsc::Sender<SiteMsg>,
    pub(super) msg_rx: std_mpsc::Receiver<SiteMsg>,
    /// The token of the web player, only kept in memory.
    pub(super) token: Option<String>,
    pub(super) scraped: Vec<Entry>,
    /// How many playlists the account has and how many of them are by Spotify.
    pub(super) seen: (usize, usize),
    /// What the page said about itself last (address, state, errors).
    pub(super) info: String,
    /// Make the view again before it is shown (a view made at the start may not paint).
    pub(super) rebuild: bool,
    /// Whether the view was made again for the login window that is open now.
    pub(super) rebuilt: bool,
    pub(super) lists: Vec<Entry>,
    pub(super) loading: bool,
    pub(super) saving: Option<String>,
    pub(super) message: Option<String>,
    /// The window with the web player to log in, and the one with the playlists.
    pub(super) connect_open: bool,
    pub(super) page_open: bool,
    /// Whether the view is shown right now (it is hidden whenever the login window is closed).
    pub(super) shown: bool,
    pub(super) tx: mpsc::UnboundedSender<Answer>,
    pub(super) rx: mpsc::UnboundedReceiver<Answer>,
}

fn file() -> Option<std::path::PathBuf> {
    crate::equalizer::config_dir().map(|d| d.join("gui-spotify-site.txt"))
}

/// Whether the feature is switched on (it is off until the user does it).
pub(super) fn load_on() -> bool {
    file().and_then(|p| std::fs::read_to_string(p).ok()).is_some_and(|t| t.trim() == "on")
}

fn save_on(on: bool) {
    if cfg!(test) {
        return;
    }
    if let Some(path) = file() {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, if on { "on" } else { "off" });
    }
}

impl Site {
    pub(super) fn new() -> Self {
        let (msg_tx, msg_rx) = std_mpsc::channel();
        let (tx, rx) = mpsc::unbounded_channel();
        Self {
            on: if cfg!(test) { false } else { load_on() },
            view: None,
            msg_tx,
            msg_rx,
            token: None,
            scraped: Vec::new(),
            seen: (0, 0),
            info: String::new(),
            rebuild: false,
            rebuilt: false,
            lists: Vec::new(),
            loading: false,
            saving: None,
            message: None,
            connect_open: false,
            page_open: false,
            shown: false,
            tx,
            rx,
        }
    }

    fn connected(&self) -> bool {
        self.token.is_some()
    }
}

fn build_view(frame: &eframe::Frame, tx: std_mpsc::Sender<SiteMsg>, ctx: egui::Context) -> std::result::Result<wry::WebView, String> {
    use wry::{WebContext, WebViewBuilder, dpi::{LogicalPosition, LogicalSize}};
    let data_dir = dirs::config_dir().map(|d| d.join("cr1tify").join("spotify-site-profile"));
    // The context must outlive the view; one per process is enough.
    let context = Box::leak(Box::new(WebContext::new(data_dir)));
    WebViewBuilder::new_with_web_context(context)
        .with_url(spotify_site::SITE_URL)
        .with_initialization_script(spotify_site::script())
        .with_ipc_handler(move |request| {
            // Only pages of Spotify itself may talk to the window, and only the web player
            // may give it a token or a list.
            let host = request.uri().host().unwrap_or_default().to_owned();
            let Some(msg) = spotify_site::parse(request.body()) else { return };
            let allowed = match msg {
                SiteMsg::Info(_) => host == spotify_site::SITE_HOST || host.ends_with(".spotify.com"),
                _ => host == spotify_site::SITE_HOST,
            };
            if allowed {
                let _ = tx.send(msg);
                ctx.request_repaint();
            }
        })
        .with_visible(false)
        .with_bounds(wry::Rect { position: LogicalPosition::new(0, 0).into(), size: LogicalSize::new(1, 1).into() })
        .build_as_child(frame)
        .map_err(|e| e.to_string())
}

impl GuiApp {
    /// Creates the web view once the feature is on, hidden until the user has to log in.
    pub(super) fn start_site_view(&mut self, frame: &eframe::Frame, ctx: &egui::Context) {
        if !self.site.on || cfg!(test) {
            return;
        }
        if self.site.rebuild {
            self.site.rebuild = false;
            self.site.view = None;
            self.site.shown = false;
        }
        if self.site.view.is_some() {
            return;
        }
        match build_view(frame, self.site.msg_tx.clone(), ctx.clone()) {
            Ok(view) => self.site.view = Some(view),
            Err(e) => {
                self.site.on = false;
                self.site.message = Some(format!("The web player view did not start: {e}"));
                self.site.page_open = true;
            }
        }
    }

    /// Takes in what the page and the background tasks reported.
    pub(super) fn pump_site(&mut self) {
        while let Ok(msg) = self.site.msg_rx.try_recv() {
            match msg {
                SiteMsg::Token(token) => {
                    let first = self.site.token.is_none();
                    self.site.token = Some(token);
                    // Only the first token closes the login: later ones come while the user looks
                    // at the page again (to let its library show).
                    if first && self.site.connect_open {
                        self.site.connect_open = false;
                        self.site.page_open = true;
                    }
                    if first || (self.site.lists.is_empty() && !self.site.loading) {
                        self.load_site_lists();
                    }
                }
                SiteMsg::Library(lists) => self.site.scraped = lists,
                SiteMsg::Info(text) => self.site.info = text,
            }
        }
        while let Ok(answer) = self.site.rx.try_recv() {
            match answer {
                Answer::Lists(result) => {
                    self.site.loading = false;
                    match result {
                        Ok(found) => {
                            self.site.message = None;
                            self.site.seen = (found.total, found.lists.len());
                            self.site.lists = spotify_site::merge(found.lists, &self.site.scraped);
                        }
                        Err(e) => {
                            // The page's own library may still know the lists, they stay.
                            self.site.message = Some(if e == "not_logged_in" {
                                "The web player is not logged in to your account yet. Use \"Show the web player\" and \"Go to the login page\" and log in there.".to_owned()
                            } else if e.starts_with("rate limited") {
                                format!("Spotify limits the requests for now ({e}). The lists below are from the web player's library; try Reload later.")
                            } else {
                                format!("The playlists could not be read: {e}")
                            });
                        }
                    }
                }
                Answer::Saved(name) => {
                    self.site.saving = None;
                    self.app.apply(Msg::Notice(format!("Saved a copy: {name}")));
                    self.run(vec![Action::LoadPlaylists]);
                }
                Answer::Failed(e) => {
                    self.site.saving = None;
                    self.site.message = Some(e);
                }
            }
        }
        // The page shows the library a moment after it loads: lists it found join the others.
        if !self.site.scraped.is_empty() {
            let merged = spotify_site::merge(std::mem::take(&mut self.site.lists), &self.site.scraped);
            self.site.lists = merged;
        }
    }

    fn load_site_lists(&mut self) {
        let Some(token) = self.site.token.clone() else { return };
        self.site.loading = true;
        let tx = self.site.tx.clone();
        tokio::spawn(async move {
            let client = spotify_site::site_client(&token);
            // The web player also hands a token to visitors who are not logged in: it has no
            // account behind it, which shows right here.
            let result = match client.me().await {
                Ok(_) => spotify_site::made_for_you(&client).await.map_err(|e| e.to_string()),
                Err(crate::error::Error::RateLimited(wait)) => Err(format!("rate limited, retry after {wait:?}")),
                Err(_) => Err("not_logged_in".to_owned()),
            };
            let _ = tx.send(Answer::Lists(result));
        });
    }

    fn save_site_copy(&mut self, entry: Entry) {
        let Some(token) = self.site.token.clone() else { return };
        if self.site.saving.is_some() {
            return;
        }
        self.site.saving = Some(entry.id.clone());
        let tx = self.site.tx.clone();
        let client = self.client.clone();
        let name = spotify_site::copy_name(&entry.name, release_radar::today());
        tokio::spawn(async move {
            let answer = async {
                let site = spotify_site::site_client(&token);
                let songs = spotify_site::songs(&site, &entry.id).await?;
                if songs.is_empty() {
                    return Err(crate::error::Error::Auth("Spotify gave no songs for this playlist".into()));
                }
                let uris: Vec<String> = songs.into_iter().map(|t| t.uri).collect();
                let list = client.create_playlist(&name, false, Some("A copy of a playlist made by Spotify, saved by Cr1TiFy")).await?;
                if let Some(id) = list.id.as_deref() {
                    client.playlist_add(id, &uris).await?;
                }
                Ok::<_, crate::error::Error>(name)
            }
            .await;
            let _ = tx.send(match answer {
                Ok(name) => Answer::Saved(name),
                Err(e) => Answer::Failed(format!("The copy failed: {e}")),
            });
        });
    }

    /// The command: opens the list, or the login first when there is no token yet.
    pub(super) fn open_site_page(&mut self) {
        if !self.site.on {
            self.app.apply(Msg::Notice("Switch on \"Spotify's own playlists\" in Settings first".into()));
            return;
        }
        if self.site.connected() {
            self.site.page_open = true;
        } else {
            self.site.connect_open = true;
        }
    }

    /// The settings part: the switch and what it means.
    pub(super) fn draw_site_settings(&mut self, ui: &mut egui::Ui) {
        ui.label(rich("Spotify's own playlists", 15.0, ui.visuals().strong_text_color()));
        ui.add_space(2.0);
        let mut on = self.site.on;
        let hint = "Experimental. Opens the web player of Spotify in a window of its own, where you log in, to read Discover Weekly, Daily Mixes, Release Radar and the year playlist. Not allowed by Spotify's terms, so it is off until you switch it on. The login stays in the folder spotify-site-profile of the config directory, the token is only kept in memory.";
        if ui.checkbox(&mut on, "Read the playlists Spotify makes for me (experimental)").on_hover_text(hint).changed() {
            self.site.on = on;
            save_on(on);
            if !on {
                self.site.view = None;
                self.site.token = None;
                self.site.lists.clear();
                self.site.connect_open = false;
                self.site.page_open = false;
                self.site.shown = false;
            }
        }
        if self.site.on {
            ui.horizontal(|ui| {
                let label = if self.site.connected() { "Open the playlists" } else { "Connect to Spotify" };
                if ui.button(label).clicked() {
                    self.open_site_page();
                }
                ui.label(rich(if self.site.connected() { "Connected." } else { "Not connected." }, 12.0, Color32::GRAY));
            });
        }
    }

    /// The login window with the web player in it, and the window with the playlists.
    pub(super) fn draw_site(&mut self, ctx: &egui::Context) {
        use wry::dpi::{LogicalPosition, LogicalSize};
        if self.site.connect_open {
            let mut open = true;
            let mut rect = None;
            let mut reload_page = false;
            let mut login_page = false;
            egui::Window::new("Connect to Spotify")
                .id(egui::Id::NULL.with("site connect"))
                .collapsible(false)
                .resizable(false)
                .open(&mut open)
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label("Log in below as in any browser. This window closes by itself once it is connected.");
                    ui.horizontal(|ui| {
                        if ui.button("Reload the page").clicked() {
                            reload_page = true;
                        }
                        if ui.button("Go to the login page").clicked() {
                            login_page = true;
                        }
                    });
                    let (r, _) = ui.allocate_exact_size(vec2(840.0, 470.0), Sense::hover());
                    rect = Some(r);
                    let info = if self.site.info.is_empty() { "The page has not reported yet." } else { self.site.info.as_str() };
                    ui.label(rich(format!("Page: {info}"), 11.0, Color32::GRAY));
                });
            // A view made at the start of the program may not paint: the first time the login
            // window opens it is made again (the login stays in its profile folder).
            if !self.site.shown && !self.site.rebuilt && self.site.view.is_some() {
                self.site.rebuild = true;
                self.site.rebuilt = true;
                ctx.request_repaint();
            } else if let (Some(view), Some(r)) = (&self.site.view, rect) {
                if !self.site.shown {
                    let _ = view.focus();
                }
                let _ = view.set_bounds(wry::Rect {
                    position: LogicalPosition::new(f64::from(r.min.x), f64::from(r.min.y)).into(),
                    size: LogicalSize::new(f64::from(r.width()), f64::from(r.height())).into(),
                });
                let _ = view.set_visible(true);
                self.site.shown = true;
            }
            if let Some(view) = &self.site.view {
                if reload_page {
                    let _ = view.load_url(spotify_site::SITE_URL);
                }
                if login_page {
                    let _ = view.load_url(spotify_site::LOGIN_URL);
                }
            }
            ctx.request_repaint_after(Duration::from_millis(100));
            if !open {
                self.site.connect_open = false;
            }
        }
        if !self.site.connect_open {
            self.site.rebuilt = false;
        }
        if !self.site.connect_open && self.site.shown {
            if let Some(view) = &self.site.view {
                let _ = view.set_visible(false);
            }
            self.site.shown = false;
        }

        if !self.site.page_open {
            return;
        }
        let mut open = true;
        let mut copy = None;
        let mut reload = false;
        let mut log_out = false;
        egui::Window::new("Playlists made by Spotify")
            .id(egui::Id::NULL.with("site page"))
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .default_width(460.0)
            .show(ctx, |ui| {
                if !self.site.connected() {
                    ui.label("Not connected. Open the login and log in to Spotify there.");
                    if ui.button("Connect to Spotify").clicked() {
                        self.site.connect_open = true;
                    }
                } else if self.site.loading {
                    ui.label("Reading the playlists...");
                } else if self.site.lists.is_empty() {
                    ui.label("No playlists by Spotify yet.");
                }
                let (wanted, others): (Vec<&Entry>, Vec<&Entry>) = self.site.lists.iter().partition(|e| spotify_site::wanted(&e.name));
                let busy = self.site.saving.is_some();
                let saving = self.site.saving.clone();
                let mut row = |ui: &mut egui::Ui, entry: &Entry| {
                    ui.horizontal(|ui| {
                        ui.label(if entry.name.trim().is_empty() { "(no name)" } else { entry.name.as_str() });
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            let label = if saving.as_deref() == Some(entry.id.as_str()) { "Saving..." } else { "Save a copy" };
                            if ui.add_enabled(!busy, egui::Button::new(label)).on_hover_text("Makes a private playlist of your own with these songs").clicked() {
                                copy = Some(entry.clone());
                            }
                        });
                    });
                };
                for entry in &wanted {
                    row(ui, entry);
                }
                if wanted.is_empty() && self.site.connected() && !self.site.loading {
                    ui.label("No mixtape, Release Radar or year review found.");
                }
                if !others.is_empty() {
                    ui.add_space(6.0);
                    egui::CollapsingHeader::new(format!("Other playlists by Spotify ({})", others.len())).show(ui, |ui| {
                        for entry in &others {
                            row(ui, entry);
                        }
                    });
                }
                if self.site.connected() && !self.site.loading {
                    ui.add_space(4.0);
                    let (total, by_spotify) = self.site.seen;
                    ui.label(rich(format!("Your library has {total} playlists, {by_spotify} of them by Spotify, {} more seen on the page.", self.site.scraped.len()), 11.5, Color32::GRAY));
                }
                if let Some(message) = &self.site.message {
                    ui.add_space(6.0);
                    ui.colored_label(Color32::LIGHT_RED, message);
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if self.site.connected() && ui.button("Reload").clicked() {
                        reload = true;
                    }
                    if self.site.connected() && ui.button("Show the web player").on_hover_text("Opens the page again so its library shows, then Reload").clicked() {
                        self.site.connect_open = true;
                    }
                    if ui.button("Log out of the web player").clicked() {
                        log_out = true;
                    }
                });
            });
        if let Some(entry) = copy {
            self.save_site_copy(entry);
        }
        if reload {
            self.load_site_lists();
        }
        if log_out {
            if let Some(view) = &self.site.view {
                let _ = view.clear_all_browsing_data();
                let _ = view.load_url(spotify_site::SITE_URL);
            }
            self.site.token = None;
            self.site.lists.clear();
            self.site.scraped.clear();
            self.site.page_open = false;
        }
        if !open {
            self.site.page_open = false;
        }
    }
}
