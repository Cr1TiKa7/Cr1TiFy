//! Pure state of the terminal UI. Keys go in, [`Action`]s come out, data comes
//! back as [`Msg`]. Nothing here touches the terminal or the network, so it is
//! easy to test.

use std::time::Instant;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::models::{
    PlayTarget, PlaybackState, Playlist, Queue, RepeatMode, Track, parse_spotify_id,
};

const SEEK_STEP_MS: u64 = 10_000;
const VOLUME_STEP: i16 = 5;
const PAGE_STEP: usize = 10;
/// How many liked tracks starting at the selection are handed to the player.
const LIKED_PLAY_BATCH: usize = 50;
/// Start loading the next page when the selection is this close to the end of the list.
const LOAD_AHEAD: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Playing,
    Playlists,
    Liked,
    Queue,
    Search,
}

impl Tab {
    pub const ALL: [Tab; 5] = [Tab::Playing, Tab::Playlists, Tab::Liked, Tab::Queue, Tab::Search];

    pub fn title(self) -> &'static str {
        match self {
            Tab::Playing => "Playing",
            Tab::Playlists => "Playlists",
            Tab::Liked => "Liked",
            Tab::Queue => "Queue",
            Tab::Search => "Search",
        }
    }

    pub fn index(self) -> usize {
        Tab::ALL.iter().position(|t| *t == self).unwrap_or(0)
    }
}

/// Something the runner has to do against the API.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Play(PlayTarget),
    Pause,
    Next,
    Previous,
    SetVolume(u8),
    Seek(u64),
    SetShuffle(bool),
    SetRepeat(RepeatMode),
    LoadPlaylists,
    /// Loads one page of a playlist, starting at the raw entry `offset`.
    LoadPlaylist { id: String, name: String, uri: String, offset: u32 },
    /// Loads one page of liked songs, starting at the raw entry `offset`.
    LoadLiked { offset: u32 },
    LoadQueue,
    Search(String),
    AddToQueue(String),
    Like(String),
    Unlike(String),
}

impl Action {
    /// Whether the playback state should be refreshed shortly after this action.
    pub fn changes_playback(&self) -> bool {
        matches!(
            self,
            Action::Play(_)
                | Action::Pause
                | Action::Next
                | Action::Previous
                | Action::SetVolume(_)
                | Action::Seek(_)
                | Action::SetShuffle(_)
                | Action::SetRepeat(_)
        )
    }
}

/// Everything that can reach the app.
#[derive(Debug)]
pub enum Msg {
    Key(KeyEvent),
    Playback(Option<PlaybackState>),
    Playlists(Vec<Playlist>),
    /// A page of a playlist. `offset` is the raw entry count after this page,
    /// `append` is true for pages after the first one.
    PlaylistTracks {
        name: String,
        uri: String,
        tracks: Vec<Track>,
        total: u32,
        offset: u32,
        append: bool,
    },
    /// A page of liked songs, same meaning of `offset` and `append`.
    Liked { tracks: Vec<Track>, total: u32, offset: u32, append: bool },
    Queue(Queue),
    SearchResults(Vec<Track>),
    Notice(String),
    Error(String),
}

#[derive(Debug, Clone)]
pub struct PlaylistView {
    pub name: String,
    pub uri: String,
    pub tracks: Vec<Track>,
    pub total: u32,
    /// Raw entries read so far (can exceed `tracks.len()` if entries are unavailable).
    pub offset: u32,
}

impl PlaylistView {
    pub fn id(&self) -> Option<String> {
        parse_spotify_id(&self.uri, "playlist")
    }
}

/// A message for the status line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub text: String,
    pub error: bool,
}

