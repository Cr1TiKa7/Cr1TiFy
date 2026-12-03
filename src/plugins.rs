//! Plugins: small programs that run next to the window and talk to it in lines of JSON.
//!
//! A plugin is a folder in `<config dir>/cr1tify/plugins/` with a `plugin.json`:
//!
//! ```json
//! {
//!   "name": "Now Playing File",
//!   "description": "Writes the playing song to a text file",
//!   "version": "1.0",
//!   "run": ["powershell", "-NoProfile", "-File", "plugin.ps1"],
//!   "permissions": ["playback"],
//!   "commands": [{ "id": "clear", "title": "Clear the file" }]
//! }
//! ```
//!
//! The window starts the program (in the folder of the plugin) when the plugin is switched on
//! in Settings, and stops it when it is switched off or the window closes. Plugins are off
//! until you switch them on: a plugin is a program that runs with your rights, so switch on
//! only those you trust. The `permissions` only limit what the window does when a plugin asks;
//! they are not a sandbox.
//!
//! **Window to plugin** (one JSON object per line on stdin):
//! `{"type":"hello","protocol":1,"version":"0.2.0"}` once, then
//! `{"type":"track","uri":..,"name":..,"artists":[..],"album":..,"duration_ms":..,"image":..}`
//! when the song changes (`null` fields when nothing plays),
//! `{"type":"playback","playing":true,"volume":50}` when play or pause changes,
//! `{"type":"volume","percent":50}` when the volume changes,
//! `{"type":"seek","position_ms":90000}` when the position jumps (the user seeked),
//! `{"type":"queue","tracks":[{"uri":..,"name":..,"artists":[..]}]}` (the next songs, at most 20)
//! when the queue changes,
//! `{"type":"command","id":"clear"}` when its command is picked in the command palette and
//! `{"type":"quit"}` before it is stopped.
//!
//! **Plugin to window** (one JSON object per line on stdout; stderr goes to the console):
//! `{"type":"toast","text":".."}` always; with the permission `playback`: `play`, `pause`,
//! `next`, `previous` and `{"type":"volume","percent":40}`; with `queue`:
//! `{"type":"queue","uri":"spotify:track:.."}`.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const PROTOCOL: u32 = 1;
const KNOWN_PERMISSIONS: [&str; 2] = ["playback", "queue"];
/// How many lines of all plugins wait for the window before the plugins have to wait.
const BACKLOG: usize = 256;
const TOAST_CHARS: usize = 200;

#[derive(Debug, Clone, Deserialize)]
pub struct CommandDecl {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Manifest {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub version: String,
    /// The program and its arguments, started in the folder of the plugin.
    pub run: Vec<String>,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub commands: Vec<CommandDecl>,
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Manifest, String> {
        let m: Manifest = serde_json::from_str(text).map_err(|e| format!("plugin.json: {e}"))?;
        if m.name.trim().is_empty() {
            return Err("plugin.json: the name is empty".into());
        }
        if m.run.first().is_none_or(|p| p.trim().is_empty()) {
            return Err("plugin.json: `run` needs a program".into());
        }
        if let Some(p) = m.permissions.iter().find(|p| !KNOWN_PERMISSIONS.contains(&p.as_str())) {
            return Err(format!("plugin.json: unknown permission `{p}`"));
        }
        if let Some(c) = m.commands.iter().find(|c| c.id.trim().is_empty() || c.title.trim().is_empty()) {
            return Err(format!("plugin.json: a command needs an id and a title (`{}`)", c.id));
        }
        Ok(m)
    }

    pub fn allows(&self, permission: &str) -> bool {
        self.permissions.iter().any(|p| p == permission)
    }
}

/// A plugin folder, found or broken.
#[derive(Debug, Clone)]
pub struct Found {
    /// The name of the folder, which is what Settings remembers.
    pub id: String,
    pub dir: PathBuf,
    pub manifest: Result<Manifest, String>,
}

/// The folder of the plugins: `<config dir>/cr1tify/plugins`.
pub fn plugins_dir() -> Option<PathBuf> {
    crate::equalizer::config_dir().map(|d| d.join("plugins"))
}

/// Every sub folder of `dir` that has a `plugin.json`, sorted by name.
pub fn discover(dir: &Path) -> Vec<Found> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut found: Vec<Found> = entries
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_dir())
        .filter_map(|e| {
            let path = e.path();
            let text = std::fs::read_to_string(path.join("plugin.json")).ok()?;
            Some(Found { id: e.file_name().to_string_lossy().into_owned(), dir: path, manifest: Manifest::parse(&text) })
        })
        .collect();
    found.sort_by_key(|f| f.id.to_lowercase());
    found
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Enabled {
    #[serde(default)]
    enabled: Vec<String>,
}

