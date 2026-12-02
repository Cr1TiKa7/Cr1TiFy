# Cr1TiFy

A small Spotify client in Rust: a library for the Spotify Web API plus a CLI on top of it.
It controls your Spotify account (search, playlists, playback on your devices). It does not play audio itself.

## Setup

1. Create an app in the [Spotify Developer Dashboard](https://developer.spotify.com/dashboard).
2. Add the redirect URI `http://127.0.0.1:8888/callback` (Spotify no longer accepts `localhost`).
3. Copy the **Client ID**. No client secret is needed, login uses PKCE.

```powershell
cargo run -- login --client-id <YOUR_CLIENT_ID>
```

You can also set `CR1TIFY_CLIENT_ID` instead of passing the flag. The session (including tokens) is saved to
`%APPDATA%\cr1tify\session.json` on Windows and refreshed automatically. It never lives in this repository.

## CLI

Episode URIs work with `play` too, for example `cr1tify play spotify:episode:<id>`.

```text
cr1tify login --client-id <ID>      browser login
cr1tify whoami                      logged in user and plan
cr1tify search "daft punk" -t track search (track, album, artist, playlist)
cr1tify playlists                   your playlists
cr1tify status                      what is playing now
cr1tify devices                     playback devices
cr1tify transfer <device>           move playback to a device (ID or part of its name)
cr1tify play [URI...] [--from TRACK] [--device ID]   resume, play tracks, or play an album/artist/playlist URI (--from starts it at a track)
cr1tify pause | next | prev
cr1tify queue [add <track>]         show the queue, or append a track (cannot be undone via the API)
cr1tify playlist <uri|url|id>       tracks of a playlist you own or collaborate on
cr1tify saved                       your liked songs
cr1tify albums                      your saved albums
cr1tify album <uri|url|id>          tracks of an album
cr1tify album-save|album-remove <album...>
cr1tify shows                       your saved podcasts
cr1tify show <uri|url|id>           newest episodes of a podcast
cr1tify artists                     artists you follow
cr1tify follow|unfollow <artist...>
cr1tify like|unlike [track...]      add/remove Liked Songs, no argument means the current track
cr1tify playlist-create <name> [--public] [--description TEXT]
cr1tify playlist-add|playlist-remove <playlist> <track...>
cr1tify playlist-move <playlist> <from> <to>   positions start at 1
cr1tify playlist-edit <playlist> [--name X] [--description X] [--public true|false]
cr1tify playlist-delete <playlist>  removes it from your library
cr1tify volume 40                   0 to 100
cr1tify seek 1:30                   seconds, m:ss or h:mm:ss
cr1tify shuffle on|off
cr1tify repeat off|track|context
cr1tify logout                      delete the saved session
```

If a new version asks for more permissions (for example `like` needs `user-library-modify`), run `login` again.

Playback commands need an active Spotify device (open Spotify on your PC or phone) and Spotify Premium.

## Terminal UI

```powershell
cargo run -- tui
```

Tabs: Playing, Playlists, Albums, Liked, Artists, Queue, Search. The Playing tab shows the album cover next to the track info, drawn with half blocks (needs a true color terminal such as Windows Terminal). The bar at the bottom always shows the current track, progress, volume, shuffle and repeat.

| Key | Action |
| --- | --- |
| `1`-`7`, `Tab`, `Shift+Tab` | switch tab |
| `j` / `k`, arrows, `PgUp`, `PgDn`, `Home`, `End` | move in a list |
| `Enter` | open a playlist or album, or play the selected track (inside a playlist or album it plays that context from there); on an artist it plays the artist |
| `Esc` / `Backspace` | leave an opened playlist or album |
| `space` | play / pause |
| `n` / `p` | next / previous |
| `+` / `-` | volume up / down by 5 |
| `Left` / `Right` (or `h` / `l`) | seek back / forward 10 seconds |
| `s` / `r` | toggle shuffle / cycle repeat |
| `d` | pick a playback device (popup, `Enter` switches) |
| `a` | add the selected track (or the playing one) to the queue |
| `f` / `u` | like / unlike the selected track (or the playing one) |
| `/` | search tracks, `Enter` runs it |
| `q`, `Ctrl+C` | quit |

Long lists (Liked Songs, albums, artists, playlist and album tracks) load the next page of 50 when you scroll near the end.

## Window (GUI)

```powershell
cargo run --features gui --bin cr1tify-gui
```

A native window built with egui. It shares its state and API calls with the terminal UI, so it has the same tabs and the same data. The `gui` feature is optional so that the CLI and the terminal UI stay quick to build.

- Click a tab to switch. Click a row to select it, double-click to open a playlist or album or to play a track. Right-click a row for Play / Open, Add to queue, Like and Unlike.
- Inside a playlist or album, `< Back` leads out again. Long lists load the next page when you scroll to the end.
- The bar at the bottom shows the cover, the track, a seek slider, Prev / Play / Next, Shuffle, Repeat, a device picker and a volume slider. `space` toggles play and pause.
- The Search tab has a text box, `Enter` or the button runs the search.
- Install it with `cargo install --path . --features gui`.

## Library

```rust
use cr1tify::{Client, SearchType};

let client = Client::from_default_store()?;
let results = client.search("daft punk", &[SearchType::Track], 5).await?;
```

Modules: `auth` (PKCE, callback server, session store), `client` (requests, token refresh, error handling),
`models` (lenient serde types), `tui` (terminal UI), `gui` (window, feature `gui`).

## Install and shell completion

```powershell
cargo install --path .
cr1tify completions powershell | Out-String | Invoke-Expression
```

`completions` supports bash, zsh, fish, powershell and elvish. Add the line to your shell profile to keep it.
A release build is `cargo build --release` (about 7 MB).

## Development

```powershell
cargo test      # unit tests plus client tests against a local mock server
cargo clippy --all-targets
cargo test --features gui   # also the window tests (headless egui frames)
```

## Roadmap