pub struct App {
    pub tab: Tab,
    pub playback: Option<PlaybackState>,
    playback_at: Instant,
    pub playlists: Vec<Playlist>,
    pub playlist_view: Option<PlaylistView>,
    pub liked: Vec<Track>,
    pub liked_total: u32,
    liked_offset: u32,
    /// A page request is in flight, so no second one is started.
    loading_more: bool,
    pub queue: Option<Queue>,
    pub search_input: String,
    pub search_editing: bool,
    pub search_results: Vec<Track>,
    pub selected: [usize; 5],
    /// Selection inside an opened playlist.
    pub view_selected: usize,
    pub status: Option<Status>,
    pub quit: bool,
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

impl App {
    pub fn new() -> Self {
        Self {
            tab: Tab::Playing,
            playback: None,
            playback_at: Instant::now(),
            playlists: Vec::new(),
            playlist_view: None,
            liked: Vec::new(),
            liked_total: 0,
            liked_offset: 0,
            loading_more: false,
            queue: None,
            search_input: String::new(),
            search_editing: false,
            search_results: Vec::new(),
            selected: [0; 5],
            view_selected: 0,
            status: None,
            quit: false,
        }
    }

    // ---- playback helpers ----

    pub fn is_playing(&self) -> bool {
        self.playback.as_ref().is_some_and(|p| p.is_playing)
    }

    pub fn current_track(&self) -> Option<&Track> {
        self.playback.as_ref().and_then(|p| p.item.as_ref())
    }

    /// Progress in ms, advanced locally since the last update while playing.
    pub fn progress_ms(&self) -> u64 {
        let Some(p) = &self.playback else { return 0 };
        let base = p.progress_ms.unwrap_or(0);
        let extra = if p.is_playing {
            self.playback_at.elapsed().as_millis() as u64
        } else {
            0
        };
        let total = base + extra;
        match &p.item {
            Some(t) if t.duration_ms > 0 => total.min(t.duration_ms),
            _ => total,
        }
    }

    pub fn volume(&self) -> Option<u32> {
        self.playback.as_ref()?.device.as_ref()?.volume_percent
    }

    fn set_progress(&mut self, ms: u64) {
        if let Some(p) = &mut self.playback {
            p.progress_ms = Some(ms);
            self.playback_at = Instant::now();
        }
    }

    // ---- selection helpers ----

    fn in_playlist_view(&self) -> bool {
        self.tab == Tab::Playlists && self.playlist_view.is_some()
    }

    fn list_len(&self) -> usize {
        match self.tab {
            Tab::Playing => 0,
            Tab::Playlists => match &self.playlist_view {
                Some(v) => v.tracks.len(),
                None => self.playlists.len(),
            },
            Tab::Liked => self.liked.len(),
            Tab::Queue => self.queue.as_ref().map_or(0, |q| q.queue.len()),
            Tab::Search => self.search_results.len(),
        }
    }

    /// Index of the highlighted row in the list of the current tab.
    pub fn selection(&self) -> usize {
        if self.in_playlist_view() {
            self.view_selected
        } else {
            self.selected[self.tab.index()]
        }
    }

    fn selection_mut(&mut self) -> &mut usize {
        if self.in_playlist_view() {
            &mut self.view_selected
        } else {
            &mut self.selected[self.tab.index()]
        }
    }

    fn move_selection(&mut self, delta: isize) {
        let len = self.list_len();
        let sel = self.selection_mut();
        if len == 0 {
            *sel = 0;
            return;
        }
        *sel = (*sel as isize + delta).clamp(0, len as isize - 1) as usize;
    }

    fn clamp_selections(&mut self) {
        for tab in Tab::ALL {
            let len = match tab {
                Tab::Playing => 0,
                Tab::Playlists => self.playlists.len(),
                Tab::Liked => self.liked.len(),
                Tab::Queue => self.queue.as_ref().map_or(0, |q| q.queue.len()),
                Tab::Search => self.search_results.len(),
            };
            let sel = &mut self.selected[tab.index()];
            *sel = (*sel).min(len.saturating_sub(1));
        }
        if let Some(v) = &self.playlist_view {
            self.view_selected = self.view_selected.min(v.tracks.len().saturating_sub(1));
        }
    }

    // ---- input ----

