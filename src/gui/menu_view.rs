//! The right-click menu of songs, albums, playlists, artists and mixes. It is the same menu
//! wherever such a thing is shown: in a track list, on a card, in a row of the statistics, the
//! queue or the search results.

use super::*;
use crate::{
    models::{Album, Artist, Track, parse_spotify_id},
    shuffle::Source,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Track,
    Album,
    Playlist,
    Artist,
    Mix,
}

/// What a menu is about, with what is known about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Subject {
    pub kind: Kind,
    pub uri: String,
    pub name: String,
    /// Name and URI of each artist of a song.
    pub artists: Vec<(String, String)>,
    /// ID, name and URI of the album of a song.
    pub album: Option<(String, String, String)>,
    pub image: Option<String>,
}

/// Where a menu entry wants to go. The window carries it out after the frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Intent {
    OpenArtist(String, String),
    OpenAlbum(String, String, String, Option<String>),
    OpenPlaylist(String),
    OpenMix(String),
    Cleanup(String, String),
}

fn kind_of(uri: &str) -> Option<Kind> {
    match uri.split(':').take(2).collect::<Vec<_>>()[..] {
        ["spotify", "track"] => Some(Kind::Track),
        ["spotify", "album"] => Some(Kind::Album),
        ["spotify", "playlist"] => Some(Kind::Playlist),
        ["spotify", "artist"] => Some(Kind::Artist),
        ["cr1tify", "mix"] => Some(Kind::Mix),
        _ => None,
    }
}

/// The web link of a Spotify URI, `None` for what has no page (our own mixes).
pub(super) fn spotify_link(uri: &str) -> Option<String> {
    let kind = match kind_of(uri)? {
        Kind::Track => "track",
        Kind::Album => "album",
        Kind::Playlist => "playlist",
        Kind::Artist => "artist",
        Kind::Mix => return None,
    };
    Some(format!("https://open.spotify.com/{kind}/{}", parse_spotify_id(uri, kind)?))
}

impl Subject {
    /// A card or a row of which only the URI and the words are known.
    pub fn from_uri(uri: &str, name: &str, image: Option<String>) -> Option<Self> {
        Some(Self { kind: kind_of(uri)?, uri: uri.to_owned(), name: name.to_owned(), artists: Vec::new(), album: None, image })
    }

    pub fn from_card(card: &Card) -> Option<Self> {
        Self::from_uri(&card.uri, &card.title, card.image.clone())
    }

    pub fn from_row(row: &Row) -> Self {
        Self { kind: Kind::Track, uri: row.uri.clone(), name: row.title.clone(), artists: row.artists.clone(), album: row.album.clone(), image: row.image.clone() }
    }

    pub fn from_track(t: &Track) -> Self {
        Self::from_row(&track_row(t))
    }

    pub fn from_album(a: &Album) -> Self {
        Self { kind: Kind::Album, uri: a.uri.clone(), name: a.name.clone(), artists: Vec::new(), album: None, image: image_url(&a.images) }
    }

    pub fn from_artist(a: &Artist) -> Self {
        Self { kind: Kind::Artist, uri: a.uri.clone(), name: a.name.clone(), artists: Vec::new(), album: None, image: image_url(&a.images) }
    }
}

impl GuiApp {
    /// The playlists the user can add songs to: the ones that are his own (when his name is
    /// not known yet, all of them).
    pub(super) fn own_playlists(&self) -> Vec<(String, String)> {
        let me = self.app.user_name.as_deref();
        self.app
            .playlists
            .iter()
            .filter(|p| match (me, &p.owner) {
                (Some(me), Some(o)) => o.id == me || o.display_name.as_deref() == Some(me),
                _ => true,
            })
            .filter_map(|p| Some((p.id.clone()?, p.name.clone())))
            .collect()
    }

    /// The whole menu of a subject, for places that have no menu of their own.
    pub(super) fn subject_menu(&self, ui: &mut egui::Ui, s: &Subject, actions: &mut Vec<Action>, intent: &mut Option<Intent>) {
        match s.kind {
            Kind::Track => {
                if ui.button("Play").clicked() {
                    actions.push(Action::Play(PlayTarget::Uris(vec![s.uri.clone()])));
                    ui.close();
                }
                if ui.button("Add to queue").clicked() {
                    actions.push(Action::AddToQueue(s.uri.clone()));
                    ui.close();
                }
                if ui.button("Like").clicked() {
                    actions.push(Action::Like(s.uri.clone()));
                    ui.close();
                }
                if ui.button("Remove from Liked Songs").clicked() {
                    actions.push(Action::Unlike(s.uri.clone()));
                    ui.close();
                }
            }
            Kind::Album | Kind::Playlist | Kind::Artist => {
                if ui.button("Play").clicked() {
                    actions.push(Action::Play(PlayTarget::Context(s.uri.clone())));
                    ui.close();
                }
                if ui.button("Open").clicked() {
                    *intent = self.open_intent(s);
                    ui.close();
                }
            }
            Kind::Mix => {
                if ui.button("Play").clicked() {
                    if let Some(mix) = self.mixes.iter().find(|m| m.uri == s.uri) {
                        actions.push(Action::Play(PlayTarget::Uris(mix.tracks.iter().map(|t| t.uri.clone()).collect())));
                    }
                    ui.close();
                }
                if ui.button("Open").clicked() {
                    *intent = Some(Intent::OpenMix(s.uri.clone()));
                    ui.close();
                }
            }
        }
        self.menu_extras(ui, s, actions, intent);
    }

