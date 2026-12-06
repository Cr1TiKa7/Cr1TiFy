//! A shuffle of our own that keeps the songs of one artist apart. Spotify's shuffle likes to
//! play the same artist twice in a row; here every artist is spread evenly over the whole list,
//! and two songs of one artist only follow each other when there is no other way.

use std::collections::HashMap;

use rand::RngExt;

use crate::{
    client::Client,
    error::{Error, Result},
    models::Track,
};

const PAGE: u32 = 50;
/// How many songs of the shuffled list are played. A longer list would take too many requests
/// to put into the playlist of the queue.
pub const MAX_PLAY: usize = 500;

/// What to shuffle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Playlist(String),
    Album(String),
    Liked,
    /// Songs that are known already (a mix): the URI and the artist of each.
    Songs(Vec<(String, String)>),
}

/// The order to play the songs in, as indices into `artists` (the artist of each song).
///
/// Every artist gets places spread over the whole list, with a bit of chance, and the songs are
/// taken in the order of those places, but never two of one artist in a row. An artist who has
/// more than half of what is left goes first, otherwise the end would be all one artist.
pub fn spread<R: RngExt + ?Sized>(artists: &[String], rng: &mut R) -> Vec<usize> {
    let mut by_artist: HashMap<String, Vec<usize>> = HashMap::new();
    let mut names = Vec::new();
    for (i, artist) in artists.iter().enumerate() {
        let key = artist.trim().to_lowercase();
        let list = by_artist.entry(key.clone()).or_default();
        if list.is_empty() {
            names.push(key);
        }
        list.push(i);
    }
    // For each artist: the songs with their place between 0 and 1, the next one last.
    let mut queues: Vec<Vec<(f64, usize)>> = names
        .iter()
        .map(|name| {
            let mut songs = by_artist.remove(name).unwrap_or_default();
            for i in (1..songs.len()).rev() {
                songs.swap(i, rng.random_range(0..=i));
            }
            let count = songs.len() as f64;
            let mut queue: Vec<(f64, usize)> = songs.into_iter().enumerate().map(|(n, song)| ((n as f64 + rng.random_range(0.0..1.0)) / count, song)).collect();
            queue.reverse();
            queue
        })
        .collect();

    let mut order = Vec::with_capacity(artists.len());
    let mut last = None;
    while order.len() < artists.len() {
        let left = artists.len() - order.len();
        let open = || queues.iter().enumerate().filter(|(i, q)| !q.is_empty() && Some(*i) != last);
        let pick = open()
            .find(|(_, q)| q.len() * 2 > left)
            .or_else(|| open().min_by(|a, b| a.1.last().map(|s| s.0).partial_cmp(&b.1.last().map(|s| s.0)).unwrap_or(std::cmp::Ordering::Equal)))
            .map(|(i, _)| i)
            // Only the artist of the song before is left.
            .or(last);
        let Some((i, (_, song))) = pick.and_then(|i| Some((i, queues[i].pop()?))) else { break };
        order.push(song);
        last = Some(i);
    }
    order
}

/// The song's URI and who it is by. Local files and episodes cannot be played from a list.
fn entry(track: &Track) -> Option<(String, String)> {
    let artist = track.artists.first().map(|a| a.name.clone()).unwrap_or_default();
    track.uri.starts_with("spotify:track:").then(|| (track.uri.clone(), artist))
}

/// Which pages of a playlist or of Liked Songs are read: all of a short list, otherwise a
/// random pick over the whole list, enough for [`MAX_PLAY`] songs.
fn offsets<R: RngExt + ?Sized>(total: u32, rng: &mut R) -> Vec<u32> {
    let mut pages: Vec<u32> = (0..total.div_ceil(PAGE)).collect();
    let wanted = (MAX_PLAY / PAGE as usize).min(pages.len());
    for i in 0..wanted {
        let other = rng.random_range(i..pages.len());
        pages.swap(i, other);
    }
    pages.truncate(wanted);
    pages.sort_unstable();
    pages.into_iter().map(|p| p * PAGE).collect()
}

/// One page of a playlist or of Liked Songs, and how long the whole list is.
async fn page(client: &Client, source: &Source, limit: u32, offset: u32) -> Result<(Vec<(String, String)>, u32)> {
    Ok(match source {
        Source::Playlist(id) => {
            let page = client.playlist_items(id, limit, offset).await?;
            (page.items.iter().filter_map(|i| entry(i.item.as_ref()?)).collect(), page.total)
        }
        _ => {
            let page = client.saved_tracks(limit, offset).await?;
            (page.items.iter().filter_map(|i| entry(&i.track)).collect(), page.total)
        }
    })
}