fn enabled_file(dir: &Path) -> PathBuf {
    dir.join("plugins.json")
}

/// The ids of the plugins switched on. `config` is the cr1tify config folder.
pub fn load_enabled(config: &Path) -> Vec<String> {
    std::fs::read(enabled_file(config)).ok().and_then(|b| serde_json::from_slice::<Enabled>(&b).ok()).unwrap_or_default().enabled
}

pub fn save_enabled(config: &Path, enabled: &[String]) {
    let _ = std::fs::create_dir_all(config);
    if let Ok(text) = serde_json::to_string_pretty(&Enabled { enabled: enabled.to_vec() }) {
        let _ = std::fs::write(enabled_file(config), text);
    }
}

/// What a plugin asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    Toast(String),
    Play,
    Pause,
    Next,
    Previous,
    Volume(u8),
    Queue(String),
}

/// Reads one line of a plugin. Fails with the reason when it is not understood or the plugin
/// has no permission for it.
pub fn parse_request(line: &str, manifest: &Manifest) -> Result<Request, String> {
    let v: Value = serde_json::from_str(line).map_err(|e| format!("not JSON: {e}"))?;
    let kind = v.get("type").and_then(Value::as_str).ok_or("no `type`")?;
    let need = |permission: &str| {
        if manifest.allows(permission) { Ok(()) } else { Err(format!("`{kind}` needs the permission `{permission}`")) }
    };
    match kind {
        "toast" => {
            let text = v.get("text").and_then(Value::as_str).ok_or("`toast` needs `text`")?;
            Ok(Request::Toast(text.chars().take(TOAST_CHARS).collect()))
        }
        "play" => need("playback").map(|()| Request::Play),
        "pause" => need("playback").map(|()| Request::Pause),
        "next" => need("playback").map(|()| Request::Next),
        "previous" => need("playback").map(|()| Request::Previous),
        "volume" => {
            need("playback")?;
            let percent = v.get("percent").and_then(Value::as_u64).ok_or("`volume` needs a number `percent`")?;
            Ok(Request::Volume(percent.min(100) as u8))
        }
        "queue" => {
            need("queue")?;
            let uri = v.get("uri").and_then(Value::as_str).ok_or("`queue` needs `uri`")?;
            if !(uri.starts_with("spotify:track:") || uri.starts_with("spotify:episode:")) {
                return Err("`queue` takes a track or episode URI".into());
            }
            Ok(Request::Queue(uri.to_owned()))
        }
        other => Err(format!("unknown type `{other}`")),
    }
}

/// The first event a plugin gets.
pub fn hello_event() -> Value {
    json!({ "type": "hello", "protocol": PROTOCOL, "version": env!("CARGO_PKG_VERSION") })
}

/// A message of the host to the window, from a plugin.
#[derive(Debug)]
pub enum Update {
    /// A request of the plugin with this id.
    Request { plugin: String, name: String, request: Request },
    /// Something for the console: a line on stderr or a line that was not understood.
    Log { plugin: String, text: String },
    /// The program ended on its own.
    Exited { plugin: String },
}

enum Line {
    Request(Request),
    Log(String),
    Exited,
}

struct Running {
    child: Child,
    out: Sender<String>,
    manifest: Manifest,
}

/// Starts, feeds and stops the plugin programs.
pub struct Host {
    running: HashMap<String, Running>,
    rx: Receiver<(String, u64, Line)>,
    tx: SyncSender<(String, u64, Line)>,
    /// Counts the starts, so that the last words of a stopped plugin are not taken for the
    /// ones of its successor.
    generation: HashMap<String, u64>,
}

impl Default for Host {
    fn default() -> Self {
        let (tx, rx) = mpsc::sync_channel(BACKLOG);
        Host { running: HashMap::new(), rx, tx, generation: HashMap::new() }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.stop_all();
    }
}

