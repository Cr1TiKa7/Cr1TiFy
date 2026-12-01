//! Pure state of the terminal UI. Keys go in, [`Action`]s come out, data comes
//! back as [`Msg`]. Nothing here touches the terminal or the network, so it is
//! easy to test.

use std::time::Instant;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::models::{
    PlayTarget, PlaybackState, Playlist, Queue, RepeatMode, Track,
};

const SEEK_STEP_MS: u64 = 10_000;
const VOLUME_STEP: i16 = 5;
const PAGE_STEP: usize = 10;
/// How many liked tracks starting at the selection are handed to the player.
const LIKED_PLAY_BATCH: usize = 50;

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
    LoadPlaylist { id: String, name: String, uri: String },
    LoadLiked,
    LoadQueue,
    Search(String),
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
    PlaylistTracks { name: String, uri: String, tracks: Vec<Track> },
    Liked { tracks: Vec<Track>, total: u32 },
    Queue(Queue),
    SearchResults(Vec<Track>),
    Error(String),
}

#[derive(Debug, Clone)]
pub struct PlaylistView {
    pub name: String,
    pub uri: String,
    pub tracks: Vec<Track>,
}

pub struct App {
    pub tab: Tab,
    pub playback: Option<PlaybackState>,
    playback_at: Instant,
    pub playlists: Vec<Playlist>,
    pub playlist_view: Option<PlaylistView>,
    pub liked: Vec<Track>,
    pub liked_total: u32,
    pub queue: Option<Queue>,
    pub search_input: String,
    pub search_editing: bool,
    pub search_results: Vec<Track>,
    pub selected: [usize; 5],
    /// Selection inside an opened playlist.
    pub view_selected: usize,
    pub status: Option<String>,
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
            Tab::Liked if self.liked.is_empty() => vec![Action::LoadLiked],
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
            KeyCode::Up | KeyCode::Char('k') => self.move_selection(-1),
            KeyCode::Down | KeyCode::Char('j') => self.move_selection(1),
            KeyCode::PageUp => self.move_selection(-(PAGE_STEP as isize)),
            KeyCode::PageDown => self.move_selection(PAGE_STEP as isize),
            KeyCode::Home => self.move_selection(isize::MIN / 2),
            KeyCode::End => self.move_selection(isize::MAX / 2),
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
            self.status = Some("No active device with volume control".into());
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
            Msg::PlaylistTracks { name, uri, tracks } => {
                self.playlist_view = Some(PlaylistView { name, uri, tracks });
                self.view_selected = 0;
            }
            Msg::Liked { tracks, total } => {
                self.liked = tracks;
                self.liked_total = total;
            }
            Msg::Queue(q) => self.queue = Some(q),
            Msg::SearchResults(tracks) => {
                self.search_results = tracks;
                self.selected[Tab::Search.index()] = 0;
            }
            Msg::Error(e) => self.status = Some(e),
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
        assert_eq!(app.handle_key(key('3')), vec![Action::LoadLiked]);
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
        app.apply(Msg::Liked { tracks: vec![track("a"), track("b"), track("c")], total: 3 });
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
        app.apply(Msg::Liked { tracks: vec![track("a"), track("b"), track("c")], total: 3 });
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
            vec![Action::LoadPlaylist { id: "p2".into(), name: "PL p2".into(), uri: "spotify:playlist:p2".into() }]
        );
        app.apply(Msg::PlaylistTracks {
            name: "PL p2".into(),
            uri: "spotify:playlist:p2".into(),
            tracks: vec![track("a"), track("b")],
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
        app.apply(Msg::Liked { tracks: vec![track("a"), track("b"), track("c")], total: 3 });
        app.handle_key(key('3'));
        app.handle_key(code(KeyCode::End));
        app.apply(Msg::Liked { tracks: vec![track("a")], total: 1 });
        assert_eq!(app.selection(), 0);
    }

    #[test]
    fn errors_show_up_in_the_status_and_clear_on_next_key() {
        let mut app = App::new();
        app.apply(Msg::Error("boom".into()));
        assert_eq!(app.status.as_deref(), Some("boom"));
        app.handle_key(key('1'));
        assert!(app.status.is_none());
    }
}