    fn switch_tab(&mut self, tab: Tab) -> Vec<Action> {
        self.tab = tab;
        match tab {
            Tab::Playlists if self.playlists.is_empty() => vec![Action::LoadPlaylists],
            Tab::Liked if self.liked.is_empty() => vec![Action::LoadLiked { offset: 0 }],
            Tab::Queue => vec![Action::LoadQueue],
            _ => Vec::new(),
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> Vec<Action> {
        if self.search_editing {
            return self.handle_search_key(key);
        }
        self.status = None;
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.quit = true;
            return Vec::new();
        }
        match key.code {
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Char(c @ '1'..='5') => {
                let tab = Tab::ALL[c as usize - '1' as usize];
                return self.switch_tab(tab);
            }
            KeyCode::Tab => {
                let next = Tab::ALL[(self.tab.index() + 1) % Tab::ALL.len()];
                return self.switch_tab(next);
            }
            KeyCode::BackTab => {
                let prev = Tab::ALL[(self.tab.index() + Tab::ALL.len() - 1) % Tab::ALL.len()];
                return self.switch_tab(prev);
            }
            KeyCode::Char('/') => {
                self.tab = Tab::Search;
                self.search_editing = true;
            }
            KeyCode::Up | KeyCode::Char('k') => return self.move_and_load(-1),
            KeyCode::Down | KeyCode::Char('j') => return self.move_and_load(1),
            KeyCode::PageUp => return self.move_and_load(-(PAGE_STEP as isize)),
            KeyCode::PageDown => return self.move_and_load(PAGE_STEP as isize),
            KeyCode::Home => return self.move_and_load(isize::MIN / 2),
            KeyCode::End => return self.move_and_load(isize::MAX / 2),
            KeyCode::Char('a') => return self.with_target(|t| Action::AddToQueue(t.uri.clone())),
            KeyCode::Char('f') => return self.with_target(|t| Action::Like(t.uri.clone())),
            KeyCode::Char('u') => return self.unlike_target(),
            KeyCode::Enter => return self.activate(),
            KeyCode::Esc | KeyCode::Backspace => {
                if self.in_playlist_view() {
                    self.playlist_view = None;
                }
            }
            KeyCode::Char(' ') => return self.toggle_play(),
            KeyCode::Char('n') => return vec![Action::Next],
            KeyCode::Char('p') => return vec![Action::Previous],
            KeyCode::Char('+') | KeyCode::Char('=') => return self.change_volume(VOLUME_STEP),
            KeyCode::Char('-') => return self.change_volume(-VOLUME_STEP),
            KeyCode::Right | KeyCode::Char('l') => return self.seek_by(SEEK_STEP_MS as i64),
            KeyCode::Left | KeyCode::Char('h') => return self.seek_by(-(SEEK_STEP_MS as i64)),
            KeyCode::Char('s') => return self.toggle_shuffle(),
            KeyCode::Char('r') => return self.cycle_repeat(),
            _ => {}
        }
        Vec::new()
    }

    /// Moves the selection and starts loading the next page when it gets close to the end.
    fn move_and_load(&mut self, delta: isize) -> Vec<Action> {
        self.move_selection(delta);
        if self.loading_more {
            return Vec::new();
        }
        let sel = self.selection();
        let near_end = |len: usize| sel + LOAD_AHEAD >= len;
        let action = match (self.tab, &self.playlist_view) {
            (Tab::Liked, _) if self.liked_offset < self.liked_total && near_end(self.liked.len()) => {
                Some(Action::LoadLiked { offset: self.liked_offset })
            }
            (Tab::Playlists, Some(v)) if v.offset < v.total && near_end(v.tracks.len()) => {
                v.id().map(|id| Action::LoadPlaylist {
                    id,
                    name: v.name.clone(),
                    uri: v.uri.clone(),
                    offset: v.offset,
                })
            }
            _ => None,
        };
        match action {
            Some(a) => {
                self.loading_more = true;
                vec![a]
            }
            None => Vec::new(),
        }
    }

    /// The track a key like `a` or `f` refers to: the playing track on the Playing tab,
    /// otherwise the highlighted row.
    fn target_track(&self) -> Option<Track> {
        let sel = self.selection();
        let track = match self.tab {
            Tab::Playing => self.current_track(),
            Tab::Playlists => self.playlist_view.as_ref()?.tracks.get(sel),
            Tab::Liked => self.liked.get(sel),
            Tab::Queue => self.queue.as_ref()?.queue.get(sel),
            Tab::Search => self.search_results.get(sel),
        }?;
        (track.uri.starts_with("spotify:track:")).then(|| track.clone())
    }

    fn with_target(&mut self, make: impl Fn(&Track) -> Action) -> Vec<Action> {
        match self.target_track() {
            Some(t) => vec![make(&t)],
            None => {
                self.status = Some(Status { text: "No track selected".into(), error: true });
                Vec::new()
            }
        }
    }

    fn unlike_target(&mut self) -> Vec<Action> {
        let actions = self.with_target(|t| Action::Unlike(t.uri.clone()));
        // On the Liked tab the row disappears right away.
        if self.tab == Tab::Liked && !actions.is_empty() {
            let sel = self.selection();
            if sel < self.liked.len() {
                self.liked.remove(sel);
                self.liked_total = self.liked_total.saturating_sub(1);
                self.liked_offset = self.liked_offset.saturating_sub(1);
                self.clamp_selections();
            }
        }
        actions
    }

    fn handle_search_key(&mut self, key: KeyEvent) -> Vec<Action> {
        match key.code {
            KeyCode::Esc => self.search_editing = false,
            KeyCode::Enter => {
                self.search_editing = false;
                let query = self.search_input.trim().to_owned();
                if !query.is_empty() {
                    return vec![Action::Search(query)];
                }
            }
            KeyCode::Backspace => {
                self.search_input.pop();
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.search_input.push(c);
            }
            _ => {}
        }
        Vec::new()
    }

    fn activate(&mut self) -> Vec<Action> {
        let sel = self.selection();
        match self.tab {
            Tab::Playlists => match &self.playlist_view {
                Some(view) => match view.tracks.get(sel) {
                    Some(t) if !t.uri.is_empty() => vec![Action::Play(PlayTarget::ContextAt {
                        context_uri: view.uri.clone(),
                        track_uri: t.uri.clone(),
                    })],
                    _ => Vec::new(),
                },
                None => match self.playlists.get(sel).and_then(|p| Some((p.id.clone()?, p))) {
                    Some((id, p)) => vec![Action::LoadPlaylist {
                        id,
                        name: p.name.clone(),
                        uri: p.uri.clone(),
                        offset: 0,
                    }],
                    None => Vec::new(),
                },
            },
            Tab::Liked => {
                let uris: Vec<String> = self
                    .liked
                    .iter()
                    .skip(sel)
                    .take(LIKED_PLAY_BATCH)
                    .filter(|t| !t.uri.is_empty())
                    .map(|t| t.uri.clone())
                    .collect();
                if uris.is_empty() {
                    Vec::new()
                } else {
                    vec![Action::Play(PlayTarget::Uris(uris))]
                }
            }
            Tab::Search => match self.search_results.get(sel) {
                Some(t) if !t.uri.is_empty() => {
                    vec![Action::Play(PlayTarget::Uris(vec![t.uri.clone()]))]
                }
                _ => Vec::new(),
            },
            Tab::Playing | Tab::Queue => Vec::new(),
        }
    }

    fn toggle_play(&mut self) -> Vec<Action> {
        if self.is_playing() {
            if let Some(p) = &mut self.playback {
                p.is_playing = false;
            }
            let progress = self.progress_ms();
            self.set_progress(progress);
            vec![Action::Pause]
        } else {
            if let Some(p) = &mut self.playback {
                p.is_playing = true;
            }
            self.playback_at = Instant::now();
            vec![Action::Play(PlayTarget::Resume)]
        }
    }

    fn change_volume(&mut self, delta: i16) -> Vec<Action> {
        let Some(current) = self.volume() else {
            self.status = Some(Status {
                text: "No active device with volume control".into(),
                error: true,
            });
            return Vec::new();
        };
        let new = (current as i16 + delta).clamp(0, 100) as u8;
        if let Some(d) = self.playback.as_mut().and_then(|p| p.device.as_mut()) {
            d.volume_percent = Some(new as u32);
        }
        vec![Action::SetVolume(new)]
    }

    fn seek_by(&mut self, delta_ms: i64) -> Vec<Action> {
        let Some(track) = self.current_track() else {
            return Vec::new();
        };
        let duration = track.duration_ms;
        let target = (self.progress_ms() as i64 + delta_ms).max(0) as u64;
        let target = if duration > 0 { target.min(duration.saturating_sub(1000)) } else { target };
        self.set_progress(target);
        vec![Action::Seek(target)]
    }

    fn toggle_shuffle(&mut self) -> Vec<Action> {
        let Some(p) = &mut self.playback else {
            return Vec::new();
        };
        let new = !p.shuffle_state.unwrap_or(false);
        p.shuffle_state = Some(new);
        vec![Action::SetShuffle(new)]
    }

    fn cycle_repeat(&mut self) -> Vec<Action> {
        let Some(p) = &mut self.playback else {
            return Vec::new();
        };
        let next = match p.repeat_state.as_deref() {
            Some("off") | None => RepeatMode::Context,
            Some("context") => RepeatMode::Track,
            _ => RepeatMode::Off,
        };
        p.repeat_state = Some(next.as_str().to_owned());
        vec![Action::SetRepeat(next)]
    }

    // ---- data coming back ----

    /// Applies a message. Keys are handled by [`App::handle_key`] instead.
    pub fn apply(&mut self, msg: Msg) {
        match msg {
            Msg::Key(_) => {}
            Msg::Playback(state) => {
                self.playback = state;
                self.playback_at = Instant::now();
            }
            Msg::Playlists(list) => self.playlists = list,
            Msg::PlaylistTracks { name, uri, tracks, total, offset, append } => {
                self.loading_more = false;
                match &mut self.playlist_view {
                    // A later page of the playlist that is still open.
                    Some(v) if append && v.uri == uri => {
                        v.tracks.extend(tracks);
                        v.total = total;
                        v.offset = offset;
                    }
                    // A late page of a playlist the user already left.
                    _ if append => {}
                    _ => {
                        self.playlist_view = Some(PlaylistView { name, uri, tracks, total, offset });
                        self.view_selected = 0;
                    }
                }
            }
            Msg::Liked { tracks, total, offset, append } => {
                self.loading_more = false;
                if append {
                    self.liked.extend(tracks);
                } else {
                    self.liked = tracks;
                }
                self.liked_total = total;
                self.liked_offset = offset;
            }
            Msg::Queue(q) => self.queue = Some(q),
            Msg::SearchResults(tracks) => {
                self.search_results = tracks;
                self.selected[Tab::Search.index()] = 0;
            }
            Msg::Notice(text) => self.status = Some(Status { text, error: false }),
            Msg::Error(text) => {
                self.loading_more = false;
                self.status = Some(Status { text, error: true });
            }
        }
        self.clamp_selections();
    }
}

#[cfg(test)]
pub mod tests_support {
    use crate::models::{Device, PlaybackState, Track};

