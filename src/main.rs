use clap::{CommandFactory, Parser, Subcommand};
use clap_complete::Shell;
use cr1tify::{
    Client, Error, PlayTarget, Result, SearchType, SessionStore,
    auth::{self, DEFAULT_REDIRECT_URI, DEFAULT_SCOPES},
    models::{self, RepeatMode, format_duration, parse_position, parse_spotify_id, spotify_uri},
};

#[derive(Parser)]
#[command(name = "cr1tify", version, about = "A small Spotify client")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Log in via the browser (OAuth with PKCE)
    Login {
        /// Client ID of your app from the Spotify Developer Dashboard
        #[arg(long, env = "CR1TIFY_CLIENT_ID")]
        client_id: String,
        /// Must match a redirect URI registered for your app
        #[arg(long, default_value = DEFAULT_REDIRECT_URI)]
        redirect_uri: String,
    },
    /// Delete the saved session
    Logout,
    /// Open the interactive terminal UI
    Tui,
    /// Print a shell completion script (bash, zsh, fish, powershell, elvish)
    Completions { shell: Shell },
    /// Show the logged in user
    Whoami,
    /// Search for tracks, albums, artists or playlists
    Search {
        query: String,
        /// track, album, artist or playlist
        #[arg(short = 't', long = "type", default_value = "track")]
        kind: String,
        #[arg(short, long, default_value_t = 10)]
        limit: u32,
    },
    /// List your playlists
    Playlists {
        #[arg(short, long, default_value_t = 20)]
        limit: u32,
    },
    /// Show the tracks of a playlist (URI, URL or ID)
    Playlist {
        playlist: String,
        #[arg(short, long, default_value_t = 20)]
        limit: u32,
    },
    /// Create a new playlist (private unless --public)
    PlaylistCreate {
        name: String,
        #[arg(long)]
        public: bool,
        #[arg(long)]
        description: Option<String>,
    },
    /// Move a track inside a playlist you own (positions start at 1, as shown by `playlist`)
    PlaylistMove {
        playlist: String,
        /// Current position of the track
        from: u32,
        /// Position it should have afterwards
        to: u32,
    },
    /// Change the name, description or visibility of a playlist you own
    PlaylistEdit {
        playlist: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        description: Option<String>,
        /// true or false
        #[arg(long)]
        public: Option<bool>,
    },
    /// Remove a playlist from your library (others who follow it keep it)
    PlaylistDelete { playlist: String },
    /// Add tracks (URI, URL or ID) to a playlist you own
    PlaylistAdd {
        playlist: String,
        #[arg(required = true)]
        tracks: Vec<String>,
    },
    /// Remove tracks (URI, URL or ID) from a playlist you own
    PlaylistRemove {
        playlist: String,
        #[arg(required = true)]
        tracks: Vec<String>,
    },
    /// List the songs a playlist has more than once, and with --remove take out the extra copies
    PlaylistDuplicates {
        playlist: String,
        /// Remove the extra copies of exact duplicates (the first one stays where it is)
        #[arg(long)]
        remove: bool,
    },
    /// Add tracks to your Liked Songs, or the current track if none are given
    Like { tracks: Vec<String> },
    /// Remove tracks from your Liked Songs, or the current track if none are given
    Unlike { tracks: Vec<String> },
    /// List your saved albums
    Albums {
        #[arg(short, long, default_value_t = 20)]
        limit: u32,
    },
    /// Show the tracks of an album (URI, URL or ID)
    Album {
        album: String,
        #[arg(short, long, default_value_t = 50)]
        limit: u32,
    },
    /// Save albums (URI, URL or ID) to your library
    AlbumSave {
        #[arg(required = true)]
        albums: Vec<String>,
    },
    /// Remove albums (URI, URL or ID) from your library
    AlbumRemove {
        #[arg(required = true)]
        albums: Vec<String>,
    },
    /// List your saved podcast shows
    Shows {
        #[arg(short, long, default_value_t = 20)]
        limit: u32,
    },
    /// Show the newest episodes of a podcast (URI, URL or ID)
    Show {
        show: String,
        #[arg(short, long, default_value_t = 10)]
        limit: u32,
    },
    /// List the artists you follow
    Artists {
        #[arg(short, long, default_value_t = 20)]
        limit: u32,
    },
    /// Follow artists (URI, URL or ID)
    Follow {
        #[arg(required = true)]
        artists: Vec<String>,
    },
    /// Unfollow artists (URI, URL or ID)
    Unfollow {
        #[arg(required = true)]
        artists: Vec<String>,
    },
    /// Show your saved (liked) tracks
    Saved {
        #[arg(short, long, default_value_t = 20)]
        limit: u32,
    },
    /// Show the play queue, or add a track to it
    Queue {
        #[command(subcommand)]
        action: Option<QueueAction>,
    },
    /// Show what is playing right now
    Status,
    /// List available playback devices
    Devices,
    /// Move playback to another device (ID or name, see `devices`)
    Transfer {
        device: String,
        /// Start playing on the new device even if playback was paused (playing music always continues)
        #[arg(long)]
        play: bool,
    },
    /// Resume playback, or play track or episode URIs, or an album/artist/playlist/show URI
    Play {
        uris: Vec<String>,
        /// With an album or playlist URI: start at this track (URI, URL or ID)
        #[arg(long)]
        from: Option<String>,
        #[arg(long)]
        device: Option<String>,
    },
    Pause {
        #[arg(long)]
        device: Option<String>,
    },
    Next {
        #[arg(long)]
        device: Option<String>,
    },
    Prev {
        #[arg(long)]
        device: Option<String>,
    },
    /// Set the volume (0 to 100)
    Volume {
        #[arg(value_parser = clap::value_parser!(u8).range(0..=100))]
        percent: u8,
        #[arg(long)]
        device: Option<String>,
    },
    /// Jump to a position in the current track, e.g. 90, 1:30 or 1:02:03
    Seek {
        position: String,
        #[arg(long)]
        device: Option<String>,
    },
    /// Turn shuffle on or off
    Shuffle {
        #[arg(value_enum)]
        state: OnOff,
        #[arg(long)]
        device: Option<String>,
    },
    /// Set repeat mode: off, track or context
    Repeat {
        mode: RepeatMode,
        #[arg(long)]
        device: Option<String>,
    },
}