/// The program to start: a path with a folder part is taken from the plugin's folder, a plain
/// name (`python`, `powershell`) is looked up on the PATH.
fn program(dir: &Path, name: &str) -> PathBuf {
    if name.contains(['/', '\\']) || name.starts_with('.') { dir.join(name) } else { PathBuf::from(name) }
}

impl Host {
    pub fn is_running(&self, id: &str) -> bool {
        self.running.contains_key(id)
    }

    /// Starts the plugin and sends it the hello. Does nothing when it already runs.
    pub fn start(&mut self, plugin: &Found) -> Result<(), String> {
        if self.is_running(&plugin.id) {
            return Ok(());
        }
        let manifest = plugin.manifest.clone()?;
        let mut command = Command::new(program(&plugin.dir, &manifest.run[0]));
        command.args(&manifest.run[1..]).current_dir(&plugin.dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let mut child = command.spawn().map_err(|e| format!("cannot start `{}`: {e}", manifest.run[0]))?;
        let generation = self.generation.entry(plugin.id.clone()).and_modify(|g| *g += 1).or_insert(1);
        let generation = *generation;

        let (out, lines) = mpsc::channel::<String>();
        let mut stdin = child.stdin.take().expect("piped");
        std::thread::spawn(move || {
            for line in lines {
                if writeln!(stdin, "{line}").and_then(|()| stdin.flush()).is_err() {
                    break;
                }
            }
        });
        let stdout = child.stdout.take().expect("piped");
        let (id, tx, m) = (plugin.id.clone(), self.tx.clone(), manifest.clone());
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if line.trim().is_empty() {
                    continue;
                }
                let item = match parse_request(&line, &m) {
                    Ok(request) => Line::Request(request),
                    Err(e) => Line::Log(format!("ignored a line ({e}): {}", line.chars().take(120).collect::<String>())),
                };
                if tx.send((id.clone(), generation, item)).is_err() {
                    return;
                }
            }
            let _ = tx.send((id, generation, Line::Exited));
        });
        let stderr = child.stderr.take().expect("piped");
        let (id, tx) = (plugin.id.clone(), self.tx.clone());
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                if tx.send((id.clone(), generation, Line::Log(line))).is_err() {
                    return;
                }
            }
        });

        let _ = out.send(hello_event().to_string());
        self.running.insert(plugin.id.clone(), Running { child, out, manifest });
        Ok(())
    }

    /// Stops a plugin. It is told to quit first and killed after two seconds, or at once with
    /// `at_once` (when the window closes and nothing would be left to do it).
    pub fn stop(&mut self, id: &str, at_once: bool) {
        let Some(mut running) = self.running.remove(id) else { return };
        let _ = running.out.send(json!({ "type": "quit" }).to_string());
        drop(running.out);
        if at_once {
            let _ = running.child.kill();
            let _ = running.child.wait();
            return;
        }
        std::thread::spawn(move || {
            for _ in 0..20 {
                if matches!(running.child.try_wait(), Ok(Some(_))) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            let _ = running.child.kill();
            let _ = running.child.wait();
        });
    }

    pub fn stop_all(&mut self) {
        let ids: Vec<String> = self.running.keys().cloned().collect();
        for id in ids {
            self.stop(&id, true);
        }
    }

    /// Sends an event to one plugin.
    pub fn send(&self, id: &str, event: &Value) {
        if let Some(r) = self.running.get(id) {
            let _ = r.out.send(event.to_string());
        }
    }

    /// Sends an event to every running plugin.
    pub fn broadcast(&self, event: &Value) {
        let line = event.to_string();
        for r in self.running.values() {
            let _ = r.out.send(line.clone());
        }
    }

    /// What the plugins said since the last call. A plugin that ended is forgotten.
    pub fn poll(&mut self) -> Vec<Update> {
        let mut updates = Vec::new();
        while let Ok((id, generation, line)) = self.rx.try_recv() {
            if self.generation.get(&id) != Some(&generation) {
                continue;
            }
            match line {
                Line::Request(request) => {
                    // A plugin that was stopped may still have a request in the queue.
                    if let Some(r) = self.running.get(&id) {
                        updates.push(Update::Request { plugin: id, name: r.manifest.name.clone(), request });
                    }
                }
                Line::Log(text) => updates.push(Update::Log { plugin: id, text }),
                Line::Exited => {
                    if let Some(mut r) = self.running.remove(&id) {
                        let _ = r.child.wait();
                        updates.push(Update::Exited { plugin: id });
                    }
                }
            }
        }
        updates
    }

    /// The commands of the running plugins: (plugin id, plugin name, command id, title).
    /// Whether any plugin runs.
    pub fn any_running(&self) -> bool {
        !self.running.is_empty()
    }

    pub fn commands(&self) -> Vec<(String, String, String, String)> {
        let mut out: Vec<_> = self
            .running
            .iter()
            .flat_map(|(id, r)| r.manifest.commands.iter().map(move |c| (id.clone(), r.manifest.name.clone(), c.id.clone(), c.title.clone())))
            .collect();
        out.sort();
        out
    }
}