    pub fn track(n: &str) -> Track {
        Track {
            id: Some(n.into()),
            name: n.into(),
            uri: format!("spotify:track:{n}"),
            duration_ms: 200_000,
            explicit: false,
            artists: Vec::new(),
            album: None,
        }
    }

    pub fn playing_state() -> PlaybackState {
        PlaybackState {
            is_playing: true,
            progress_ms: Some(60_000),
            item: Some(track("a")),
            device: Some(Device {
                id: Some("d".into()),
                name: "PC".into(),
                kind: "Computer".into(),
                is_active: true,
                volume_percent: Some(50),
            }),
            shuffle_state: Some(false),
            repeat_state: Some("off".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::tests_support::{playing_state, track};
    use super::*;
    use ratatui::crossterm::event::KeyEvent;

    fn key(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
    }

    fn code(c: KeyCode) -> KeyEvent {
        KeyEvent::new(c, KeyModifiers::NONE)
    }

    fn liked(tracks: Vec<Track>, total: u32) -> Msg {
        let offset = tracks.len() as u32;
        Msg::Liked { tracks, total, offset, append: false }
    }

    fn many(prefix: &str, n: usize) -> Vec<Track> {
        (0..n).map(|i| track(&format!("{prefix}{i}"))).collect()
    }

    fn playlist(id: &str) -> Playlist {
        Playlist {
            id: Some(id.into()),
            name: format!("PL {id}"),
            uri: format!("spotify:playlist:{id}"),
            description: None,
            owner: None,
            tracks: None,
        }
    }

    #[test]
    fn number_keys_switch_tabs_and_request_data() {
        let mut app = App::new();
        assert_eq!(app.handle_key(key('2')), vec![Action::LoadPlaylists]);
        assert_eq!(app.tab, Tab::Playlists);
        assert_eq!(app.handle_key(key('3')), vec![Action::LoadLiked { offset: 0 }]);
        assert_eq!(app.handle_key(key('4')), vec![Action::LoadQueue]);
        assert_eq!(app.handle_key(key('1')), vec![]);
        // Already loaded lists are not fetched again.
        app.apply(Msg::Playlists(vec![playlist("x")]));
        assert_eq!(app.handle_key(key('2')), vec![]);
    }

    #[test]
    fn tab_key_cycles_both_ways() {
        let mut app = App::new();
        app.handle_key(code(KeyCode::BackTab));
        assert_eq!(app.tab, Tab::Search);
        app.handle_key(code(KeyCode::Tab));
        assert_eq!(app.tab, Tab::Playing);
    }

    #[test]
    fn q_and_ctrl_c_quit() {
        let mut app = App::new();
        app.handle_key(key('q'));
        assert!(app.quit);
        let mut app = App::new();
        app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
        assert!(app.quit);
    }

    #[test]
    fn space_toggles_playback_optimistically() {
        let mut app = App::new();
        app.apply(Msg::Playback(Some(playing_state())));
        assert_eq!(app.handle_key(key(' ')), vec![Action::Pause]);
        assert!(!app.is_playing());
        assert_eq!(app.handle_key(key(' ')), vec![Action::Play(PlayTarget::Resume)]);
        assert!(app.is_playing());
    }

    #[test]
    fn volume_is_clamped_and_needs_a_device() {
        let mut app = App::new();
        assert!(app.handle_key(key('+')).is_empty());
        assert!(app.status.is_some());

        let mut state = playing_state();
        state.device.as_mut().unwrap().volume_percent = Some(98);
        app.apply(Msg::Playback(Some(state)));
        assert_eq!(app.handle_key(key('+')), vec![Action::SetVolume(100)]);
        assert_eq!(app.volume(), Some(100));
        assert_eq!(app.handle_key(key('-')), vec![Action::SetVolume(95)]);
    }

    #[test]
    fn seek_moves_by_ten_seconds_and_stays_in_the_track() {
        let mut app = App::new();
        let mut state = playing_state();
        state.is_playing = false; // no local progress drift in the test
        app.apply(Msg::Playback(Some(state)));
        assert_eq!(app.handle_key(code(KeyCode::Right)), vec![Action::Seek(70_000)]);
        assert_eq!(app.handle_key(code(KeyCode::Left)), vec![Action::Seek(60_000)]);
        for _ in 0..30 {
            app.handle_key(code(KeyCode::Left));
        }
        assert_eq!(app.progress_ms(), 0);
        for _ in 0..30 {
            app.handle_key(code(KeyCode::Right));
        }
        assert_eq!(app.progress_ms(), 199_000);
    }

    #[test]
    fn shuffle_and_repeat_cycle() {
        let mut app = App::new();
        assert!(app.handle_key(key('s')).is_empty()); // nothing playing
        app.apply(Msg::Playback(Some(playing_state())));
        assert_eq!(app.handle_key(key('s')), vec![Action::SetShuffle(true)]);
        assert_eq!(app.handle_key(key('s')), vec![Action::SetShuffle(false)]);
        assert_eq!(app.handle_key(key('r')), vec![Action::SetRepeat(RepeatMode::Context)]);
        assert_eq!(app.handle_key(key('r')), vec![Action::SetRepeat(RepeatMode::Track)]);
        assert_eq!(app.handle_key(key('r')), vec![Action::SetRepeat(RepeatMode::Off)]);
    }

    #[test]
    fn selection_moves_within_bounds() {
        let mut app = App::new();
        app.apply(liked(vec![track("a"), track("b"), track("c")], 3));
        app.handle_key(key('3'));
        app.handle_key(key('k'));
        assert_eq!(app.selection(), 0);
        app.handle_key(key('j'));
        app.handle_key(key('j'));
        app.handle_key(key('j'));
        assert_eq!(app.selection(), 2);
        app.handle_key(code(KeyCode::Home));
        assert_eq!(app.selection(), 0);
        app.handle_key(code(KeyCode::End));
        assert_eq!(app.selection(), 2);
    }

    #[test]
    fn enter_on_liked_plays_from_the_selection() {
        let mut app = App::new();
        app.apply(liked(vec![track("a"), track("b"), track("c")], 3));
        app.handle_key(key('3'));
        app.handle_key(key('j'));
        assert_eq!(
            app.handle_key(code(KeyCode::Enter)),
            vec![Action::Play(PlayTarget::Uris(vec![
                "spotify:track:b".into(),
                "spotify:track:c".into()
            ]))]
        );
    }

    #[test]
    fn playlist_drill_down_and_back() {
        let mut app = App::new();
        app.apply(Msg::Playlists(vec![playlist("p1"), playlist("p2")]));
        app.handle_key(key('2'));
        app.handle_key(key('j'));
        assert_eq!(
            app.handle_key(code(KeyCode::Enter)),
            vec![Action::LoadPlaylist { id: "p2".into(), name: "PL p2".into(), uri: "spotify:playlist:p2".into(), offset: 0 }]
        );
        app.apply(Msg::PlaylistTracks {
            name: "PL p2".into(),
            uri: "spotify:playlist:p2".into(),
            tracks: vec![track("a"), track("b")],
            total: 2,
            offset: 2,
            append: false,
        });
        app.handle_key(key('j'));
        assert_eq!(
            app.handle_key(code(KeyCode::Enter)),
            vec![Action::Play(PlayTarget::ContextAt {
                context_uri: "spotify:playlist:p2".into(),
                track_uri: "spotify:track:b".into(),
            })]
        );
        app.handle_key(code(KeyCode::Esc));
        assert!(app.playlist_view.is_none());
        // The list selection from before is kept.
        assert_eq!(app.selection(), 1);
    }

    #[test]
    fn search_input_flow() {
        let mut app = App::new();
        app.handle_key(key('/'));
        assert!(app.search_editing);
        assert_eq!(app.tab, Tab::Search);
        // Keys like q and space are text while editing.
        for c in "daft q".chars() {
            assert!(app.handle_key(key(c)).is_empty());
        }
        assert!(!app.quit);
        app.handle_key(code(KeyCode::Backspace));
        assert_eq!(app.search_input, "daft ");
        assert_eq!(app.handle_key(code(KeyCode::Enter)), vec![Action::Search("daft".into())]);
        assert!(!app.search_editing);

        app.apply(Msg::SearchResults(vec![track("a")]));
        assert_eq!(
            app.handle_key(code(KeyCode::Enter)),
            vec![Action::Play(PlayTarget::Uris(vec!["spotify:track:a".into()]))]
        );
    }

    #[test]
    fn empty_search_does_nothing_and_esc_cancels() {
        let mut app = App::new();
        app.handle_key(key('/'));
        assert!(app.handle_key(code(KeyCode::Enter)).is_empty());
        app.handle_key(key('/'));
        app.handle_key(code(KeyCode::Esc));
        assert!(!app.search_editing);
    }

    #[test]
    fn data_shrinking_clamps_the_selection() {
        let mut app = App::new();
        app.apply(liked(vec![track("a"), track("b"), track("c")], 3));
        app.handle_key(key('3'));
        app.handle_key(code(KeyCode::End));
        app.apply(liked(vec![track("a")], 1));
        assert_eq!(app.selection(), 0);
    }

    #[test]
    fn errors_show_up_in_the_status_and_clear_on_next_key() {
        let mut app = App::new();
        app.apply(Msg::Error("boom".into()));
        assert_eq!(app.status, Some(Status { text: "boom".into(), error: true }));
        app.handle_key(key('1'));
        assert!(app.status.is_none());
    }

    #[test]
    fn scrolling_near_the_end_loads_the_next_liked_page_once() {
        let mut app = App::new();
        app.apply(Msg::Liked { tracks: many("t", 50), total: 120, offset: 50, append: false });
        app.handle_key(key('3'));
        // Far from the end: nothing to load.
        assert!(app.handle_key(key('j')).is_empty());
        // Jump to the end: one request for the next page.
        assert_eq!(app.handle_key(code(KeyCode::End)), vec![Action::LoadLiked { offset: 50 }]);
        // While it is in flight no second request is made.
        assert!(app.handle_key(code(KeyCode::End)).is_empty());
        app.apply(Msg::Liked { tracks: many("u", 50), total: 120, offset: 100, append: true });
        assert_eq!(app.liked.len(), 100);
        assert_eq!(app.handle_key(code(KeyCode::End)), vec![Action::LoadLiked { offset: 100 }]);
        app.apply(Msg::Liked { tracks: many("v", 20), total: 120, offset: 120, append: true });
        assert_eq!(app.liked.len(), 120);
        // Everything is loaded now.
        assert!(app.handle_key(code(KeyCode::End)).is_empty());
    }

    #[test]
    fn a_failed_page_load_can_be_retried() {
        let mut app = App::new();
        app.apply(Msg::Liked { tracks: many("t", 50), total: 120, offset: 50, append: false });
        app.handle_key(key('3'));
        assert!(!app.handle_key(code(KeyCode::End)).is_empty());
        app.apply(Msg::Error("rate limited".into()));
        assert!(!app.handle_key(code(KeyCode::End)).is_empty());
    }

    #[test]
    fn playlist_pages_append_and_late_pages_are_dropped() {
        let mut app = App::new();
        let page = |uri: &str, tracks, offset, append| Msg::PlaylistTracks {
            name: "P".into(),
            uri: uri.into(),
            tracks,
            total: 80,
            offset,
            append,
        };
        app.handle_key(key('2'));
        app.apply(page("spotify:playlist:p1", many("a", 50), 50, false));
        assert_eq!(
            app.handle_key(code(KeyCode::End)),
            vec![Action::LoadPlaylist {
                id: "p1".into(),
                name: "P".into(),
                uri: "spotify:playlist:p1".into(),
                offset: 50
            }]
        );
        app.apply(page("spotify:playlist:p1", many("b", 30), 80, true));
        assert_eq!(app.playlist_view.as_ref().unwrap().tracks.len(), 80);
        // A page for a playlist that was left in the meantime is ignored.
        app.handle_key(code(KeyCode::Esc));
        app.apply(page("spotify:playlist:p1", many("c", 10), 90, true));
        assert!(app.playlist_view.is_none());
    }

    #[test]
    fn a_q_f_u_act_on_the_highlighted_track() {
        let mut app = App::new();
        app.apply(liked(vec![track("a"), track("b")], 2));
        app.handle_key(key('3'));
        app.handle_key(key('j'));
        assert_eq!(app.handle_key(key('a')), vec![Action::AddToQueue("spotify:track:b".into())]);
        assert_eq!(app.handle_key(key('f')), vec![Action::Like("spotify:track:b".into())]);
        // Unliking on the Liked tab removes the row right away.
        assert_eq!(app.handle_key(key('u')), vec![Action::Unlike("spotify:track:b".into())]);
        assert_eq!(app.liked.len(), 1);
        assert_eq!(app.liked_total, 1);
        assert_eq!(app.selection(), 0);
    }

    #[test]
    fn on_the_playing_tab_keys_act_on_the_current_track() {
        let mut app = App::new();
        assert!(app.handle_key(key('f')).is_empty());
        assert!(app.status.as_ref().is_some_and(|s| s.error));
        app.apply(Msg::Playback(Some(playing_state())));
        assert_eq!(app.handle_key(key('f')), vec![Action::Like("spotify:track:a".into())]);
    }

    #[test]
    fn notices_are_not_errors() {
        let mut app = App::new();
        app.apply(Msg::Notice("done".into()));
        assert_eq!(app.status, Some(Status { text: "done".into(), error: false }));
    }
}
