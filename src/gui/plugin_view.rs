//! Plugins in the window: the list in Settings with a switch for each, what the running ones
//! ask for, and the events they get (see [`crate::plugins`] for the protocol).

use super::*;
use crate::plugins::{self, Found, Request, Update};

/// What the plugins may do to the player in one frame, so that a runaway plugin cannot flood
/// the Spotify API.
const REQUESTS_PER_FRAME: usize = 8;

/// The plugins of the window.
pub(super) struct Plugins {
    pub host: plugins::Host,
    pub list: Vec<Found>,
    pub enabled: Vec<String>,
    /// Why a plugin is not running: it could not start or it ended.
    pub problems: HashMap<String, String>,
    /// What the plugins were told last, to send only changes.
    pub told: (Option<String>, bool),
    /// The volume and the queue they were told, and where the song was when last looked at.
    pub told_volume: Option<u32>,
    pub told_queue: Vec<String>,
    pub seen: Option<(String, u64, Instant, bool)>,
}

impl Plugins {
    /// The plugins on disk. In tests nothing is read or started.
    pub(super) fn load() -> Self {
        let mut p = Plugins { host: plugins::Host::default(), list: Vec::new(), enabled: Vec::new(), problems: HashMap::new(), told: (None, false), told_volume: None, told_queue: Vec::new(), seen: None };
        if cfg!(test) {
            return p;
        }
        if let (Some(dir), Some(config)) = (plugins::plugins_dir(), crate::equalizer::config_dir()) {
            p.list = plugins::discover(&dir);
            p.enabled = plugins::load_enabled(&config);
            for found in &p.list {
                if p.enabled.contains(&found.id)
                    && let Err(e) = p.host.start(found)
                {
                    p.problems.insert(found.id.clone(), e);
                }
            }
        }
        p
    }
}

fn uri_of(track: Option<&crate::models::Track>) -> Option<String> {
    track.map(|t| t.uri.clone())
}

fn describe(permissions: &[String]) -> String {
    let words: Vec<&str> = permissions
        .iter()
        .map(|p| match p.as_str() {
            "playback" => "control playback",
            "queue" => "add to the queue",
            other => other,
        })
        .collect();
    if words.is_empty() { "Shows notices only".to_owned() } else { format!("May {}", words.join(" and ")) }
}

impl GuiApp {
    /// (plugin id, command id, title) of every command the running plugins offer.
    pub(super) fn plugin_commands(&self) -> Vec<(String, String, String)> {
        self.plugins.host.commands().into_iter().map(|(id, name, command, title)| (id, command, format!("{name}: {title}"))).collect()
    }

    pub(super) fn run_plugin_command(&mut self, plugin: &str, command: &str) {
        self.plugins.host.send(plugin, &plugins::command_event(command));
    }

    /// Takes in what the plugins said and tells them what changed in the player.
    pub(super) fn pump_plugins(&mut self) {
        let mut player_requests = 0;
        for update in self.plugins.host.poll() {
            match update {
                Update::Log { plugin, text } => eprintln!("plugin {plugin}: {text}"),
                Update::Exited { plugin } => {
                    eprintln!("plugin {plugin}: the program ended");
                    self.plugins.problems.insert(plugin, "The program ended".into());
                }
                Update::Request { name, request: Request::Toast(text), .. } => {
                    self.app.apply(Msg::Notice(format!("{name}: {text}")));
                }
                Update::Request { name, request, .. } => {
                    player_requests += 1;
                    if player_requests > REQUESTS_PER_FRAME {
                        eprintln!("plugin {name}: too many requests, dropped");
                        continue;
                    }
                    self.plugin_request(request);
                }
            }
        }

        let track = self.app.current_track().cloned();
        let playing = self.app.is_playing();
        let uri = track.as_ref().map(|t| t.uri.clone());
        if uri != self.plugins.told.0 {
            self.plugins.host.broadcast(&plugins::track_event(track.as_ref()));
            self.plugins.told.0 = uri;
        }
        if playing != self.plugins.told.1 {
            self.plugins.host.broadcast(&plugins::playback_event(playing, self.app.volume()));
            self.plugins.told.1 = playing;
        }
        if self.plugins.host.any_running() {
            self.tell_plugins_more(uri_of(self.app.current_track()), playing);
        }
    }

    /// The events for volume, seeking and the queue.
    fn tell_plugins_more(&mut self, uri: Option<String>, playing: bool) {
        let volume = self.app.volume();
        if volume != self.plugins.told_volume {
            if let Some(percent) = volume {
                self.plugins.host.broadcast(&plugins::volume_event(percent));
            }
            self.plugins.told_volume = volume;
        }
        let queue: Vec<crate::models::Track> = self.app.queue.as_ref().map(|q| q.queue.iter().take(plugins::QUEUE_EVENT_TRACKS).cloned().collect()).unwrap_or_default();
        let queue_uris: Vec<String> = queue.iter().map(|t| t.uri.clone()).collect();
        if queue_uris != self.plugins.told_queue {
            self.plugins.host.broadcast(&plugins::queue_event(&queue));
            self.plugins.told_queue = queue_uris;
        }
        // A seek is a position far from where playing on from the last look would be.
        let position = self.app.progress_ms();
        let now = Instant::now();
        if let Some(uri) = uri {
            if let Some((seen_uri, seen_at_ms, seen_at, was_playing)) = &self.plugins.seen
                && *seen_uri == uri
            {
                let expected = seen_at_ms + if *was_playing { seen_at.elapsed().as_millis() as u64 } else { 0 };
                if plugins::is_seek(expected, position) {
                    self.plugins.host.broadcast(&plugins::seek_event(position));
                }
            }
            self.plugins.seen = Some((uri, position, now, playing));
        } else {
            self.plugins.seen = None;
        }
    }