/// The `track` event for a song (or `None` when nothing plays).
pub fn track_event(track: Option<&crate::models::Track>) -> Value {
    match track {
        Some(t) => json!({
            "type": "track",
            "uri": t.uri,
            "name": t.name,
            "artists": t.artists.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(),
            "album": t.album.as_ref().map(|a| a.name.as_str()),
            "duration_ms": t.duration_ms,
            "image": t.album.as_ref().and_then(|a| a.images.first()).map(|i| i.url.as_str()),
        }),
        None => json!({ "type": "track", "uri": null, "name": null, "artists": [], "album": null, "duration_ms": 0, "image": null }),
    }
}

pub fn playback_event(playing: bool, volume: Option<u32>) -> Value {
    json!({ "type": "playback", "playing": playing, "volume": volume })
}

/// How many songs of the queue a `queue` event carries.
pub const QUEUE_EVENT_TRACKS: usize = 20;
/// How far the position may be from where it should be before it counts as a seek.
const SEEK_JUMP_MS: u64 = 2500;

pub fn volume_event(percent: u32) -> Value {
    json!({ "type": "volume", "percent": percent })
}

pub fn seek_event(position_ms: u64) -> Value {
    json!({ "type": "seek", "position_ms": position_ms })
}

/// The next songs of the queue.
pub fn queue_event(tracks: &[crate::models::Track]) -> Value {
    let tracks: Vec<Value> = tracks
        .iter()
        .take(QUEUE_EVENT_TRACKS)
        .map(|t| json!({ "uri": t.uri, "name": t.name, "artists": t.artists.iter().map(|a| a.name.as_str()).collect::<Vec<_>>() }))
        .collect();
    json!({ "type": "queue", "tracks": tracks })
}

/// Whether the position is somewhere other than where playing on from `expected_ms` leads.
pub fn is_seek(expected_ms: u64, actual_ms: u64) -> bool {
    expected_ms.abs_diff(actual_ms) > SEEK_JUMP_MS
}

