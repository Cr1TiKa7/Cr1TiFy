//! What the home page shows and in which order. "Edit home" on the page changes it, and the
//! choice is kept in `home-layout.txt` in the config directory, one line per section in
//! order, a `!` in front of the ones that are hidden.

use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HomeItem {
    /// The song that plays now (the Spotube layout shows that in the player bar instead).
    NowPlaying,
    /// The songs played last, from the history of the window.
    Recent,
    /// Liked songs that were not played for a long time.
    Rediscover,
    Radar,
    /// Mixes of our own, made from the genres the user listens to.
    Mixes,
    Playlists,
    Albums,
    Artists,
    TopArtists,
    TopTracks,
}

impl HomeItem {
    pub const ALL: [HomeItem; 10] = [
        HomeItem::NowPlaying,
        HomeItem::Recent,
        HomeItem::Rediscover,
        HomeItem::Radar,
        HomeItem::Mixes,
        HomeItem::Playlists,
        HomeItem::Albums,
        HomeItem::Artists,
        HomeItem::TopArtists,
        HomeItem::TopTracks,
    ];

    pub fn key(self) -> &'static str {
        match self {
            HomeItem::NowPlaying => "now-playing",
            HomeItem::Recent => "recent",
            HomeItem::Rediscover => "rediscover",
            HomeItem::Radar => "new-releases",
            HomeItem::Mixes => "mixes",
            HomeItem::Playlists => "playlists",
            HomeItem::Albums => "albums",
            HomeItem::Artists => "artists",
            HomeItem::TopArtists => "top-artists",
            HomeItem::TopTracks => "top-tracks",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            HomeItem::NowPlaying => "Now playing",
            HomeItem::Recent => "Recently played",
            HomeItem::Rediscover => "Rediscover",
            HomeItem::Radar => "New releases",
            HomeItem::Mixes => "Made for you",
            HomeItem::Playlists => "Your playlists",
            HomeItem::Albums => "Saved albums",
            HomeItem::Artists => "Artists you follow",
            HomeItem::TopArtists => "Your top artists",
            HomeItem::TopTracks => "Your top tracks",
        }
    }

    fn from_key(key: &str) -> Option<HomeItem> {
        HomeItem::ALL.into_iter().find(|i| i.key() == key)
    }

    /// Sections that need the statistics are off until the user asks for them.
    fn shown_by_default(self) -> bool {
        !matches!(self, HomeItem::TopArtists | HomeItem::TopTracks)
    }
}

/// The sections of the home page in order, each shown or hidden.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct HomeLayout {
    pub items: Vec<(HomeItem, bool)>,
}

impl Default for HomeLayout {
    fn default() -> Self {
        Self { items: HomeItem::ALL.map(|i| (i, i.shown_by_default())).to_vec() }
    }
}

impl HomeLayout {
    /// Reads the saved lines. Unknown lines are ignored, sections that are missing (a new
    /// version added one) come last with their default. The mixes come right after the new
    /// releases, so that they are seen.
    pub fn parse(text: &str) -> Self {
        let mut items: Vec<(HomeItem, bool)> = Vec::new();
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
            let (hidden, key) = match line.strip_prefix('!') {
                Some(rest) => (true, rest.trim()),
                None => (false, line),
            };
            if let Some(item) = HomeItem::from_key(key)
                && !items.iter().any(|(i, _)| *i == item)
            {
                items.push((item, !hidden));
            }
        }
        for item in HomeItem::ALL {
            if !items.iter().any(|(i, _)| *i == item) {
                // A section a newer version added goes behind the one it belongs to.
                let anchor = match item {
                    HomeItem::Mixes => Some(HomeItem::Radar),
                    HomeItem::Recent => Some(HomeItem::NowPlaying),
                    HomeItem::Rediscover => Some(HomeItem::Recent),
                    _ => None,
                };
                let after = anchor.and_then(|a| items.iter().position(|(i, _)| *i == a));
                match after {
                    Some(at) => items.insert(at + 1, (item, item.shown_by_default())),
                    None => items.push((item, item.shown_by_default())),
                }
            }
        }
        Self { items }
    }

    pub fn to_text(&self) -> String {
        self.items
            .iter()
            .map(|(item, shown)| format!("{}{}\n", if *shown { "" } else { "!" }, item.key()))
            .collect()
    }

    pub fn move_up(&mut self, index: usize) {
        if index > 0 && index < self.items.len() {
            self.items.swap(index, index - 1);
        }
    }

    pub fn move_down(&mut self, index: usize) {
        if index + 1 < self.items.len() {
            self.items.swap(index, index + 1);
        }
    }

    pub fn toggle(&mut self, index: usize) {
        if let Some((_, shown)) = self.items.get_mut(index) {
            *shown = !*shown;
        }
    }

    pub fn shows(&self, item: HomeItem) -> bool {
        self.items.iter().any(|(i, shown)| *i == item && *shown)
    }

    fn file() -> Option<PathBuf> {
        Some(dirs::config_dir()?.join("cr1tify").join("home-layout.txt"))
    }

    pub fn load() -> Self {
        Self::file().and_then(|p| std::fs::read_to_string(p).ok()).map_or_else(Self::default, |t| Self::parse(&t))
    }

    pub fn save(&self) {
        let Some(path) = Self::file() else { return };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, self.to_text());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order(layout: &HomeLayout) -> Vec<&'static str> {
        layout.items.iter().map(|(i, _)| i.key()).collect()
    }

    #[test]
    fn the_default_hides_only_the_statistics_sections() {
        let layout = HomeLayout::default();
        assert!(layout.shows(HomeItem::NowPlaying) && layout.shows(HomeItem::Playlists));
        assert!(!layout.shows(HomeItem::TopArtists) && !layout.shows(HomeItem::TopTracks));
    }

    #[test]
    fn saving_and_reading_keeps_order_and_visibility() {
        let mut layout = HomeLayout::default();
        layout.move_down(0);
        layout.move_up(6);
        layout.toggle(1);
        layout.toggle(6);
        let again = HomeLayout::parse(&layout.to_text());
        assert_eq!(again, layout);
        assert_eq!(order(&again)[..2], ["recent", "now-playing"]);
        assert!(!again.shows(HomeItem::NowPlaying));
    }

    #[test]
    fn unknown_duplicate_and_missing_lines_are_handled() {
        let layout = HomeLayout::parse("albums\nnonsense\n!playlists\nalbums\n");
        assert_eq!(order(&layout)[..2], ["albums", "playlists"]);
        assert_eq!(layout.items.len(), HomeItem::ALL.len());
        assert!(layout.shows(HomeItem::Albums) && !layout.shows(HomeItem::Playlists));
        // A section the file does not know yet comes last with its default.
        assert_eq!(layout.items.last().unwrap().0, HomeItem::TopTracks);
        assert_eq!(HomeLayout::parse(""), HomeLayout::default());
    }

    #[test]
    fn the_mixes_of_an_older_file_come_after_the_new_releases() {
        let layout = HomeLayout::parse("now-playing
new-releases
playlists
albums
artists
!top-artists
!top-tracks
");
        assert_eq!(order(&layout)[..6], ["now-playing", "recent", "rediscover", "new-releases", "mixes", "playlists"]);
        assert!(layout.shows(HomeItem::Mixes));
    }

    #[test]
    fn moving_at_the_ends_does_nothing() {
        let mut layout = HomeLayout::default();
        let before = layout.clone();
        layout.move_up(0);
        layout.move_down(layout.items.len() - 1);
        layout.toggle(99);
        assert_eq!(layout, before);
    }
}