    fn plugin_request(&mut self, request: Request) {
        let mut actions = Vec::new();
        match request {
            Request::Toast(_) => {}
            Request::Play => {
                if !self.app.is_playing() {
                    actions.extend(self.app.toggle_play());
                }
            }
            Request::Pause => {
                if self.app.is_playing() {
                    actions.extend(self.app.toggle_play());
                }
            }
            Request::Next => actions.push(Action::Next),
            Request::Previous => actions.push(Action::Previous),
            Request::Volume(percent) => actions.extend(self.app.set_volume_to(percent)),
            Request::Queue(uri) => actions.push(Action::AddToQueue(uri)),
        }
        self.run(actions);
    }

    /// Starts a plugin and tells it what plays now.
    fn start_plugin(&mut self, id: &str) {
        let Some(found) = self.plugins.list.iter().find(|f| f.id == id).cloned() else { return };
        self.plugins.problems.remove(id);
        match self.plugins.host.start(&found) {
            Ok(()) => {
                let track = self.app.current_track().cloned();
                self.plugins.host.send(id, &plugins::track_event(track.as_ref()));
                self.plugins.host.send(id, &plugins::playback_event(self.app.is_playing(), self.app.volume()));
                if let Some(percent) = self.app.volume() {
                    self.plugins.host.send(id, &plugins::volume_event(percent));
                }
            }
            Err(e) => {
                self.plugins.problems.insert(id.to_owned(), e);
            }
        }
    }

    fn set_plugin_enabled(&mut self, id: &str, on: bool) {
        if on {
            if !self.plugins.enabled.iter().any(|e| e == id) {
                self.plugins.enabled.push(id.to_owned());
            }
            self.start_plugin(id);
        } else {
            self.plugins.enabled.retain(|e| e != id);
            self.plugins.host.stop(id, false);
            self.plugins.problems.remove(id);
        }
        if !cfg!(test)
            && let Some(config) = crate::equalizer::config_dir()
        {
            plugins::save_enabled(&config, &self.plugins.enabled);
        }
    }

    /// The "Plugins" part of the settings.
    pub(super) fn draw_plugin_settings(&mut self, ui: &mut egui::Ui) {
        ui.label(rich("Plugins", 15.0, ui.visuals().strong_text_color()));
        ui.add_space(2.0);
        let dir = plugins::plugins_dir();
        let mut toggle: Option<(String, bool)> = None;
        if self.plugins.list.is_empty() {
            let place = dir.as_ref().map_or("the plugins folder".to_owned(), |d| d.display().to_string());
            ui.label(rich(format!("No plugins yet. A plugin is a folder with a plugin.json in {place}"), 12.0, Color32::GRAY));
        }
        for found in &self.plugins.list {
            let mut on = self.plugins.enabled.contains(&found.id);
            let running = self.plugins.host.is_running(&found.id);
            match &found.manifest {
                Ok(m) => {
                    let title = if m.version.is_empty() { m.name.clone() } else { format!("{} {}", m.name, m.version) };
                    if ui.checkbox(&mut on, title).changed() {
                        toggle = Some((found.id.clone(), on));
                    }
                    if !m.description.is_empty() {
                        ui.label(rich(&m.description, 12.0, Color32::GRAY));
                    }
                    ui.label(rich(describe(&m.permissions), 12.0, Color32::GRAY));
                    if on && running {
                        ui.label(rich("Running", 12.0, Color32::LIGHT_GREEN));
                    }
                }
                Err(e) => {
                    ui.label(rich(format!("{}: {e}", found.id), 12.0, Color32::LIGHT_RED));
                }
            }
            if let Some(problem) = self.plugins.problems.get(&found.id) {
                ui.label(rich(problem, 12.0, Color32::LIGHT_RED));
            }
            ui.add_space(4.0);
        }
        if !self.plugins.list.is_empty() {
            ui.label(rich("A plugin is a program that runs with your user rights. Switch on only plugins you trust.", 12.0, Color32::GRAY));
        }
        ui.horizontal(|ui| {
            if ui.button("Open plugins folder").clicked()
                && let Some(dir) = &dir
            {
                let _ = std::fs::create_dir_all(dir);
                let _ = std::process::Command::new("explorer").arg(dir).spawn();
            }
            if ui.button("Reload list").clicked()
                && let Some(dir) = &dir
            {
                self.plugins.list = plugins::discover(dir);
            }
        });
        if let Some((id, on)) = toggle {
            self.set_plugin_enabled(&id, on);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permissions_are_described_in_words() {
        assert_eq!(describe(&[]), "Shows notices only");
        assert_eq!(describe(&["playback".into()]), "May control playback");
        assert_eq!(describe(&["playback".into(), "queue".into()]), "May control playback and add to the queue");
    }
}