pub fn command_event(id: &str) -> Value {
    json!({ "type": "command", "id": id })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(permissions: &[&str]) -> Manifest {
        Manifest {
            name: "t".into(),
            description: String::new(),
            version: String::new(),
            run: vec!["x".into()],
            permissions: permissions.iter().map(|s| (*s).to_owned()).collect(),
            commands: Vec::new(),
        }
    }

    #[test]
    fn a_manifest_needs_a_name_and_a_program() {
        let ok = Manifest::parse(r#"{"name":"A","run":["python","p.py"],"permissions":["playback"],"commands":[{"id":"x","title":"X"}]}"#).unwrap();
        assert_eq!(ok.run, ["python", "p.py"]);
        assert!(ok.allows("playback") && !ok.allows("queue"));
        assert!(Manifest::parse(r#"{"name":"","run":["a"]}"#).is_err());
        assert!(Manifest::parse(r#"{"name":"A","run":[]}"#).is_err());
        assert!(Manifest::parse(r#"{"name":"A"}"#).is_err());
        assert!(Manifest::parse(r#"{"name":"A","run":["a"],"permissions":["root"]}"#).unwrap_err().contains("root"));
        assert!(Manifest::parse(r#"{"name":"A","run":["a"],"commands":[{"id":"","title":"T"}]}"#).is_err());
        assert!(Manifest::parse("nope").is_err());
    }

    #[test]
    fn requests_respect_the_permissions() {
        let none = manifest(&[]);
        let all = manifest(&["playback", "queue"]);
        assert_eq!(parse_request(r#"{"type":"toast","text":"hi"}"#, &none), Ok(Request::Toast("hi".into())));
        assert!(parse_request(r#"{"type":"next"}"#, &none).unwrap_err().contains("playback"));
        assert_eq!(parse_request(r#"{"type":"next"}"#, &all), Ok(Request::Next));
        assert_eq!(parse_request(r#"{"type":"volume","percent":250}"#, &all), Ok(Request::Volume(100)));
        assert!(parse_request(r#"{"type":"volume"}"#, &all).is_err());
        assert_eq!(parse_request(r#"{"type":"queue","uri":"spotify:track:abc"}"#, &all), Ok(Request::Queue("spotify:track:abc".into())));
        assert!(parse_request(r#"{"type":"queue","uri":"https://evil"}"#, &all).is_err());
        assert!(parse_request(r#"{"type":"queue","uri":"spotify:track:a"}"#, &manifest(&["playback"])).is_err());
        assert!(parse_request(r#"{"type":"format c:"}"#, &all).unwrap_err().contains("unknown"));
        assert!(parse_request("garbage", &all).is_err());
        assert!(parse_request(r#"{"text":"x"}"#, &all).is_err());
    }

    #[test]
    fn a_long_toast_is_cut() {
        let long = "a".repeat(1000);
        let line = json!({ "type": "toast", "text": long }).to_string();
        let Ok(Request::Toast(text)) = parse_request(&line, &manifest(&[])) else { panic!("not a toast") };
        assert_eq!(text.chars().count(), TOAST_CHARS);
    }

    #[test]
    fn folders_with_a_plugin_json_are_found_and_the_enabled_ones_are_remembered() {
        let root = std::env::temp_dir().join(format!("cr1tify-plugins-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("plugins/b-good")).unwrap();
        std::fs::create_dir_all(root.join("plugins/a-broken")).unwrap();
        std::fs::create_dir_all(root.join("plugins/no-manifest")).unwrap();
        std::fs::write(root.join("plugins/b-good/plugin.json"), r#"{"name":"Good","run":["x"]}"#).unwrap();
        std::fs::write(root.join("plugins/a-broken/plugin.json"), "{").unwrap();
        std::fs::write(root.join("plugins/loose-file.txt"), "x").unwrap();
        let found = discover(&root.join("plugins"));
        let ids: Vec<&str> = found.iter().map(|f| f.id.as_str()).collect();
        assert_eq!(ids, ["a-broken", "b-good"]);
        assert!(found[0].manifest.is_err() && found[1].manifest.is_ok());

        assert!(load_enabled(&root).is_empty());
        save_enabled(&root, &["b-good".to_owned()]);
        assert_eq!(load_enabled(&root), ["b-good"]);
        std::fs::remove_dir_all(&root).unwrap();
        assert!(discover(&root).is_empty());
    }

    #[test]
    fn programs_with_a_folder_part_come_from_the_plugin_folder() {
        let dir = Path::new("C:/p");
        assert_eq!(program(dir, "python"), PathBuf::from("python"));
        assert_eq!(program(dir, "bin/run.exe"), dir.join("bin/run.exe"));
        assert_eq!(program(dir, "./run.exe"), dir.join("./run.exe"));
    }

    #[test]
    fn events_have_the_documented_shape() {
        assert_eq!(hello_event()["type"], "hello");
        assert_eq!(hello_event()["protocol"], PROTOCOL);
        assert_eq!(track_event(None)["uri"], Value::Null);
        assert_eq!(playback_event(true, Some(40)), json!({ "type": "playback", "playing": true, "volume": 40 }));
        assert_eq!(command_event("c"), json!({ "type": "command", "id": "c" }));
        assert_eq!(volume_event(30), json!({ "type": "volume", "percent": 30 }));
        assert_eq!(seek_event(1500), json!({ "type": "seek", "position_ms": 1500 }));
        assert_eq!(queue_event(&[]), json!({ "type": "queue", "tracks": [] }));
        assert!(!is_seek(10_000, 11_900) && is_seek(10_000, 30_000) && is_seek(30_000, 10_000));
    }

    /// A plugin that answers the hello with a toast and a refused request, then waits for the
    /// quit. Uses PowerShell, which every Windows has.
    #[cfg(windows)]
    #[test]
    fn a_running_plugin_talks_to_the_host() {
        let dir = std::env::temp_dir().join(format!("cr1tify-plugin-run-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("plugin.ps1"),
            r#"
$hello = [Console]::In.ReadLine()
[Console]::Out.WriteLine('{"type":"toast","text":"got ' + ($hello | ConvertFrom-Json).type + '"}')
[Console]::Out.WriteLine('{"type":"next"}')
[Console]::Error.WriteLine('debug line')
while ($true) { $l = [Console]::In.ReadLine(); if ($null -eq $l -or $l -like '*quit*') { break } }
"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("plugin.json"),
            r#"{"name":"Echo","run":["powershell","-NoProfile","-ExecutionPolicy","Bypass","-File","plugin.ps1"],"commands":[{"id":"c","title":"Do it"}]}"#,
        )
        .unwrap();
        let found = Found { id: "echo".into(), dir: dir.clone(), manifest: Manifest::parse(&std::fs::read_to_string(dir.join("plugin.json")).unwrap()) };

        let mut host = Host::default();
        host.start(&found).unwrap();
        assert!(host.is_running("echo"));
        assert_eq!(host.commands(), [("echo".to_owned(), "Echo".to_owned(), "c".to_owned(), "Do it".to_owned())]);

        let mut toast = None;
        let (mut refused, mut stderr) = (false, false);
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        while std::time::Instant::now() < deadline && !(toast.is_some() && refused && stderr) {
            for update in host.poll() {
                match update {
                    Update::Request { request: Request::Toast(t), .. } => toast = Some(t),
                    Update::Log { text, .. } if text.contains("needs the permission") => refused = true,
                    Update::Log { text, .. } if text == "debug line" => stderr = true,
                    _ => {}
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(toast.as_deref(), Some("got hello"));
        assert!(refused, "`next` without the permission is refused");
        assert!(stderr, "stderr reaches the log");

        host.stop("echo", true);
        assert!(!host.is_running("echo"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The example plugin of the repository writes the playing song into its file.
    #[cfg(windows)]
    #[test]
    fn the_example_plugin_writes_the_playing_song() {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/plugins/now-playing-file");
        let dir = std::env::temp_dir().join(format!("cr1tify-plugin-example-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["plugin.json", "plugin.ps1"] {
            std::fs::copy(source.join(name), dir.join(name)).unwrap();
        }
        let manifest = Manifest::parse(&std::fs::read_to_string(dir.join("plugin.json")).unwrap());
        assert!(manifest.is_ok(), "{manifest:?}");
        let found = Found { id: "now-playing-file".into(), dir: dir.clone(), manifest };

        let mut host = Host::default();
        host.start(&found).unwrap();
        let track = crate::models::Track {
            id: None,
            name: "Tr\u{e4}ume".into(),
            uri: "spotify:track:x".into(),
            duration_ms: 1000,
            explicit: false,
            artists: vec![crate::models::Artist { id: None, name: "A".into(), uri: String::new(), genres: Vec::new(), images: Vec::new() }],
            album: None,
            popularity: None,
        };
        host.send("now-playing-file", &track_event(Some(&track)));
        let file = dir.join("now-playing.txt");
        let wait = |want: &str| {
            let deadline = std::time::Instant::now() + Duration::from_secs(30);
            while std::time::Instant::now() < deadline {
                if std::fs::read_to_string(&file).is_ok_and(|t| t == want) {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            false
        };
        assert!(wait("A - Tr\u{e4}ume"), "{:?}", std::fs::read_to_string(&file));

        // The command clears the file and answers with a toast.
        host.send("now-playing-file", &command_event("clear"));
        assert!(wait(""));
        let mut toast = None;
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        while toast.is_none() && std::time::Instant::now() < deadline {
            for u in host.poll() {
                if let Update::Request { request: Request::Toast(t), .. } = u {
                    toast = Some(t);
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(toast.as_deref(), Some("now-playing.txt cleared"));
        host.stop("now-playing-file", true);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_program_is_reported() {
        let found = Found {
            id: "x".into(),
            dir: std::env::temp_dir(),
            manifest: Ok(Manifest { run: vec!["this-program-does-not-exist-12345".into()], ..manifest(&[]) }),
        };
        let mut host = Host::default();
        assert!(host.start(&found).unwrap_err().contains("cannot start"));
        assert!(!host.is_running("x"));
    }
}
