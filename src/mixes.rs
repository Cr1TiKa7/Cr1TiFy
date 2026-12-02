//! Mixes of our own. Spotify keeps its personal mixes (Daily Mix, Discover Weekly) away from
//! apps like this one, the recommendations endpoint is gone for new apps, and artist objects
//! no longer carry genres. What is left is what the user collected: the playlists. Artists
//! that sit in the same playlists belong together, so a mix is made around one of the
//! favorite artists: the songs of the playlists that artist is in, the ones by the artists
//! listened to most first.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::{
    models::{Track, pick_image},
    stats::{Range, Stats},
};

/// The URI of a mix in the window starts like this, so it is not taken for a Spotify playlist.
pub const MIX_PREFIX: &str = "cr1tify:mix:";
/// How many mixes the home page offers.
const MAX_MIXES: usize = 6;
/// A cluster with fewer songs than this is no mix.
const MIN_TRACKS: usize = 8;
const MAX_TRACKS: usize = 50;
/// No artist fills a mix: at most this many songs of one artist.
const PER_ARTIST: usize = 3;
/// Weights of the time ranges when the favorite artists are ranked: what is heard lately
/// counts most.
const RANGE_WEIGHTS: [(Range, f32); 3] = [(Range::Weeks4, 3.0), (Range::Months6, 2.0), (Range::AllTime, 1.0)];
/// A mix whose songs are mostly in a stronger mix as well says nothing new.
const OVERLAP_LIMIT: f32 = 0.7;
/// An artist with this many songs in a mix is covered by it and starts no mix of its own.
const COVERS_ARTIST: usize = 2;

/// The first songs of one playlist of the user.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourcePlaylist {
    pub name: String,
    pub tracks: Vec<Track>,
}

#[derive(Debug, Clone)]
pub struct Mix {
    /// The artist the mix was made around.
    pub seed: String,
    /// "Northlane Mix".
    pub name: String,
    pub uri: String,
    pub tracks: Vec<Track>,
    /// The cover of the first song.
    pub image: Option<String>,
}

pub fn is_mix(uri: &str) -> bool {
    uri.starts_with(MIX_PREFIX)
}

fn artist_ids(t: &Track) -> impl Iterator<Item = &str> {
    t.artists.iter().filter_map(|a| a.id.as_deref())
}