#[derive(Subcommand)]
enum QueueAction {
    /// Add a track (URI, URL or ID) to the end of the queue. This cannot be undone via the API.
    Add {
        track: String,
        #[arg(long)]
        device: Option<String>,
    },
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum OnOff {
    On,
    Off,
}

#[tokio::main]
async fn main() {
    if let Err(e) = run(Cli::parse()).await {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

async fn run(cli: Cli) -> Result<()> {
    match cli.command {
        Command::Login {
            client_id,
            redirect_uri,
        } => login(&client_id, &redirect_uri).await,
        Command::Logout => {
            let store = SessionStore::open_default()?;
            if store.delete()? {
                println!("Logged out, removed {}", store.path().display());
            } else {
                println!("Not logged in");
            }
            Ok(())
        }
        Command::Completions { shell } => {
            clap_complete::generate(shell, &mut Cli::command(), "cr1tify", &mut std::io::stdout());
            Ok(())
        }
        Command::Tui => cr1tify::tui::run(Client::from_default_store()?).await,
        command => {
            let client = Client::from_default_store()?;
            authed(&client, command).await
        }
    }
}

async fn login(client_id: &str, redirect_uri: &str) -> Result<()> {
    let http = reqwest::Client::new();
    let session = auth::login(&http, client_id, redirect_uri, DEFAULT_SCOPES, |url| {
        println!("Opening your browser. If nothing happens, open this URL:\n\n{url}\n");
        let _ = webbrowser::open(url);
    })
    .await?;
    let store = SessionStore::open_default()?;
    store.save(&session)?;
    println!("Logged in. Session saved to {}", store.path().display());
    Ok(())
}

async fn authed(client: &Client, command: Command) -> Result<()> {
    match command {
        Command::Whoami => {
            let me = client.me().await?;
            println!("{} ({})", me.display_name.as_deref().unwrap_or(&me.id), me.id);
            if let Some(p) = me.product {
                println!("plan: {p}");
            }
            if let Some(c) = me.country {
                println!("country: {c}");
            }
        }
        Command::Search { query, kind, limit } => {
            let ty = parse_type(&kind)?;
            let res = client.search(&query, &[ty], limit).await?;
            match ty {
                SearchType::Track => {
                    for t in res.tracks.map(|p| p.items).unwrap_or_default() {
                        println!("{:<40} {} [{}]", t.name, t.artist_names(), format_duration(t.duration_ms));
                        println!("    {}", t.uri);
                    }
                }
                SearchType::Album => {
                    for a in res.albums.map(|p| p.items).unwrap_or_default() {
                        let artists = a.artists.iter().map(|x| x.name.as_str()).collect::<Vec<_>>().join(", ");
                        println!("{:<40} {} ({})", a.name, artists, a.release_date.as_deref().unwrap_or("?"));
                        println!("    {}", a.uri);
                    }
                }
                SearchType::Artist => {
                    for a in res.artists.map(|p| p.items).unwrap_or_default() {
                        println!("{:<40} {}", a.name, a.uri);
                    }
                }
                SearchType::Playlist => {
                    for p in res.playlists.map(|p| p.items).unwrap_or_default() {
                        println!("{:<40} {}", p.name, p.uri);
                    }
                }
            }
        }
        Command::Playlists { limit } => {
            for p in client.my_playlists(limit, 0).await?.items {
                let count = p.tracks.map(|t| t.total.to_string()).unwrap_or_else(|| "?".into());
                println!("{:<40} {:>5} tracks  {}", p.name, count, p.uri);
            }
        }
        Command::Playlist { playlist, limit } => {
            let id = parse_spotify_id(&playlist, "playlist").ok_or_else(|| {
                Error::InvalidInput(format!("`{playlist}` is not a playlist URI, URL or ID"))
            })?;
            let page = client.playlist_items(&id, limit, 0).await.map_err(|e| match e {
                Error::Api { status: 403, message } => Error::Api {
                    status: 403,
                    message: format!(
                        "{message} (Spotify only lets an app read the tracks of playlists you own or collaborate on)"
                    ),
                },
                other => other,
            })?;
            for (i, entry) in page.items.iter().enumerate() {
                match &entry.item {
                    Some(t) => println!(
                        "{:>3}. {:<40} {} [{}]",
                        i + 1,
                        t.name,
                        t.artist_names(),
                        format_duration(t.duration_ms)
                    ),
                    None => println!("{:>3}. (unavailable)", i + 1),
                }
            }
            if page.total as usize > page.items.len() {
                println!("... showing {} of {}", page.items.len(), page.total);
            }
        }
        Command::PlaylistCreate {
            name,
            public,
            description,
        } => {
            let p = client.create_playlist(&name, public, description.as_deref()).await?;
            println!("Created {} ({})", p.name, p.uri);
        }
        Command::PlaylistMove { playlist, from, to } => {
            if from == 0 || to == 0 {
                return Err(Error::InvalidInput("positions start at 1".into()));
            }
            let id = playlist_id(&playlist)?;
            client.playlist_move(&id, from - 1, to - 1).await?;
            println!("Moved track {from} to position {to}");
        }
        Command::PlaylistEdit {
            playlist,
            name,
            description,
            public,
        } => {
            if name.is_none() && description.is_none() && public.is_none() {
                return Err(Error::InvalidInput(
                    "nothing to change, pass --name, --description or --public".into(),
                ));
            }
            let id = playlist_id(&playlist)?;
            client
                .update_playlist(&id, name.as_deref(), description.as_deref(), public)
                .await?;
            println!("Updated playlist {id}");
        }
        Command::PlaylistDelete { playlist } => {
            let id = playlist_id(&playlist)?;
            client.delete_playlist(&id).await?;
            println!("Removed playlist {id} from your library");
        }
        Command::PlaylistAdd { playlist, tracks } => {
            let id = playlist_id(&playlist)?;
            let uris = track_uris(&tracks)?;
            client.playlist_add(&id, &uris).await?;
            println!("Added {} track(s)", uris.len());
        }
        Command::PlaylistRemove { playlist, tracks } => {
            let id = playlist_id(&playlist)?;
            let uris = track_uris(&tracks)?;
            client.playlist_remove(&id, &uris).await?;
            println!("Removed {} track(s)", uris.len());
        }
        Command::PlaylistDuplicates { playlist, remove } => {
            let id = playlist_id(&playlist)?;
            let report = cr1tify::duplicates::scan(client, &id).await?;
            for e in &report.exact {
                println!("{} x {} - {}", e.positions.len(), e.name, e.artists);
            }
            for s in &report.similar {
                println!("similar: {} - {} ({})", s.name, s.artists, s.albums.join(", "));
            }
            if report.is_clean() {
                println!("No duplicates in {} entries", report.entries);
            } else if remove {
                let n = cr1tify::duplicates::remove_extra_copies(client, &id, &report).await?;
                println!("Removed {n} extra cop{}", if n == 1 { "y" } else { "ies" });
            } else if report.extra_copies() > 0 {
                println!("{} extra cop(ies), run again with --remove to take them out", report.extra_copies());
            }
        }
        Command::Like { tracks } => {
            let uris = tracks_or_current(client, &tracks).await?;
            let already = client.in_library(&uris).await?;
            client.save_to_library(&uris).await?;
            for (uri, was) in uris.iter().zip(already) {
                println!("{} {uri}", if was { "already liked:" } else { "liked:" });
            }
        }
        Command::Unlike { tracks } => {
            let uris = tracks_or_current(client, &tracks).await?;
            client.remove_from_library(&uris).await?;
            for uri in &uris {
                println!("unliked: {uri}");
            }
        }
        Command::Albums { limit } => {
            let page = client.saved_albums(limit, 0).await?;
            for s in &page.items {
                let a = &s.album;
                let artists = a.artists.iter().map(|x| x.name.as_str()).collect::<Vec<_>>().join(", ");
                println!("{:<40} {} ({})", a.name, artists, a.release_date.as_deref().unwrap_or("?"));
                println!("    {}", a.uri);
            }
            if page.total as usize > page.items.len() {
                println!("... showing {} of {}", page.items.len(), page.total);
            }
        }
        Command::Album { album, limit } => {
            let id = parse_spotify_id(&album, "album").ok_or_else(|| {
                Error::InvalidInput(format!("`{album}` is not an album URI, URL or ID"))
            })?;
            let page = client.album_tracks(&id, limit, 0).await?;
            for (i, t) in page.items.iter().enumerate() {
                println!(
                    "{:>3}. {:<40} {} [{}]",
                    i + 1,
                    t.name,
                    t.artist_names(),
                    format_duration(t.duration_ms)
                );
            }
            if page.total as usize > page.items.len() {
                println!("... showing {} of {}", page.items.len(), page.total);
            }
        }
        Command::AlbumSave { albums } => {
            let uris = uris_of("album", &albums)?;
            client.save_to_library(&uris).await?;
            println!("Saved {} album(s)", uris.len());
        }
        Command::AlbumRemove { albums } => {
            let uris = uris_of("album", &albums)?;
            client.remove_from_library(&uris).await?;
            println!("Removed {} album(s)", uris.len());
        }
        Command::Shows { limit } => {
            let page = client.saved_shows(limit, 0).await?;
            for s in &page.items {
                let sh = &s.show;
                let eps = sh.total_episodes.map(|n| format!("{n} episodes")).unwrap_or_default();
                println!("{:<40} {:<24} {}", sh.name, sh.publisher.as_deref().unwrap_or(""), eps);
                println!("    {}", sh.uri);
            }
            if page.total as usize > page.items.len() {
                println!("... showing {} of {}", page.items.len(), page.total);
            }
        }
        Command::Show { show, limit } => {
            let id = parse_spotify_id(&show, "show").ok_or_else(|| {
                Error::InvalidInput(format!("`{show}` is not a show URI, URL or ID"))
            })?;
            let page = client.show_episodes(&id, limit, 0).await?;
            for e in &page.items {
                println!(
                    "{:<50} {} [{}]",
                    e.name.chars().take(50).collect::<String>(),
                    e.release_date.as_deref().unwrap_or("?"),
                    format_duration(e.duration_ms)
                );
                println!("    {}", e.uri);
            }
            if page.total as usize > page.items.len() {
                println!("... showing {} of {}", page.items.len(), page.total);
            }
        }
        Command::Artists { limit } => {
            // The API pages with a cursor and caps each page, so keep going until `limit` is reached.
            let mut shown = 0u32;
            let mut after: Option<String> = None;
            let mut total = 0;
            while shown < limit {
                let page = client.followed_artists((limit - shown).min(50), after.as_deref()).await?;
                total = page.total;
                for a in &page.items {
                    println!("{:<40} {}", a.name, a.uri);
                }
                shown += page.items.len() as u32;
                after = page.next_cursor().map(str::to_owned);
                if page.items.is_empty() || after.is_none() {
                    break;
                }
            }
            if total > shown {
                println!("... showing {shown} of {total}");
            }
        }
        Command::Follow { artists } => {
            let uris = uris_of("artist", &artists)?;
            client.save_to_library(&uris).await?;
            println!("Followed {} artist(s)", uris.len());
        }
        Command::Unfollow { artists } => {
            let uris = uris_of("artist", &artists)?;
            client.remove_from_library(&uris).await?;
            println!("Unfollowed {} artist(s)", uris.len());
        }
        Command::Saved { limit } => {
            let page = client.saved_tracks(limit, 0).await?;
            for s in &page.items {
                let t = &s.track;
                println!("{:<40} {} [{}]", t.name, t.artist_names(), format_duration(t.duration_ms));
            }
            if page.total as usize > page.items.len() {
                println!("... showing {} of {}", page.items.len(), page.total);
            }
        }
        Command::Queue { action: None } => {
            let q = client.queue().await?;
            match q.currently_playing {
                Some(t) => println!("now: {} by {}", t.name, t.artist_names()),
                None => println!("now: nothing"),
            }
            if q.queue.is_empty() {
                println!("queue is empty");
            }
            for (i, t) in q.queue.iter().take(20).enumerate() {
                println!("{:>3}. {:<40} {}", i + 1, t.name, t.artist_names());
            }
            if q.queue.len() > 20 {
                println!("... and {} more", q.queue.len() - 20);
            }
        }
        Command::Queue {
            action: Some(QueueAction::Add { track, device }),
        } => {
            let uri = spotify_uri(&track, "track").ok_or_else(|| {
                Error::InvalidInput(format!("`{track}` is not a track URI, URL or ID"))
            })?;
            client.add_to_queue(&uri, device.as_deref()).await?;
            println!("Added {uri} to the queue");
        }
        Command::Status => match client.playback_state().await? {
            None => println!("Nothing is playing"),
            Some(s) => {
                let icon = if s.is_playing { "playing" } else { "paused" };
                match &s.item {
                    Some(t) => println!(
                        "{icon}: {} by {} [{} / {}]",
                        t.name,
                        t.artist_names(),
                        format_duration(s.progress_ms.unwrap_or(0)),
                        format_duration(t.duration_ms)
                    ),
                    None => println!("{icon}"),
                }
                if let Some(d) = s.device {
                    let volume = d.volume_percent.map(|v| format!(", volume {v}%")).unwrap_or_default();
                    println!("device: {} ({}){volume}", d.name, d.kind);
                }
                let shuffle = match s.shuffle_state {
                    Some(true) => "on",
                    _ => "off",
                };
                println!("shuffle: {shuffle}, repeat: {}", s.repeat_state.as_deref().unwrap_or("off"));
            }
        },
        Command::Devices => {
            for d in client.devices().await? {
                let active = if d.is_active { "*" } else { " " };
                println!("{active} {:<30} {:<12} {}", d.name, d.kind, d.id.as_deref().unwrap_or("-"));
            }
        }
        Command::Transfer { device, play } => {
            let devices = client.devices().await?;
            let target = models::pick_device(&devices, &device).map_err(Error::InvalidInput)?;
            let id = target
                .id
                .as_deref()
                .ok_or_else(|| Error::InvalidInput(format!("`{}` has no device ID and cannot be controlled", target.name)))?;
            // Spotify pauses on transfer when `play` is false, so keep playing if music was playing.
            let play = play || client.playback_state().await?.is_some_and(|s| s.is_playing);
            client.transfer_playback(id, play).await?;
            println!("Playback moved to {}", target.name);
        }
        Command::Play { uris, from, device } => {
            let from = from
                .map(|t| {
                    spotify_uri(&t, "track")
                        .ok_or_else(|| Error::InvalidInput(format!("`{t}` is not a track URI, URL or ID")))
                })
                .transpose()?;
            let target = if uris.is_empty() {
                PlayTarget::Resume
            } else if uris
                .iter()
                .all(|u| u.starts_with("spotify:track:") || u.starts_with("spotify:episode:"))
            {
                if from.is_some() {
                    return Err(Error::InvalidInput(
                        "--from only works with an album, playlist or show URI".into(),
                    ));
                }
                PlayTarget::Uris(uris)
            } else if uris.len() == 1 {
                let context_uri = uris.into_iter().next().unwrap();
                match from {
                    Some(track_uri) => PlayTarget::ContextAt { context_uri, track_uri },
                    None => PlayTarget::Context(context_uri),
                }
            } else {
                return Err(Error::InvalidInput(
                    "pass track URIs, or exactly one album/artist/playlist URI".into(),
                ));
            };
            client.play(target, device.as_deref()).await?;
        }
        Command::Pause { device } => client.pause(device.as_deref()).await?,
        Command::Next { device } => client.next(device.as_deref()).await?,
        Command::Prev { device } => client.previous(device.as_deref()).await?,
        Command::Volume { percent, device } => client.set_volume(percent, device.as_deref()).await?,
        Command::Seek { position, device } => {
            let ms = parse_position(&position).ok_or_else(|| {
                Error::InvalidInput(format!("invalid position `{position}`, use 90, 1:30 or 1:02:03"))
            })?;
            client.seek(ms, device.as_deref()).await?;
        }
        Command::Shuffle { state, device } => {
            client
                .set_shuffle(matches!(state, OnOff::On), device.as_deref())
                .await?
        }
        Command::Repeat { mode, device } => client.set_repeat(mode, device.as_deref()).await?,
        Command::Login { .. } | Command::Logout | Command::Tui | Command::Completions { .. } => {
            unreachable!("handled in run")
        }
    }
    Ok(())
}

fn playlist_id(input: &str) -> Result<String> {
    parse_spotify_id(input, "playlist")
        .ok_or_else(|| Error::InvalidInput(format!("`{input}` is not a playlist URI, URL or ID")))
}

fn uris_of(kind: &str, inputs: &[String]) -> Result<Vec<String>> {
    inputs
        .iter()
        .map(|i| {
            spotify_uri(i, kind)
                .ok_or_else(|| Error::InvalidInput(format!("`{i}` is not a {kind} URI, URL or ID")))
        })
        .collect()
}

fn track_uris(inputs: &[String]) -> Result<Vec<String>> {
    uris_of("track", inputs)
}

/// The given tracks, or the currently playing track when none are given.
async fn tracks_or_current(client: &Client, inputs: &[String]) -> Result<Vec<String>> {
    if !inputs.is_empty() {
        return track_uris(inputs);
    }
    let state = client.playback_state().await?;
    match state.and_then(|s| s.item).filter(|t| t.uri.starts_with("spotify:track:")) {
        Some(t) => Ok(vec![t.uri]),
        None => Err(Error::InvalidInput(
            "no track given and no track is playing right now".into(),
        )),
    }
}

fn parse_type(s: &str) -> Result<SearchType> {
    match s {
        "track" => Ok(SearchType::Track),
        "album" => Ok(SearchType::Album),
        "artist" => Ok(SearchType::Artist),
        "playlist" => Ok(SearchType::Playlist),
        other => Err(Error::InvalidInput(format!(
            "unknown type `{other}`, use track, album, artist or playlist"
        ))),
    }
}