    fn open_intent(&self, s: &Subject) -> Option<Intent> {
        match s.kind {
            Kind::Album => Some(Intent::OpenAlbum(parse_spotify_id(&s.uri, "album")?, s.name.clone(), s.uri.clone(), s.image.clone())),
            Kind::Playlist => Some(Intent::OpenPlaylist(s.uri.clone())),
            Kind::Artist => Some(Intent::OpenArtist(s.uri.clone(), s.name.clone())),
            Kind::Mix => Some(Intent::OpenMix(s.uri.clone())),
            Kind::Track => None,
        }
    }

    /// What every menu has below its own entries: the playlist to add a song to, the pages a
    /// song belongs to, clean-up of a playlist and the link.
    pub(super) fn menu_extras(&self, ui: &mut egui::Ui, s: &Subject, actions: &mut Vec<Action>, intent: &mut Option<Intent>) {
        if s.kind == Kind::Track {
            let playlists = self.own_playlists();
            if !playlists.is_empty() {
                ui.menu_button("Add to playlist", |ui| {
                    egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                        for (id, name) in &playlists {
                            if ui.button(name).clicked() {
                                actions.push(Action::AddToPlaylist { id: id.clone(), name: name.clone(), uris: vec![s.uri.clone()] });
                                ui.close();
                            }
                        }
                    });
                });
            }
            ui.separator();
            for (name, uri) in &s.artists {
                if ui.button(format!("Go to {name}")).clicked() {
                    *intent = Some(Intent::OpenArtist(uri.clone(), name.clone()));
                    ui.close();
                }
            }
            if let Some((id, name, uri)) = &s.album
                && ui.button("Go to the album").clicked()
            {
                *intent = Some(Intent::OpenAlbum(id.clone(), name.clone(), uri.clone(), s.image.clone()));
                ui.close();
            }
        }
        if let Some(source) = self.shuffle_source(s)
            && ui.button("Shuffle, artists apart").on_hover_text("A shuffle that does not play one artist twice in a row").clicked()
        {
            actions.push(Action::PlaySpread { source, name: s.name.clone() });
            ui.close();
        }
        if s.kind == Kind::Playlist
            && let Some((id, _)) = self.own_playlists().into_iter().find(|(id, _)| s.uri.ends_with(&format!(":{id}")))
            && ui.button("New cover from its albums").on_hover_text("Replaces the cover. The first time Spotify asks in the browser to allow it").clicked()
        {
            actions.push(Action::MakeCover { id, name: s.name.clone() });
            ui.close();
        }
        if s.kind == Kind::Playlist && ui.button("Clean up (duplicates, sorting)").clicked() {
            *intent = Some(Intent::Cleanup(s.uri.clone(), s.name.clone()));
            ui.close();
        }
        if let Some(link) = spotify_link(&s.uri) {
            ui.separator();
            if ui.button("Copy link").clicked() {
                ui.ctx().copy_text(link);
                ui.close();
            }
        }
    }

    /// What the even shuffle reads for this subject, if it is a list of songs.
    pub(super) fn shuffle_source(&self, s: &Subject) -> Option<Source> {
        match s.kind {
            Kind::Playlist => Some(Source::Playlist(parse_spotify_id(&s.uri, "playlist")?)),
            Kind::Album => Some(Source::Album(parse_spotify_id(&s.uri, "album")?)),
            Kind::Mix => {
                let mix = self.mixes.iter().find(|m| m.uri == s.uri)?;
                Some(Source::Songs(mix.tracks.iter().map(|t| (t.uri.clone(), t.artists.first().map(|a| a.name.clone()).unwrap_or_default())).collect()))
            }
            Kind::Track | Kind::Artist => None,
        }
    }

    /// Carries out where a menu entry wanted to go.
    pub(super) fn apply_intent(&mut self, intent: Intent) {
        match intent {
            Intent::OpenArtist(uri, name) => self.open_artist_by_uri(&uri, &name, None),
            Intent::OpenAlbum(id, name, uri, image) => self.open_album_by_uri(id, name, uri, image),
            Intent::OpenPlaylist(uri) => {
                if let Some(idx) = self.app.playlists.iter().position(|p| p.uri == uri) {
                    self.close_overlays();
                    let actions = self.open_playlist(idx);
                    self.run(actions);
                }
            }
            Intent::OpenMix(uri) => {
                let actions = self.open_mix(&uri);
                self.run(actions);
            }
            Intent::Cleanup(uri, name) => self.start_dedup(&uri, &name),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_and_kinds_follow_the_uri() {
        assert_eq!(spotify_link("spotify:track:abc123").as_deref(), Some("https://open.spotify.com/track/abc123"));
        assert_eq!(spotify_link("spotify:playlist:p1").as_deref(), Some("https://open.spotify.com/playlist/p1"));
        assert_eq!(spotify_link("cr1tify:mix:x"), None, "a mix has no page");
        assert_eq!(spotify_link("spotify:local:a:b:c:1"), None);
        assert_eq!(Subject::from_uri("spotify:album:a", "A", None).unwrap().kind, Kind::Album);
        assert_eq!(Subject::from_uri("cr1tify:mix:x", "M", None).unwrap().kind, Kind::Mix);
        assert!(Subject::from_uri("nonsense", "N", None).is_none());
    }
}
