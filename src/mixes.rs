//! Mixes of our own. Spotify keeps its personal mixes (Daily Mix, Discover Weekly) away from
//! apps like this one, and the recommendations endpoint is gone for new apps too. What the
//! API still gives is what the account listens to: the top tracks and artists (with genres),
//! the followed artists and the liked songs. A mix is the songs of one genre among them.

use std::collections::{HashMap, HashSet};

use crate::{
    models::{Artist, Track, pick_image},
    stats::{Range, Stats},
};

/// The URI of a mix in the window starts like this, so it is not taken for a Spotify playlist.
pub const MIX_PREFIX: &str = "cr1tify:mix:";
/// How many mixes the home page offers.
const MAX_MIXES: usize = 6;
/// A genre with fewer songs than this is no mix.
const MIN_TRACKS: usize = 8;
const MAX_TRACKS: usize = 50;
/// Weights of the time ranges when the favorite genres are counted: what is heard lately
/// counts most.
const RANGE_WEIGHTS: [(Range, u32); 3] = [(Range::Weeks4, 3), (Range::Months6, 2), (Range::AllTime, 1)];
/// A mix whose songs are mostly in a stronger mix as well says nothing new.
const OVERLAP_LIMIT: f32 = 0.7;

#[derive(Debug, Clone)]
pub struct Mix {
    pub genre: String,
    /// "Metalcore Mix".
    pub name: String,
    pub uri: String,
    pub tracks: Vec<Track>,
    /// The cover of the first song.
    pub image: Option<String>,
}

pub fn is_mix(uri: &str) -> bool {
    uri.starts_with(MIX_PREFIX)
}

