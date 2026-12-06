//! A cover for a playlist made of the covers of its albums: three by three (two by two when
//! there are fewer than nine albums), the albums with the most songs first. Spotify shows a two
//! by two picture of the first four albums by itself, so this is the fuller one.

use image::{RgbImage, codecs::jpeg::JpegEncoder, imageops};

use crate::{
    client::Client,
    error::{Error, Result},
    models::{Track, pick_image},
};

const SIDE: u32 = 640;
const PAGE: u32 = 50;
/// How many songs of a playlist are looked at.
const MAX_READ: u32 = 500;
/// Spotify takes at most this much, counted as Base64 text.
const MAX_UPLOAD: usize = 256 * 1024;

/// The cover addresses to use, the albums with the most songs first (ties: the earlier one).
/// Nine or four of them, or none when the playlist has fewer than four albums.
pub fn pick<'a>(tracks: impl IntoIterator<Item = &'a Track>) -> Vec<String> {
    let mut albums: Vec<(String, usize)> = Vec::new();
    for track in tracks {
        let Some(url) = track.album.as_ref().and_then(|a| pick_image(&a.images, SIDE / 3)).map(|i| i.url.clone()) else { continue };
        match albums.iter_mut().find(|(known, _)| *known == url) {
            Some((_, count)) => *count += 1,
            None => albums.push((url, 1)),
        }
    }
    // A stable sort keeps the order of the playlist among albums with the same count.
    albums.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    let keep = match albums.len() {
        9.. => 9,
        4.. => 4,
        _ => 0,
    };
    albums.into_iter().take(keep).map(|(url, _)| url).collect()
}

/// Puts four or nine pictures (JPEG or PNG) into one square JPEG that Spotify accepts.
pub fn compose(pictures: &[Vec<u8>]) -> Result<Vec<u8>> {
    let n: u32 = if pictures.len() >= 9 { 3 } else { 2 };
    if pictures.len() < (n * n) as usize {
        return Err(Error::InvalidInput("a cover needs at least four albums".into()));
    }
    let mut canvas = RgbImage::new(SIDE, SIDE);
    for (i, bytes) in pictures.iter().take((n * n) as usize).enumerate() {
        let (col, row) = (i as u32 % n, i as u32 / n);
        let (x, y) = (col * SIDE / n, row * SIDE / n);
        let (w, h) = ((col + 1) * SIDE / n - x, (row + 1) * SIDE / n - y);
        let picture = image::load_from_memory(bytes).map_err(|e| Error::InvalidInput(format!("a cover could not be read: {e}")))?;
        let tile = picture.resize_to_fill(w, h, imageops::FilterType::Triangle).to_rgb8();
        imageops::replace(&mut canvas, &tile, i64::from(x), i64::from(y));
    }
    for quality in [90, 80, 70, 55, 40] {
        let mut jpeg = Vec::new();
        JpegEncoder::new_with_quality(&mut jpeg, quality).encode_image(&canvas).map_err(|e| Error::InvalidInput(format!("the cover could not be written: {e}")))?;
        if jpeg.len().div_ceil(3) * 4 <= MAX_UPLOAD {
            return Ok(jpeg);
        }
    }
    Err(Error::InvalidInput("the cover is too large for Spotify".into()))
}

/// Makes the cover of the playlist from its songs and uploads it. Returns how many albums are
/// on it. Needs the `ugc-image-upload` permission.
pub async fn apply(client: &Client, playlist_id: &str) -> Result<usize> {
    let mut tracks = Vec::new();
    let mut offset = 0;
    loop {
        let page = client.playlist_items(playlist_id, PAGE, offset).await?;
        let more = page.next.is_some() && !page.items.is_empty();
        offset += page.items.len() as u32;
        tracks.extend(page.items.into_iter().filter_map(|i| i.item));
        if !more || offset >= MAX_READ {
            break;
        }
    }
    let urls = pick(&tracks);
    if urls.is_empty() {
        return Err(Error::InvalidInput("a cover needs songs from at least four albums".into()));
    }
    let mut pictures = Vec::new();
    for url in &urls {
        pictures.push(client.download_image(url).await?);
    }
    client.set_playlist_cover(playlist_id, &compose(&pictures)?).await?;
    Ok(urls.len())
}

/// Whether an upload failed because the login does not allow it yet.
pub fn needs_permission(error: &Error) -> bool {
    matches!(error, Error::Api { status: 401 | 403, .. })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(album: &str) -> Track {
        serde_json::from_value(serde_json::json!({
            "name": "n", "uri": "spotify:track:x", "duration_ms": 1,
            "album": { "name": album, "images": [{ "url": album, "width": 300 }] }
        }))
        .unwrap()
    }

    fn png(color: [u8; 3]) -> Vec<u8> {
        let mut bytes = std::io::Cursor::new(Vec::new());
        RgbImage::from_pixel(8, 8, image::Rgb(color)).write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        bytes.into_inner()
    }

    #[test]
    fn the_albums_with_the_most_songs_come_first() {
        let names = ["a", "b", "c", "c", "d", "e", "c", "e"];
        let tracks: Vec<Track> = names.iter().map(|n| track(n)).collect();
        assert_eq!(pick(&tracks), ["c", "e", "a", "b"], "four of fewer than nine albums");
        let many: Vec<Track> = (0..12).map(|i| track(&i.to_string())).collect();
        assert_eq!(pick(&many).len(), 9);
        assert!(pick(&many[..3]).is_empty());
    }

    #[test]
    fn the_cover_is_a_square_jpeg_with_the_pictures_in_order() {
        let pictures = vec![png([255, 0, 0]), png([0, 255, 0]), png([0, 0, 255]), png([255, 255, 255])];
        let jpeg = compose(&pictures).unwrap();
        let cover = image::load_from_memory(&jpeg).unwrap().to_rgb8();
        assert_eq!(cover.dimensions(), (SIDE, SIDE));
        let at = |x, y| cover.get_pixel(x, y).0;
        assert!(at(100, 100)[0] > 200 && at(100, 100)[1] < 60);
        assert!(at(500, 100)[1] > 200 && at(100, 500)[2] > 200);
        assert!(at(500, 500).iter().all(|c| *c > 200));
        assert!(compose(&pictures[..3]).is_err());
    }
}