/// The mixes for the listening of the account, the strongest first. `source` is the start of
/// the playlists of the user, the favorite artists come from `stats`.
pub fn build(stats: &Stats, source: &[SourcePlaylist]) -> Vec<Mix> {
    // How much each artist is listened to (rank in each time range, lately heard counts more).
    let mut weight: HashMap<&str, f32> = HashMap::new();
    let mut names: HashMap<&str, &str> = HashMap::new();
    for (range, factor) in RANGE_WEIGHTS {
        let artists = &stats.range(range).artists;
        for (rank, artist) in artists.iter().enumerate() {
            if let Some(id) = artist.id.as_deref() {
                *weight.entry(id).or_default() += factor * (artists.len() - rank) as f32 / artists.len() as f32;
                names.entry(id).or_insert(artist.name.as_str());
            }
        }
    }
    let mut favorites: Vec<&str> = weight.keys().copied().collect();
    favorites.sort_by(|a, b| weight[b].total_cmp(&weight[a]).then_with(|| a.cmp(b)));

    let usable = |t: &&Track| t.uri.starts_with("spotify:track:");
    let mut mixes: Vec<Mix> = Vec::new();
    let mut covered: HashSet<&str> = HashSet::new();
    for seed in favorites {
        if mixes.len() == MAX_MIXES {
            break;
        }
        if covered.contains(seed) {
            continue;
        }
        let around: Vec<&SourcePlaylist> = source.iter().filter(|p| p.tracks.iter().any(|t| artist_ids(t).any(|a| a == seed))).collect();
        if around.is_empty() {
            continue;
        }
        // Every song of those playlists once, with the number of playlists it is in.
        let mut seen: HashMap<&str, usize> = HashMap::new();
        let mut order: Vec<&Track> = Vec::new();
        for track in around.iter().flat_map(|p| p.tracks.iter().filter(usable)) {
            let count = seen.entry(track.uri.as_str()).or_default();
            if *count == 0 {
                order.push(track);
            }
            *count += 1;
        }
        let score = |t: &Track| seen[t.uri.as_str()] as f32 + 3.0 * artist_ids(t).filter_map(|a| weight.get(a)).sum::<f32>();
        order.sort_by(|a, b| score(b).total_cmp(&score(a)));

        let mut per_artist: HashMap<&str, usize> = HashMap::new();
        let mut picked: Vec<&Track> = Vec::new();
        for track in order {
            let main = artist_ids(track).next().unwrap_or("");
            let n = per_artist.entry(main).or_default();
            if *n < PER_ARTIST {
                *n += 1;
                picked.push(track);
            }
            if picked.len() == MAX_TRACKS {
                break;
            }
        }
        if picked.len() < MIN_TRACKS {
            continue;
        }
        let known: HashSet<&str> = picked.iter().map(|t| t.uri.as_str()).collect();
        let repeats = mixes.iter().any(|m| {
            let shared = m.tracks.iter().filter(|t| known.contains(t.uri.as_str())).count();
            shared as f32 >= OVERLAP_LIMIT * picked.len() as f32
        });
        covered.insert(seed);
        covered.extend(per_artist.iter().filter(|(_, n)| **n >= COVERS_ARTIST).map(|(a, _)| *a));
        if repeats {
            continue;
        }
        let tracks: Vec<Track> = picked.into_iter().cloned().collect();
        let image = tracks.iter().find_map(|t| t.album.as_ref().and_then(|a| pick_image(&a.images, 300)).map(|i| i.url.clone()));
        let name = names.get(seed).copied().unwrap_or("Your");
        mixes.push(Mix { seed: seed.to_owned(), name: format!("{name} Mix"), uri: format!("{MIX_PREFIX}{seed}"), tracks, image });
    }
    mixes
}

const CACHE_FILE: &str = "mix-source.json";

#[derive(Serialize, Deserialize)]
struct Cache {
    day: u64,
    playlists: Vec<SourcePlaylist>,
}

/// The playlists read by an earlier start and the day that was. Reading them is one request
/// per playlist, so it is done once a day.
pub fn load_cache() -> Option<(u64, Vec<SourcePlaylist>)> {
    let cache: Cache = serde_json::from_slice(&std::fs::read(crate::equalizer::config_dir()?.join(CACHE_FILE)).ok()?).ok()?;
    Some((cache.day, cache.playlists))
}

