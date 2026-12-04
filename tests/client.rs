//! Exercises the client against a scripted local HTTP server.

use std::sync::{Arc, Mutex};

use cr1tify::{
    Client, Error, PlayTarget, RepeatMode, Session,
    auth::{Token, now_secs},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

/// Replies to each incoming request with the next scripted `(status, body)`
/// and records the raw requests.
async fn mock_server(script: Vec<(u16, &'static str)>) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let seen_task = seen.clone();
    tokio::spawn(async move {
        for (status, body) in script {
            let (mut s, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 16384];
            let n = s.read(&mut buf).await.unwrap();
            seen_task.lock().unwrap().push(String::from_utf8_lossy(&buf[..n]).into_owned());
            let resp = format!(
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            s.write_all(resp.as_bytes()).await.unwrap();
            let _ = s.shutdown().await;
        }
    });
    (format!("http://{addr}"), seen)
}

fn session(expires_in: i64) -> Session {
    Session {
        client_id: "cid".into(),
        redirect_uri: "http://127.0.0.1:8888/callback".into(),
        token: Token {
            access_token: "old".into(),
            refresh_token: Some("rt".into()),
            expires_at: (now_secs() as i64 + expires_in) as u64,
            scope: String::new(),
        },
    }
}

#[tokio::test]
async fn me_sends_bearer_token_and_parses() {
    let (base, seen) = mock_server(vec![(200, r#"{"id":"u1","display_name":"Pascal"}"#)]).await;
    let client = Client::new(session(3600), None).with_base_urls(base.clone(), format!("{base}/token"));
    let me = client.me().await.unwrap();
    assert_eq!(me.id, "u1");
    let req = seen.lock().unwrap()[0].to_lowercase();
    assert!(req.starts_with("get /me "));
    assert!(req.contains("authorization: bearer old"));
}

#[tokio::test]
async fn expired_token_is_refreshed_before_request() {
    let (base, seen) = mock_server(vec![
        (200, r#"{"access_token":"new","expires_in":3600}"#),
        (200, r#"{"id":"u1"}"#),
    ])
    .await;
    let client = Client::new(session(-10), None).with_base_urls(base.clone(), format!("{base}/token"));
    client.me().await.unwrap();
    let seen = seen.lock().unwrap();
    assert!(seen[0].starts_with("POST /token"));
    assert!(seen[0].contains("grant_type=refresh_token"));
    assert!(seen[1].to_lowercase().contains("authorization: bearer new"));
}

#[tokio::test]
async fn unauthorized_triggers_one_refresh_and_retry() {
    let (base, seen) = mock_server(vec![
        (401, r#"{"error":{"status":401,"message":"The access token expired"}}"#),
        (200, r#"{"access_token":"new","expires_in":3600}"#),
        (200, r#"{"id":"u1"}"#),
    ])
    .await;
    let client = Client::new(session(3600), None).with_base_urls(base.clone(), format!("{base}/token"));
    assert_eq!(client.me().await.unwrap().id, "u1");
    assert_eq!(seen.lock().unwrap().len(), 3);
}

#[tokio::test]
async fn no_playback_is_none_on_204() {
    let (base, _) = mock_server(vec![(204, "")]).await;
    let client = Client::new(session(3600), None).with_base_urls(base.clone(), format!("{base}/token"));
    assert!(client.playback_state().await.unwrap().is_none());
}

#[tokio::test]
async fn api_error_message_is_surfaced() {
    let (base, _) = mock_server(vec![(
        404,
        r#"{"error":{"status":404,"message":"Player command failed: No active device found","reason":"NO_ACTIVE_DEVICE"}}"#,
    )])
    .await;
    let client = Client::new(session(3600), None).with_base_urls(base.clone(), format!("{base}/token"));
    match client.play(PlayTarget::Resume, None).await {
        Err(Error::Api { status, message }) => {
            assert_eq!(status, 404);
            assert!(message.contains("No active device"));
        }
        other => panic!("unexpected: {other:?}"),
    }
}

#[tokio::test]
async fn bodyless_put_and_post_send_content_length_zero() {
    let (base, seen) = mock_server(vec![(204, ""), (204, "")]).await;
    let client = Client::new(session(3600), None).with_base_urls(base.clone(), format!("{base}/token"));
    client.pause(None).await.unwrap();
    client.next(None).await.unwrap();
    for req in seen.lock().unwrap().iter() {
        assert!(req.to_lowercase().contains("content-length: 0"), "missing header in: {req}");
    }
}

#[tokio::test]
async fn volume_seek_shuffle_repeat_build_the_right_requests() {
    let (base, seen) = mock_server(vec![(204, ""), (204, ""), (204, ""), (204, "")]).await;
    let client = Client::new(session(3600), None).with_base_urls(base.clone(), format!("{base}/token"));
    client.set_volume(150, None).await.unwrap(); // clamped
    client.seek(90_000, Some("d1")).await.unwrap();
    client.set_shuffle(true, None).await.unwrap();
    client.set_repeat(RepeatMode::Context, None).await.unwrap();
    let seen = seen.lock().unwrap();
    assert!(seen[0].starts_with("PUT /me/player/volume?volume_percent=100 "));
    assert!(seen[1].starts_with("PUT /me/player/seek?position_ms=90000&device_id=d1 "));
    assert!(seen[2].starts_with("PUT /me/player/shuffle?state=true "));
    assert!(seen[3].starts_with("PUT /me/player/repeat?state=context "));
}

#[tokio::test]
async fn queue_saved_and_playlist_items_hit_the_right_endpoints() {
    let (base, seen) = mock_server(vec![
        (200, r#"{"currently_playing":{"name":"Now","uri":"u"},"queue":[{"name":"Next","uri":"u2"}]}"#),
        (204, ""),
        (200, r#"{"items":[{"added_at":"x","track":{"name":"Liked","uri":"u"}}],"total":1}"#),
        (200, r#"{"items":[{"item":{"name":"P1","uri":"u"}}],"total":1}"#),
    ])
    .await;
    let client = Client::new(session(3600), None).with_base_urls(base.clone(), format!("{base}/token"));

    let q = client.queue().await.unwrap();
    assert_eq!(q.queue[0].name, "Next");
    client.add_to_queue("spotify:track:abc", None).await.unwrap();
    let saved = client.saved_tracks(5, 10).await.unwrap();
    assert_eq!(saved.items[0].track.name, "Liked");
    let items = client.playlist_items("pl1", 3, 0).await.unwrap();
    assert_eq!(items.items[0].item.as_ref().unwrap().name, "P1");

    let seen = seen.lock().unwrap();
    assert!(seen[0].starts_with("GET /me/player/queue "));
    assert!(seen[1].starts_with("POST /me/player/queue?uri=spotify%3Atrack%3Aabc "));
    assert!(seen[2].starts_with("GET /me/tracks?limit=5&offset=10 "));
    assert!(seen[3].starts_with("GET /playlists/pl1/items?limit=3&offset=0 "));
}

#[tokio::test]
async fn library_and_playlist_editing_build_the_right_requests() {
    let (base, seen) = mock_server(vec![
        (200, ""),
        (200, ""),
        (200, "[true,false]"),
        (201, r#"{"id":"np","name":"Test","uri":"spotify:playlist:np"}"#),
        (201, r#"{"snapshot_id":"s"}"#),
        (200, r#"{"snapshot_id":"s"}"#),
        (200, ""),
    ])
    .await;
    let client = Client::new(session(3600), None).with_base_urls(base.clone(), format!("{base}/token"));
    let uris = vec!["spotify:track:a".to_string(), "spotify:track:b".to_string()];

    client.save_to_library(&uris).await.unwrap();
    client.remove_from_library(&uris).await.unwrap();
    assert_eq!(client.in_library(&uris).await.unwrap(), vec![true, false]);
    let p = client.create_playlist("Test", false, Some("d")).await.unwrap();
    assert_eq!(p.uri, "spotify:playlist:np");
    client.playlist_add("np", &uris).await.unwrap();
    client.playlist_remove("np", &uris[..1]).await.unwrap();
    client.delete_playlist("np").await.unwrap();

    let seen = seen.lock().unwrap();
    assert!(seen[6].starts_with("DELETE /me/library?uris=spotify%3Aplaylist%3Anp "));
    assert!(seen[0].starts_with("PUT /me/library?uris=spotify%3Atrack%3Aa%2Cspotify%3Atrack%3Ab "));
    assert!(seen[1].starts_with("DELETE /me/library?uris="));
    assert!(seen[2].starts_with("GET /me/library/contains?uris="));
    assert!(seen[3].starts_with("POST /me/playlists "));
    assert!(seen[3].contains(r#""name":"Test""#) && seen[3].contains(r#""public":false"#));
    assert!(seen[4].starts_with("POST /playlists/np/items "));
    assert!(seen[4].contains(r#"{"uris":["spotify:track:a","spotify:track:b"]}"#));
    assert!(seen[5].starts_with("DELETE /playlists/np/items "));
    assert!(seen[5].contains(r#"{"items":[{"uri":"spotify:track:a"}]}"#));
}

#[tokio::test]
async fn library_calls_are_chunked_to_40_uris() {
    let (base, seen) = mock_server(vec![(200, ""), (200, "")]).await;
    let client = Client::new(session(3600), None).with_base_urls(base.clone(), format!("{base}/token"));
    let uris: Vec<String> = (0..45).map(|i| format!("spotify:track:t{i}")).collect();
    client.save_to_library(&uris).await.unwrap();
    assert_eq!(seen.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn albums_and_followed_artists_use_the_right_endpoints() {
    let (base, seen) = mock_server(vec![
        (200, r#"{"items":[{"added_at":"x","album":{"name":"Starfire","uri":"spotify:album:1"}}],"total":1}"#),
        (200, r#"{"items":[{"name":"T1","uri":"spotify:track:t1","duration_ms":1000}],"total":1}"#),
        (200, r#"{"artists":{"items":[{"name":"A","uri":"spotify:artist:a"}],"total":2,"cursors":{"after":"cur"}}}"#),
        (200, r#"{"artists":{"items":[{"name":"B","uri":"spotify:artist:b"}],"total":2,"cursors":{"after":null}}}"#),
    ])
    .await;
    let client = Client::new(session(3600), None).with_base_urls(base.clone(), format!("{base}/token"));

    assert_eq!(client.saved_albums(5, 10).await.unwrap().items[0].album.name, "Starfire");
    assert_eq!(client.album_tracks("alb1", 20, 0).await.unwrap().items[0].name, "T1");
    let first = client.followed_artists(1, None).await.unwrap();
    assert_eq!(first.next_cursor(), Some("cur"));
    let second = client.followed_artists(1, first.next_cursor()).await.unwrap();
    assert_eq!(second.next_cursor(), None);

    let seen = seen.lock().unwrap();
    assert!(seen[0].starts_with("GET /me/albums?limit=5&offset=10 "));
    assert!(seen[1].starts_with("GET /albums/alb1/tracks?limit=20&offset=0 "));
    assert!(seen[2].starts_with("GET /me/following?type=artist&limit=1 "));
    assert!(seen[3].starts_with("GET /me/following?type=artist&limit=1&after=cur "));
}

#[tokio::test]
async fn playlist_move_and_update_build_the_right_requests() {
    let (base, seen) = mock_server(vec![(200, ""), (200, ""), (200, ""), (200, "")]).await;
    let client = Client::new(session(3600), None).with_base_urls(base.clone(), format!("{base}/token"));

    client.playlist_move("p", 4, 1).await.unwrap(); // up
    client.playlist_move("p", 1, 4).await.unwrap(); // down
    client.playlist_move("p", 2, 2).await.unwrap(); // no-op, no request
    client.update_playlist("p", Some("New"), None, Some(true)).await.unwrap();

    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 3);
    assert!(seen[0].starts_with("PUT /playlists/p/items "));
    assert!(seen[0].contains(r#""range_start":4"#) && seen[0].contains(r#""insert_before":1"#));
    assert!(seen[1].contains(r#""range_start":1"#) && seen[1].contains(r#""insert_before":5"#));
    assert!(seen[2].starts_with("PUT /playlists/p "));
    assert!(seen[2].contains(r#""name":"New""#) && seen[2].contains(r#""public":true"#));
    assert!(!seen[2].contains("description"));
}

#[tokio::test]
async fn shows_and_episodes_use_the_right_endpoints() {
    let (base, seen) = mock_server(vec![
        (200, r#"{"items":[{"show":{"name":"Podcast","uri":"spotify:show:s"}}],"total":1}"#),
        (200, r#"{"items":[{"name":"Ep","uri":"spotify:episode:e","duration_ms":1000}],"total":1}"#),
    ])
    .await;
    let client = Client::new(session(3600), None).with_base_urls(base.clone(), format!("{base}/token"));
    assert_eq!(client.saved_shows(5, 0).await.unwrap().items[0].show.name, "Podcast");
    assert_eq!(client.show_episodes("s", 3, 0).await.unwrap().items[0].name, "Ep");
    let seen = seen.lock().unwrap();
    assert!(seen[0].starts_with("GET /me/shows?limit=5&offset=0 "));
    assert!(seen[1].starts_with("GET /shows/s/episodes?limit=3&offset=0 "));
}

#[tokio::test]
async fn insufficient_scope_hints_at_relogin() {
    let (base, _) = mock_server(vec![(403, r#"{"error":{"status":403,"message":"Insufficient client scope"}}"#)]).await;
    let client = Client::new(session(3600), None).with_base_urls(base.clone(), format!("{base}/token"));
    let err = client.saved_tracks(1, 0).await.unwrap_err().to_string();
    assert!(err.contains("Insufficient client scope"));
    assert!(err.contains("cr1tify login"));
}

#[tokio::test]
async fn play_context_at_a_track_sends_an_offset() {
    let (base, seen) = mock_server(vec![(204, "")]).await;
    let client = Client::new(session(3600), None).with_base_urls(base.clone(), format!("{base}/token"));
    client
        .play(
            PlayTarget::ContextAt {
                context_uri: "spotify:album:al".into(),
                track_uri: "spotify:track:tr".into(),
            },
            None,
        )
        .await
        .unwrap();
    let req = seen.lock().unwrap()[0].clone();
    assert!(req.contains(r#""context_uri":"spotify:album:al""#));
    assert!(req.contains(r#""offset":{"uri":"spotify:track:tr"}"#));
}

#[tokio::test]
async fn transfer_playback_sends_device_ids() {
    let (base, seen) = mock_server(vec![(204, "")]).await;
    let client = Client::new(session(3600), None).with_base_urls(base.clone(), format!("{base}/token"));
    client.transfer_playback("dev9", true).await.unwrap();
    let req = seen.lock().unwrap()[0].clone();
    assert!(req.starts_with("PUT /me/player "));
    assert!(req.contains(r#""device_ids":["dev9"]"#) && req.contains(r#""play":true"#));
}

#[tokio::test]
async fn play_uris_sends_json_body_and_device() {
    let (base, seen) = mock_server(vec![(204, "")]).await;
    let client = Client::new(session(3600), None).with_base_urls(base.clone(), format!("{base}/token"));
    client
        .play(PlayTarget::Uris(vec!["spotify:track:1".into()]), Some("dev1"))
        .await
        .unwrap();
    let req = seen.lock().unwrap()[0].clone();
    assert!(req.starts_with("PUT /me/player/play?device_id=dev1 "));
    assert!(req.contains(r#"{"uris":["spotify:track:1"]}"#));
}

const NO_DEVICE: &str = r#"{"error":{"status":404,"message":"Player command failed: No active device found","reason":"NO_ACTIVE_DEVICE"}}"#;

#[tokio::test]
async fn play_falls_back_to_the_set_device_when_none_is_active() {
    let (base, seen) = mock_server(vec![(404, NO_DEVICE), (204, "")]).await;
    let client = Client::new(session(3600), None).with_base_urls(base.clone(), format!("{base}/token"));
    client.set_fallback_device(Some("builtin1".into()));
    client
        .play(PlayTarget::Uris(vec!["spotify:track:t".into()]), None)
        .await
        .unwrap();
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    assert!(!seen[0].contains("device_id"));
    assert!(seen[1].starts_with("PUT /me/player/play?device_id=builtin1 "), "{}", seen[1]);
    // The body is sent again.
    assert!(seen[1].contains(r#""uris":["spotify:track:t"]"#));
}

#[tokio::test]
async fn play_without_a_fallback_or_with_a_chosen_device_does_not_retry() {
    let (base, seen) = mock_server(vec![(404, NO_DEVICE)]).await;
    let client = Client::new(session(3600), None).with_base_urls(base.clone(), format!("{base}/token"));
    assert!(client.play(PlayTarget::Resume, None).await.is_err());
    assert_eq!(seen.lock().unwrap().len(), 1);

    let (base, seen) = mock_server(vec![(404, NO_DEVICE)]).await;
    let client = Client::new(session(3600), None).with_base_urls(base.clone(), format!("{base}/token"));
    client.set_fallback_device(Some("builtin1".into()));
    assert!(client.play(PlayTarget::Resume, Some("other")).await.is_err());
    assert_eq!(seen.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn playlist_add_at_sends_the_position() {
    let (base, seen) = mock_server(vec![(200, r#"{"snapshot_id":"s"}"#)]).await;
    let client = Client::new(session(3600), None).with_base_urls(base.clone(), format!("{base}/token"));

    client.playlist_add_at("p", "spotify:track:a", 3).await.unwrap();

    let seen = seen.lock().unwrap();
    assert!(seen[0].starts_with("POST /playlists/p/items "));
    assert!(seen[0].contains(r#""position":3"#) && seen[0].contains(r#""uris":["spotify:track:a"]"#));
}

#[tokio::test]
async fn a_mirror_of_a_list_by_spotify_is_made_once_updated_and_made_again_when_deleted() {
    use cr1tify::spotify_site;
    let uris = vec!["spotify:track:1".to_owned(), "spotify:track:2".to_owned()];

    // First run: the mirror is made and filled.
    let (own_base, own_seen) = mock_server(vec![(200, r#"{"id":"mine1","name":"Mixtape 1 (Cr1TiFy)"}"#), (200, "{}")]).await;
    let own = Client::new(session(3600), None).with_base_urls(own_base.clone(), format!("{own_base}/token"));
    let made = spotify_site::mirror(&own, "Mixtape 1", &uris, None).await.unwrap();
    assert_eq!(made, spotify_site::Mirrored { id: "mine1".into(), created: true });
    let seen = own_seen.lock().unwrap().clone();
    assert!(seen[0].starts_with("POST /me/playlists") && seen[0].contains("Mixtape 1 (Cr1TiFy)"));
    assert!(seen[1].starts_with("POST /playlists/mine1/items"));

    // Second run: the same playlist is replaced, nothing new is made.
    let (own_base, own_seen) = mock_server(vec![(200, "{}")]).await;
    let own = Client::new(session(3600), None).with_base_urls(own_base.clone(), format!("{own_base}/token"));
    let again = spotify_site::mirror(&own, "Mixtape 1", &uris, Some("mine1")).await.unwrap();
    assert_eq!(again, spotify_site::Mirrored { id: "mine1".into(), created: false });
    assert!(own_seen.lock().unwrap()[0].starts_with("PUT /playlists/mine1/items"));

    // The user deleted the mirror: it is made again under a new id.
    let (own_base, _) = mock_server(vec![(404, r#"{"error":{"message":"Not found"}}"#), (200, r#"{"id":"mine2","name":"x"}"#), (200, "{}")]).await;
    let own = Client::new(session(3600), None).with_base_urls(own_base.clone(), format!("{own_base}/token"));
    let remade = spotify_site::mirror(&own, "Mixtape 1", &uris, Some("mine1")).await.unwrap();
    assert_eq!(remade, spotify_site::Mirrored { id: "mine2".into(), created: true });

    // No songs is an error, not an empty mirror.
    assert!(spotify_site::mirror(&own, "Mixtape 1", &[], Some("mine2")).await.is_err());
}

#[tokio::test]
async fn a_copy_of_the_day_is_a_new_private_playlist_with_the_songs() {
    use cr1tify::spotify_site;
    let (base, seen) = mock_server(vec![(200, r#"{"id":"copy1","name":"Release Radar 2026-12-03"}"#), (200, "{}")]).await;
    let own = Client::new(session(3600), None).with_base_urls(base.clone(), format!("{base}/token"));
    let id = spotify_site::save_copy(&own, "Release Radar 2026-12-03", &["spotify:track:1".to_owned()]).await.unwrap();
    assert_eq!(id, "copy1");
    let seen = seen.lock().unwrap();
    assert!(seen[0].starts_with("POST /me/playlists") && seen[0].contains("Release Radar 2026-12-03"));
    assert!(seen[1].starts_with("POST /playlists/copy1/items") && seen[1].contains("spotify:track:1"));
}

fn uris(n: usize) -> Vec<String> {
    (0..n).map(|i| format!("spotify:track:t{i}")).collect()
}

#[tokio::test]
async fn a_short_list_is_played_directly() {
    use cr1tify::queue_playlist::play_many;
    let (base, seen) = mock_server(vec![(204, "")]).await;
    let client = Client::new(session(3600), None).with_base_urls(base.clone(), format!("{base}/token"));
    play_many(&client, &uris(100)).await.unwrap();
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    assert!(seen[0].starts_with("PUT /me/player/play") && seen[0].contains("spotify:track:t99"));
}

#[tokio::test]
async fn a_long_list_fills_the_queue_playlist_in_order() {
    use cr1tify::queue_playlist::fill;
    let (base, seen) = mock_server(vec![(200, "{}"), (200, "{}")]).await;
    let client = Client::new(session(3600), None).with_base_urls(base.clone(), format!("{base}/token"));
    let id = fill(&client, &uris(101), Some("old1")).await.unwrap();
    assert_eq!(id, "old1");
    let seen = seen.lock().unwrap();
    assert!(seen[0].starts_with("PUT /playlists/old1/items") && seen[0].contains("spotify:track:t99") && !seen[0].contains("spotify:track:t100"));
    assert!(seen[1].starts_with("POST /playlists/old1/items") && seen[1].contains("spotify:track:t100"));
}

#[tokio::test]
async fn a_deleted_queue_playlist_is_made_again() {
    use cr1tify::queue_playlist::fill;
    let (base, seen) = mock_server(vec![(404, r#"{"error":{"status":404,"message":"Not found"}}"#), (200, r#"{"id":"new1","name":"Cr1TiFy queue (temporary)"}"#), (200, "{}")]).await;
    let client = Client::new(session(3600), None).with_base_urls(base.clone(), format!("{base}/token"));
    let id = fill(&client, &uris(3), Some("gone")).await.unwrap();
    assert_eq!(id, "new1");
    let seen = seen.lock().unwrap();
    assert!(seen[0].starts_with("PUT /playlists/gone/items"));
    assert!(seen[1].starts_with("POST /me/playlists") && seen[1].contains("Cr1TiFy queue (temporary)") && seen[1].contains("\"public\":false"));
    assert!(seen[2].starts_with("PUT /playlists/new1/items") && seen[2].contains("spotify:track:t2"));
}

#[tokio::test]
async fn a_smart_playlist_is_made_once_named_after_its_rule_and_only_gets_tracks() {
    use cr1tify::smart::{Rule, refresh};
    let (base, seen) = mock_server(vec![(200, r#"{"id":"smart1","name":"x"}"#), (200, "{}")]).await;
    let client = Client::new(session(3600), None).with_base_urls(base.clone(), format!("{base}/token"));
    let rule = Rule::new("r1".into(), "Band favorites".into());
    let uris = vec!["spotify:track:t1".to_owned(), "spotify:episode:e1".to_owned(), "spotify:track:t2".to_owned()];
    assert_eq!(refresh(&client, &rule, &uris).await.unwrap(), "smart1");
    let seen = seen.lock().unwrap();
    assert!(seen[0].starts_with("POST /me/playlists") && seen[0].contains("Band favorites (Cr1TiFy)") && seen[0].contains("\"public\":false"));
    assert!(seen[1].starts_with("PUT /playlists/smart1/items") && seen[1].contains("spotify:track:t2") && !seen[1].contains("episode"));
}

#[tokio::test]
async fn a_smart_playlist_with_no_songs_writes_nothing() {
    use cr1tify::smart::{Rule, refresh};
    let (base, seen) = mock_server(vec![]).await;
    let client = Client::new(session(3600), None).with_base_urls(base.clone(), format!("{base}/token"));
    let mut rule = Rule::new("r1".into(), "Empty".into());
    rule.playlist = Some("mine".into());
    assert!(refresh(&client, &rule, &[]).await.is_err());
    assert!(seen.lock().unwrap().is_empty(), "the playlist is not wiped");
}