async fn read(client: &Client, source: Source) -> Result<Vec<(String, String)>> {
    let mut songs = Vec::new();
    match &source {
        Source::Songs(known) => return Ok(known.clone()),
        Source::Album(id) => loop {
            let page = client.album_tracks(id, PAGE, songs.len() as u32).await?;
            let more = page.next.is_some() && !page.items.is_empty();
            songs.extend(page.items.iter().filter_map(entry));
            if !more {
                break;
            }
        },
        Source::Playlist(_) | Source::Liked => {
            let (_, total) = page(client, &source, 1, 0).await?;
            // The offsets are made before the loop: the generator cannot cross an await.
            let wanted = offsets(total, &mut rand::rng());
            for offset in wanted {
                songs.extend(page(client, &source, PAGE, offset).await?.0);
            }
        }
    }
    Ok(songs)
}

/// Reads the songs, shuffles them and plays them in that order. Returns how many are played.
pub async fn play(client: &Client, source: Source) -> Result<usize> {
    let songs = read(client, source).await?;
    if songs.is_empty() {
        return Err(Error::InvalidInput("there is no song to shuffle".into()));
    }
    let artists: Vec<String> = songs.iter().map(|(_, a)| a.clone()).collect();
    let uris: Vec<String> = spread(&artists, &mut rand::rng()).into_iter().take(MAX_PLAY).map(|i| songs[i].0.clone()).collect();
    // Spotify's own shuffle would mix the order up again: off before the start, so it begins
    // with the first song, and again afterwards for a device that was asleep before. Neither
    // may fail a list that plays.
    let _ = client.set_shuffle(false, None).await;
    crate::queue_playlist::play_many(client, &uris).await?;
    let _ = client.set_shuffle(false, None).await;
    Ok(uris.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn artists(counts: &[(&str, usize)]) -> Vec<String> {
        counts.iter().flat_map(|(name, n)| std::iter::repeat_n((*name).to_owned(), *n)).collect()
    }

    fn repeats(list: &[String], order: &[usize]) -> usize {
        order.windows(2).filter(|w| list[w[0]] == list[w[1]]).count()
    }

    fn check(list: &[String]) -> Vec<usize> {
        let order = spread(list, &mut rand::rng());
        let mut sorted = order.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, (0..list.len()).collect::<Vec<_>>(), "every song once");
        order
    }

    #[test]
    fn one_artist_never_follows_itself_when_it_can_be_avoided() {
        for list in [
            artists(&[("a", 10), ("b", 3), ("c", 2), ("d", 1)]),
            artists(&[("a", 6), ("b", 5)]),
            artists(&[("a", 5), ("b", 2), ("c", 2)]),
            artists(&[("a", 40), ("b", 40), ("c", 20)]),
        ] {
            for _ in 0..200 {
                let order = check(&list);
                let biggest = list.iter().filter(|a| *a == "a").count();
                // More than half of one artist forces repeats, as few as there must be.
                let forced = (2 * biggest).saturating_sub(list.len() + 1);
                assert_eq!(repeats(&list, &order), forced, "{list:?} {order:?}");
            }
        }
    }

    #[test]
    fn an_artist_is_spread_over_the_whole_list() {
        let mut list = artists(&[("a", 5)]);
        list.extend((0..95).map(|i| format!("other {i}")));
        for _ in 0..100 {
            let order = check(&list);
            let places: Vec<usize> = order.iter().enumerate().filter(|(_, s)| list[**s] == "a").map(|(i, _)| i).collect();
            assert!(places[0] < 40 && places[4] >= 60, "{places:?}");
        }
    }

    #[test]
    fn a_long_list_is_sampled_in_a_few_pages() {
        let mut rng = rand::rng();
        assert_eq!(offsets(0, &mut rng), Vec::<u32>::new());
        assert_eq!(offsets(120, &mut rng), [0, 50, 100], "a short list is read whole");
        let wanted = offsets(5000, &mut rng);
        assert_eq!(wanted.len(), 10);
        assert!(wanted.windows(2).all(|w| w[0] < w[1]) && wanted.iter().all(|o| o % PAGE == 0 && *o < 5000), "{wanted:?}");
    }

    #[test]
    fn names_are_compared_without_case_and_short_lists_work() {
        let list = vec!["Band".to_owned(), "band ".to_owned(), "Other".to_owned()];
        let order = check(&list);
        assert_eq!(list[order[1]], "Other");
        assert!(check(&[]).is_empty());
        assert_eq!(check(&artists(&[("a", 3)])).len(), 3);
    }
}
