//! Spotify's own playlists (mixtapes, Release Radar, year reviews). The official API does not
//! give their songs to apps, so the window opens the web player in a web view of its own, lets
//! the user log in there, and reads what the page itself shows (see [`crate::spotify_site`]).
//! The page is opened on one playlist after the other, the script in it reports the songs the
//! page got, and the songs are written into playlists of the user with the normal client.
//! Off until the user switches it on in Settings.

use std::collections::VecDeque;
use std::sync::mpsc as std_mpsc;

use super::*;
use crate::spotify_site::{self, Entry, SiteMsg};

/// How long the page gets to show the songs of one playlist.
const READ_TIMEOUT: Duration = Duration::from_secs(40);
/// The size the hidden view has, so the page lays out as on a desktop and draws its library.
const HIDDEN_SIZE: (f64, f64) = (1100.0, 750.0);

/// One playlist of Spotify to read and write: a mirror that is kept up to date, or (with a
/// name) a copy of the day.
#[derive(Clone)]
pub(super) struct Job {
    pub(super) entry: Entry,
    pub(super) copy_as: Option<String>,
}

pub(super) enum Stage {
    /// The page was asked to open the playlist at this moment.
    Opening(Instant),
    /// The songs are being written into the playlist of the user.
    Writing,
}

/// A run: the playlists that are read one after the other and what came of it so far.
pub(super) struct Run {
    pub(super) queue: VecDeque<Job>,
    pub(super) current: Option<(Job, Stage)>,
    pub(super) done: Vec<String>,
    pub(super) failed: Vec<String>,
    /// A copy of the day (made on request) and not the mirrors.
    pub(super) copy: bool,
    pub(super) step: String,
}

/// What the background tasks of this feature report.
pub(super) enum Answer {
    /// The songs of a job were written: the id of a mirror that was made just now and how many
    /// songs it holds, or what went wrong.
    Written { job: Job, result: std::result::Result<(Option<String>, usize), String> },
}