pub fn save_cache(day: u64, playlists: &[SourcePlaylist]) {
    if cfg!(test) {
        return;
    }
    if let Some(dir) = crate::equalizer::config_dir()
        && let Ok(bytes) = serde_json::to_vec(&Cache { day, playlists: playlists.to_vec() })
    {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join(CACHE_FILE), bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{models::Artist, stats::RangeStats};

    fn artist(id: &str) -> Artist {
        serde_json::from_value(serde_json::json!({ "id": id, "name": id.to_uppercase(), "uri": format!("spotify:artist:{id}") })).unwrap()
    }

    fn track(id: &str, artist_id: &str) -> Track {
        serde_json::from_value(serde_json::json!({
            "id": id, "name": id, "uri": format!("spotify:track:{id}"),
            "artists": [{ "id": artist_id, "name": artist_id, "uri": format!("spotify:artist:{artist_id}") }]
        }))
        .unwrap()
    }

    fn playlist(name: &str, tracks: Vec<Track>) -> SourcePlaylist {
        SourcePlaylist { name: name.into(), tracks }
    }

    /// `n` songs of `artist_id`, named `<prefix><i>`.
    fn songs(prefix: &str, artist_id: &str, n: usize) -> Vec<Track> {
        (0..n).map(|i| track(&format!("{prefix}{i}"), artist_id)).collect()
    }

    fn stats(artists: &[&str]) -> Stats {
        let mut s = Stats::default();
        s.ranges[Range::Months6.index()] = RangeStats { tracks: Vec::new(), artists: artists.iter().map(|a| artist(a)).collect() };
        s
    }

    /// Metal artists a, b, c share a playlist, jazz artists x, y, z another one.
    fn library() -> Vec<SourcePlaylist> {
        let metal = [songs("a", "a", 4), songs("b", "b", 4), songs("c", "c", 4)].concat();
        let jazz = [songs("x", "x", 4), songs("y", "y", 4), songs("z", "z", 4)].concat();
        vec![playlist("Metal", metal), playlist("Jazz", jazz)]
    }

    #[test]
    fn artists_that_share_playlists_make_a_mix_around_the_favorite() {
        let mixes = build(&stats(&["a", "x", "b", "c", "y"]), &library());
        assert_eq!(mixes.len(), 2);
        assert_eq!(mixes[0].name, "A Mix");
        assert_eq!(mixes[0].uri, "cr1tify:mix:a");
        // The metal playlist is in the mix, but a is not all of it: three songs at most per artist.
        assert_eq!(mixes[0].tracks.len(), 9);
        assert!(mixes[0].tracks.iter().all(|t| !t.uri.starts_with("spotify:track:x")));
        assert_eq!(mixes[1].name, "X Mix");
        assert!(is_mix(&mixes[1].uri));
    }

    #[test]
    fn the_favorite_artists_songs_come_first_and_one_artist_never_fills_the_mix() {
        let mixes = build(&stats(&["b", "a", "c"]), &library());
        let uris: Vec<&str> = mixes[0].tracks.iter().map(|t| t.uri.as_str()).collect();
        assert!(uris[0].starts_with("spotify:track:b"), "{uris:?}");
        for artist in ["a", "b", "c"] {
            assert_eq!(uris.iter().filter(|u| u.starts_with(&format!("spotify:track:{artist}"))).count(), PER_ARTIST);
        }
    }

    #[test]
    fn artists_already_in_a_mix_start_no_second_one() {
        // c is a favorite as well, but it is in the metal mix of a already.
        let mixes = build(&stats(&["a", "c", "b"]), &library());
        assert_eq!(mixes.len(), 1);
    }

    #[test]
    fn small_clusters_and_unknown_artists_give_no_mix() {
        let tiny = vec![playlist("Tiny", songs("t", "t", 5))];
        assert!(build(&stats(&["t"]), &tiny).is_empty());
        assert!(build(&stats(&["nobody"]), &library()).is_empty());
        assert!(build(&Stats::default(), &library()).is_empty());
        assert!(build(&stats(&["a"]), &[]).is_empty());
    }

    #[test]
    fn songs_in_several_playlists_rank_higher_and_are_listed_once() {
        let shared = songs("s", "a", 1);
        let first = playlist("One", [shared.clone(), songs("a", "a", 3), songs("b", "b", 4), songs("c", "c", 4)].concat());
        let second = playlist("Two", [shared, songs("d", "d", 3)].concat());
        let mixes = build(&stats(&["a"]), &[first, second]);
        let uris: Vec<&str> = mixes[0].tracks.iter().map(|t| t.uri.as_str()).collect();
        assert_eq!(uris.iter().filter(|u| **u == "spotify:track:s0").count(), 1);
        assert_eq!(uris[0], "spotify:track:s0");
    }

    #[test]
    fn a_mix_has_at_most_fifty_songs() {
        let big: Vec<Track> = (0..20).flat_map(|i| songs(&format!("s{i}-"), &format!("art{i}"), 3)).collect();
        let mixes = build(&stats(&["art0"]), &[playlist("Big", big)]);
        assert_eq!(mixes[0].tracks.len(), MAX_TRACKS);
    }
}