/// "post-hardcore" becomes "Post-Hardcore", "k-pop" "K-Pop".
fn title_case(genre: &str) -> String {
    genre
        .split(' ')
        .map(|word| {
            word.split('-')
                .map(|part| {
                    let mut chars = part.chars();
                    chars.next().map(|c| c.to_uppercase().chain(chars).collect::<String>()).unwrap_or_default()
                })
                .collect::<Vec<_>>()
                .join("-")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The mixes for the listening of the account, the strongest genre first. `liked` and
/// `followed` are what is loaded of them; the top items come from `stats`.
pub fn build(stats: &Stats, liked: &[Track], followed: &[Artist]) -> Vec<Mix> {
    // The genres of every artist we know the genres of.
    let mut genres_of: HashMap<&str, &[String]> = HashMap::new();
    let all_artists = Range::ALL.iter().flat_map(|r| stats.range(*r).artists.iter()).chain(followed.iter());
    for artist in all_artists {
        if let Some(id) = artist.id.as_deref()
            && !artist.genres.is_empty()
        {
            genres_of.entry(id).or_insert(&artist.genres);
        }
    }

    // How much each genre is listened to.
    let mut weight: HashMap<String, u32> = HashMap::new();
    for (range, factor) in RANGE_WEIGHTS {
        for (genre, w) in stats.range(range).genres(usize::MAX) {
            *weight.entry(genre).or_default() += w * factor;
        }
    }
    let mut favorites: Vec<(String, u32)> = weight.into_iter().collect();
    favorites.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    // The songs that are known, lately heard first, each once.
    let mut seen = HashSet::new();
    let pool: Vec<&Track> = Range::ALL
        .iter()
        .flat_map(|r| stats.range(*r).tracks.iter())
        .chain(stats.recent.iter().map(|p| &p.track))
        .chain(liked.iter())
        .filter(|t| t.uri.starts_with("spotify:track:") && seen.insert(t.uri.as_str()))
        .collect();

    let mut mixes: Vec<Mix> = Vec::new();
    for (genre, _) in favorites {
        if mixes.len() == MAX_MIXES {
            break;
        }
        let tracks: Vec<Track> = pool
            .iter()
            .filter(|t| t.artists.iter().any(|a| a.id.as_deref().and_then(|id| genres_of.get(id)).is_some_and(|g| g.contains(&genre))))
            .take(MAX_TRACKS)
            .map(|t| (*t).clone())
            .collect();
        if tracks.len() < MIN_TRACKS {
            continue;
        }
        let known: HashSet<&str> = tracks.iter().map(|t| t.uri.as_str()).collect();
        let repeats = mixes.iter().any(|m| {
            let shared = m.tracks.iter().filter(|t| known.contains(t.uri.as_str())).count();
            shared as f32 >= OVERLAP_LIMIT * tracks.len() as f32
        });
        if repeats {
            continue;
        }
        let image = tracks.iter().find_map(|t| t.album.as_ref().and_then(|a| pick_image(&a.images, 300)).map(|i| i.url.clone()));
        mixes.push(Mix { name: format!("{} Mix", title_case(&genre)), uri: format!("{MIX_PREFIX}{genre}"), genre, tracks, image });
    }
    mixes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stats::RangeStats;

    fn artist(id: &str, genres: &[&str]) -> Artist {
        serde_json::from_value(serde_json::json!({ "id": id, "name": id, "uri": format!("spotify:artist:{id}"), "genres": genres })).unwrap()
    }

    fn track(id: &str, artist_id: &str) -> Track {
        serde_json::from_value(serde_json::json!({
            "id": id, "name": id, "uri": format!("spotify:track:{id}"),
            "artists": [{ "id": artist_id, "name": artist_id, "uri": format!("spotify:artist:{artist_id}") }]
        }))
        .unwrap()
    }

    fn tracks(prefix: &str, artist_id: &str, n: usize) -> Vec<Track> {
        (0..n).map(|i| track(&format!("{prefix}{i}"), artist_id)).collect()
    }

    fn stats(artists: Vec<Artist>, tracks: Vec<Track>) -> Stats {
        let mut s = Stats::default();
        s.ranges[Range::Months6.index()] = RangeStats { tracks, artists };
        s
    }

    #[test]
    fn genres_become_mixes_with_the_songs_of_their_artists() {
        let artists = vec![artist("a", &["metalcore"]), artist("b", &["jazz"])];
        let mut all = tracks("m", "a", 10);
        all.extend(tracks("j", "b", 9));
        let mixes = build(&stats(artists, all), &[], &[]);
        assert_eq!(mixes.len(), 2);
        assert_eq!(mixes[0].name, "Metalcore Mix");
        assert_eq!(mixes[0].uri, "cr1tify:mix:metalcore");
        assert_eq!(mixes[0].tracks.len(), 10);
        assert!(mixes[0].tracks.iter().all(|t| t.uri.starts_with("spotify:track:m")));
        assert!(is_mix(&mixes[1].uri));
    }

    #[test]
    fn liked_songs_of_known_artists_join_and_small_genres_are_no_mix() {
        let artists = vec![artist("a", &["metalcore"]), artist("b", &["jazz"])];
        let liked = tracks("l", "a", 5);
        let top = [tracks("m", "a", 4), tracks("j", "b", 3)].concat();
        let mixes = build(&stats(artists, top), &liked, &[]);
        // Metalcore has 4 + 5 songs, jazz only 3.
        assert_eq!(mixes.len(), 1);
        assert_eq!(mixes[0].tracks.len(), 9);
        assert_eq!(mixes[0].tracks[0].uri, "spotify:track:m0");
    }

    #[test]
    fn a_genre_that_repeats_a_stronger_mix_is_dropped() {
        // Both genres are on the same artist, so the second mix would be the same songs.
        let artists = vec![artist("a", &["metalcore", "deathcore"])];
        let mixes = build(&stats(artists, tracks("m", "a", 12)), &[], &[]);
        assert_eq!(mixes.len(), 1);
    }

    #[test]
    fn a_mix_has_at_most_fifty_songs_and_every_song_once() {
        let artists = vec![artist("a", &["metalcore"])];
        let mut all = tracks("m", "a", 70);
        all.push(track("m0", "a"));
        let mixes = build(&stats(artists, all), &[], &[]);
        assert_eq!(mixes[0].tracks.len(), MAX_TRACKS);
        assert_eq!(mixes[0].tracks.iter().filter(|t| t.uri == "spotify:track:m0").count(), 1);
    }

    #[test]
    fn genre_names_are_written_like_titles() {
        assert_eq!(title_case("post-hardcore"), "Post-Hardcore");
        assert_eq!(title_case("alternative metal"), "Alternative Metal");
        assert_eq!(title_case("k-pop"), "K-Pop");
    }
}