pub(super) struct Site {
    pub(super) on: bool,
    pub(super) view: Option<wry::WebView>,
    pub(super) msg_tx: std_mpsc::Sender<SiteMsg>,
    pub(super) msg_rx: std_mpsc::Receiver<SiteMsg>,
    /// Whether the page says it is logged in.
    pub(super) logged_in: bool,
    /// The playlists of Spotify the library of the page showed.
    pub(super) lists: Vec<Entry>,
    /// What the page said about itself last (address, state, errors).
    pub(super) info: String,
    /// Make the view again before it is shown (a view made at the start may not paint).
    pub(super) rebuild: bool,
    /// Whether the view was made again for the login window that is open now.
    pub(super) rebuilt: bool,
    /// The copies kept up to date every hour: the switch, the state, the run that is on and
    /// when the next one may start.
    pub(super) auto: bool,
    pub(super) sync: spotify_site::Sync,
    pub(super) run: Option<Run>,
    pub(super) next_try: Instant,
    pub(super) sync_note: Option<String>,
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

fn auto_file() -> Option<std::path::PathBuf> {
    crate::equalizer::config_dir().map(|d| d.join("gui-spotify-site-auto.txt"))
}

/// Whether the copies are kept up to date (they are, once the feature is on).
fn load_auto() -> bool {
    auto_file().and_then(|p| std::fs::read_to_string(p).ok()).is_none_or(|t| t.trim() != "off")
}

fn save_auto(on: bool) {
    if cfg!(test) {
        return;
    }
    if let Some(path) = auto_file() {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, if on { "on" } else { "off" });
    }
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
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
            logged_in: false,
            lists: Vec::new(),
            info: String::new(),
            rebuild: false,
            rebuilt: false,
            auto: if cfg!(test) { true } else { load_auto() },
            sync: if cfg!(test) { spotify_site::Sync::default() } else { spotify_site::Sync::load() },
            run: None,
            next_try: Instant::now(),
            sync_note: None,
            message: None,
            connect_open: false,
            page_open: false,
            shown: false,
            tx,
            rx,
        }
    }

    pub(super) fn connected(&self) -> bool {
        self.logged_in
    }

    /// The id of the list a copy is being made of right now.
    pub(super) fn saving(&self) -> Option<&str> {
        let run = self.run.as_ref().filter(|r| r.copy)?;
        run.current.as_ref().map(|(j, _)| j.entry.id.as_str()).or_else(|| run.queue.front().map(|j| j.entry.id.as_str()))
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
            // may give it a list, the login state or the songs of a playlist.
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
        .with_bounds(wry::Rect { position: LogicalPosition::new(0, 0).into(), size: LogicalSize::new(HIDDEN_SIZE.0, HIDDEN_SIZE.1).into() })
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
                SiteMsg::Library(lists) => {
                    if self.site.sync.learn(&lists) {
                        self.site.sync.save();
                    }
                    // The library draws only the rows in view: what was seen stays.
                    for e in lists {
                        match self.site.lists.iter_mut().find(|k| k.id == e.id) {
                            Some(known) if !e.name.trim().is_empty() => known.name = e.name,
                            Some(_) => {}
                            None => self.site.lists.push(e),
                        }
                    }
                }
                SiteMsg::Session(logged_in) => {
                    let was = self.site.logged_in;
                    self.site.logged_in = logged_in;
                    // The login closes by itself once the page is logged in.
                    if logged_in && !was && self.site.connect_open {
                        self.site.connect_open = false;
                        self.site.page_open = true;
                    }
                }
                SiteMsg::Info(text) => self.site.info = text,
                SiteMsg::Songs { id, uris, total, error } => self.site_songs(&id, uris, total, &error),
            }
        }
        while let Ok(answer) = self.site.rx.try_recv() {
            match answer {
                Answer::Written { job, result } => self.site_written(job, result),
            }
        }
        self.drive_run();
        self.sync_when_due();
    }

    /// The page showed the songs of the playlist the run asked for: write them.
    fn site_songs(&mut self, id: &str, uris: Vec<String>, total: u64, error: &str) {
        let Some(run) = self.site.run.as_mut() else { return };
        let Some((job, Stage::Opening(_))) = &run.current else { return };
        if job.entry.id != id {
            return;
        }
        let job = job.clone();
        if uris.is_empty() {
            let why = if error.is_empty() { "the page showed no songs (is the web player logged in?)" } else { error };
            run.failed.push(format!("{}: {why}", job.entry.name));
            run.current = None;
            return;
        }
        let partial = if total as usize > uris.len() { format!(" (only {} of {total} songs)", uris.len()) } else { String::new() };
        run.step = format!("Writing {} songs into your library{partial}...", uris.len());
        run.current = Some((job.clone(), Stage::Writing));
        let tx = self.site.tx.clone();
        let own = self.client.clone();
        let copy = self.site.sync.copies.get(&job.entry.id).cloned();
        tokio::spawn(async move {
            let count = uris.len();
            let result = match &job.copy_as {
                Some(name) => spotify_site::save_copy(&own, name, &uris).await.map(|_| (None, count)),
                None => spotify_site::mirror(&own, &job.entry.name, &uris, copy.as_deref()).await.map(|m| (m.created.then_some(m.id), count)),
            };
            let _ = tx.send(Answer::Written { job, result: result.map_err(|e| e.to_string()) });
        });
    }

    fn site_written(&mut self, job: Job, result: std::result::Result<(Option<String>, usize), String>) {
        let Some(run) = self.site.run.as_mut() else { return };
        match result {
            Ok((created, _)) => {
                run.done.push(job.copy_as.clone().unwrap_or_else(|| job.entry.name.clone()));
                if let Some(id) = created {
                    self.site.sync.copies.insert(job.entry.id.clone(), id);
                    self.site.sync.save();
                }
            }
            Err(e) => run.failed.push(format!("{}: {e}", job.entry.name)),
        }
        run.current = None;
    }

    /// Moves a run on: opens the next playlist in the page, gives up on one the page does not
    /// show, and ends the run when nothing is left.
    fn drive_run(&mut self) {
        let connect_open = self.site.connect_open;
        let site = &mut self.site;
        let Some(run) = site.run.as_mut() else { return };
        match &run.current {
            Some((job, Stage::Opening(since))) if since.elapsed() > READ_TIMEOUT => {
                // The page does not show it: the rest would not either (not logged in, or a
                // page that changed), so the run ends here.
                run.failed.push(format!("{}: the web player did not show the songs in time", job.entry.name));
                run.failed.extend(run.queue.drain(..).map(|j| format!("{}: skipped", j.entry.name)));
                run.current = None;
            }
            Some(_) => return,
            None => {}
        }
        if let Some(job) = run.queue.front() {
            // The login window shows the same page: it is left alone while it is open.
            if connect_open {
                return;
            }
            let job = job.clone();
            run.queue.pop_front();
            run.step = format!("Opening {} in the web player...", job.entry.name);
            if let Some(view) = &site.view {
                let _ = view.load_url(&format!("{}/playlist/{}", spotify_site::SITE_URL, job.entry.id));
            }
            run.current = Some((job, Stage::Opening(Instant::now())));
            return;
        }
        // Nothing is left: the run is over.
        let Some(run) = site.run.take() else { return };
        if let Some(view) = &site.view {
            let _ = view.load_url(spotify_site::SITE_URL);
        }
        if run.copy {
            match (run.done.first(), run.failed.first()) {
                (Some(name), _) => {
                    self.app.apply(Msg::Notice(format!("Saved a copy: {name}")));
                    self.run(vec![Action::LoadPlaylists]);
                }
                (None, Some(why)) => self.site.message = Some(format!("The copy failed: {why}")),
                (None, None) => {}
            }
            return;
        }
        if run.failed.is_empty() {
            self.site.sync.last = now_secs();
            self.site.sync.save();
            self.site.next_try = Instant::now();
            self.site.sync_note = Some(format!("Updated: {}", if run.done.is_empty() { "nothing to update".to_owned() } else { run.done.join(", ") }));
        } else {
            self.site.next_try = Instant::now() + Duration::from_secs(600);
            self.site.sync_note = Some(format!("Not all copies were updated ({}). Trying again in 10 minutes.", run.failed.join("; ")));
        }
        if !run.done.is_empty() {
            self.run(vec![Action::LoadPlaylists]);
        }
    }

    /// Starts the run of the hourly copies when they are due and the page is logged in.
    fn sync_when_due(&mut self) {
        let site = &self.site;
        if !site.on || !site.auto || site.run.is_some() || cfg!(test) || site.connect_open || !site.logged_in || site.view.is_none() {
            return;
        }
        if Instant::now() < site.next_try || site.sync.known.is_empty() || !site.sync.due(now_secs()) {
            return;
        }
        self.start_sync();
    }

    fn start_run(&mut self, jobs: Vec<Job>, copy: bool) {
        if self.site.run.is_some() || jobs.is_empty() {
            return;
        }
        self.site.message = None;
        if !copy {
            self.site.sync_note = Some("Updating the copies...".into());
        }
        self.site.run = Some(Run { queue: jobs.into(), current: None, done: Vec::new(), failed: Vec::new(), copy, step: "Starting...".into() });
        self.drive_run();
    }

    /// Makes or updates one playlist of the user for each wanted list of Spotify.
    pub(super) fn start_sync(&mut self) {
        let jobs = self.site.sync.known.iter().filter(|e| spotify_site::wanted(&e.name)).map(|e| Job { entry: e.clone(), copy_as: None }).collect();
        self.start_run(jobs, false);
    }

    /// Makes a playlist of the day of one list of Spotify.
    pub(super) fn save_site_copy(&mut self, entry: Entry) {
        let name = spotify_site::copy_name(&entry.name, release_radar::today());
        self.start_run(vec![Job { entry, copy_as: Some(name) }], true);
    }

    /// The command: opens the list, or the login first when the page is not logged in.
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
        let hint = "Experimental. Opens the web player of Spotify in a window of its own, where you log in, to read your mixtapes, Release Radar and year reviews. Not allowed by Spotify's terms, so it is off until you switch it on. The login stays in the folder spotify-site-profile of the config directory; the token of the web player is never read.";
        if ui.checkbox(&mut on, "Read the playlists Spotify makes for me (experimental)").on_hover_text(hint).changed() {
            self.site.on = on;
            save_on(on);
            if !on {
                self.site.view = None;
                self.site.logged_in = false;
                self.site.run = None;
                self.site.lists.clear();
                self.site.connect_open = false;
                self.site.page_open = false;
                self.site.shown = false;
            }
        }
        if self.site.on {
            let mut auto = self.site.auto;
            if ui.checkbox(&mut auto, "Keep a playlist of each mixtape, Release Radar and year review up to date every hour").changed() {
                self.site.auto = auto;
                save_auto(auto);
            }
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
                // Hidden, but as big as a desktop window so the page keeps its library.
                let _ = view.set_bounds(wry::Rect { position: LogicalPosition::new(0, 0).into(), size: LogicalSize::new(HIDDEN_SIZE.0, HIDDEN_SIZE.1).into() });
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
        let mut sync_now = false;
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
                }
                // The wanted lists are the ones remembered, so they show before the page has
                // drawn its library again.
                let wanted = self.site.sync.known.clone();
                let others: Vec<&Entry> = self.site.lists.iter().filter(|e| !spotify_site::wanted(&e.name)).collect();
                if wanted.is_empty() && self.site.connected() {
                    ui.label("No mixtape, Release Radar or year review seen yet. Give the page a moment to show its library.");
                }
                let busy = self.site.run.is_some();
                let saving = self.site.saving().map(str::to_owned);
                let mut row = |ui: &mut egui::Ui, entry: &Entry| {
                    ui.horizontal(|ui| {
                        ui.label(if entry.name.trim().is_empty() { "(no name)" } else { entry.name.as_str() });
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            let label = if saving.as_deref() == Some(entry.id.as_str()) { "Saving..." } else { "Save a copy" };
                            if ui.add_enabled(!busy && self.site.logged_in, egui::Button::new(label)).on_hover_text("Makes a private playlist of your own with these songs").clicked() {
                                copy = Some(entry.clone());
                            }
                        });
                    });
                };
                // The lists scroll, so the buttons below stay in reach however long they are.
                egui::ScrollArea::vertical().max_height(300.0).auto_shrink([false, true]).show(ui, |ui| {
                    for entry in &wanted {
                        row(ui, entry);
                    }
                    if !others.is_empty() {
                        ui.add_space(6.0);
                        egui::CollapsingHeader::new(format!("Other playlists by Spotify ({})", others.len())).show(ui, |ui| {
                            for entry in &others {
                                row(ui, entry);
                            }
                        });
                    }
                });
                if let Some(run) = &self.site.run {
                    ui.add_space(4.0);
                    ui.label(rich(run.step.as_str(), 12.0, Color32::GRAY));
                }
                if let Some(message) = &self.site.message {
                    ui.add_space(6.0);
                    ui.colored_label(Color32::LIGHT_RED, message);
                }
                if self.site.connected() {
                    ui.add_space(6.0);
                    let last = if self.site.sync.last == 0 { "never".to_owned() } else { format!("{} min ago", now_secs().saturating_sub(self.site.sync.last) / 60) };
                    ui.label(rich(format!("Copies in your library: {} (updated {last}{}).", self.site.sync.copies.len(), if self.site.auto { ", every hour" } else { ", automatic updates are off" }), 12.0, Color32::GRAY));
                    if let Some(note) = &self.site.sync_note {
                        ui.label(rich(note.as_str(), 12.0, Color32::GRAY));
                    }
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if self.site.connected() && ui.add_enabled(!busy && !self.site.sync.known.is_empty(), egui::Button::new("Update the copies now")).clicked() {
                        sync_now = true;
                    }
                    if ui.button("Reload the page").on_hover_text("Loads the web player again so its library shows").clicked() {
                        reload = true;
                    }
                    if self.site.connected() && ui.button("Show the web player").clicked() {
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
        if reload && let Some(view) = &self.site.view {
            let _ = view.load_url(spotify_site::SITE_URL);
        }
        if sync_now {
            self.start_sync();
        }
        if log_out {
            if let Some(view) = &self.site.view {
                let _ = view.clear_all_browsing_data();
                let _ = view.load_url(spotify_site::SITE_URL);
            }
            self.site.logged_in = false;
            self.site.run = None;
            self.site.lists.clear();
            self.site.page_open = false;
        }
        if !open {
            self.site.page_open = false;
        }
    }
}
