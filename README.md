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
cr1tify playlist-duplicates <playlist> [--remove]   songs that are in it twice (and take out the extra copies)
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

In the window, every song list shows the cover of the album, single or EP on the left. The title opens that release and each artist name opens the artist page. Liked Songs has a heart on every row that takes the song out of the library again. Above playlists, albums and Liked Songs a filter field (`Ctrl+F`) narrows the list down by title, artist or album while you type (it loads the rest of a long list for that); `Esc` or "Clear" empties it.

## Window (GUI)

```powershell
cargo run --features gui --bin cr1tify-gui
cargo run --features gui --bin cr1tify-gui -- --theme synthwave
```

For daily use build the release version once. It has the app icon, no console window (a startup error shows in a message box) and starts faster:

```powershell
cargo build --release --features gui
.\target\release\cr1tify-gui.exe
```

Notices ("Built-in player ready", errors) appear as a small pill above the player bar and fade out after a few seconds; a click dismisses them.

A native window built with egui, laid out like the Spotify desktop client: a search field in the title bar, a sidebar (Browse, Library, Liked Songs, Queue, Stats, your playlists, settings, your name), tabs and a grid of cover cards in the middle, a player bar at the bottom. It shares its state and API calls with the terminal UI. The `gui` feature is optional so that the CLI and the terminal UI stay quick to build. Install it with `cargo install --path . --features gui`.

The window has its own title bar (minimize, maximize, close, drag to move, double-click to maximize, resize at the edges) instead of the system frame.

The sidebar is split into the menu, the playlists (with their number, a scroll bar that stays visible and a line above) and settings with your name. The arrow at the top left goes back: out of an opened playlist or album, out of the lyrics, otherwise to the page you came from. It is dimmed when there is nowhere to go.

Your playlists are listed in the sidebar in both layouts. Hover a playlist and click the pin on its right to pin it: pinned playlists move to a "Pinned" group at the top, in the order you pinned them (click the pin again to unpin). The pins are kept in `pinned-playlists.txt` in the config directory.

### Log in and log out

The first start of the window shows a login screen. Press "Log in with Spotify", allow the access in the browser, and the window goes on with that account. Everything in it (library, playback, search, stats) belongs to the account you logged in with. `cr1tify login` on the command line still works and the window picks that login up.

The login needs the Client ID of a Spotify app (see Setup above; it is not a secret). The release builds carry the ID of the project's app (the release workflow sets `CR1TIFY_CLIENT_ID` when it builds, a repository variable of that name replaces it), so there is nothing to type. Spotify lets an app in development mode serve only a few users, each of whom has to be added in the dashboard under "User Management"; others get an error after the login. A build without a built-in ID, or a bad one, shows a field for your own Client ID instead and remembers it in `client-id.txt` next to the session. With `CR1TIFY_CLIENT_ID` set when you start the window, that ID is used and the field is hidden.

Settings has an Account section with "Log out..." (also in the command palette). After a second click it deletes the saved login, closes the window and starts it again with the login screen; the Client ID stays, so the next login is one click. Every account has its own listening history (`history-<id>.jsonl`); an existing `history.jsonl` goes to the first account that logs in. If Spotify cannot be reached for 4 seconds at start, the history falls back to the old shared file.

#### Your own Spotify app (Client ID)

A release build logs in with the Client ID of the project's app. If you would rather use an app of your own (it has its own limits, which helps when Spotify limits the shared one, and you are not tied to the users list of the project's app), you can say so in two places: the login screen has "Use my own Spotify app (Client ID)", and Settings has a "Spotify app (Client ID)" part under Account that shows which ID is in use, a field for an own ID and "Use it...", which asks once, logs you out and starts the window again with the login. Add the redirect URI `http://127.0.0.1:8888/callback` to your app on the Spotify dashboard first. The ID is kept in `own-client-id.txt` in the config folder and wins over the ID of the build and over `CR1TIFY_CLIENT_ID`; "Use the Client ID of this build again..." (or the button of the same meaning on the login screen) removes it. A login that already exists keeps working with the ID it was made with until you switch.

### Home: recently played and new releases and the Friday reminder

Spotify does not hand its personal playlists (Release Radar, Discover Weekly, Daily Mixes) to other apps: they are not in the library list and not found by search, even when saved. So the home page of the Spotube themes builds a radar of its own, "New releases": the albums and singles of the artists you follow from the last four weeks, newest first (one request per followed artist, in the background). A green or accent colored "NEW" next to the title and a dot at "Browse" remind you from every Friday until you opened one of them, then they go away until the next Friday (`release-radar-seen` in `%APPDATA%\cr1tify`). When Spotify limits the album endpoint (it answers "too many requests" for hours after many requests), the rest of the artists is asked through search instead. "Show all" next to the title (or "Open New releases" in the command palette) opens a list of the releases with the date and kind, for the last 4 weeks or 3 months, filtered by All, Albums & EPs and Singles. "Recently played" is the first row below what plays now: the songs the window saw you listen to last, with covers (a click plays it and the ones played before). "Liked Songs" is an entry of the menu, and clicking the number column of a track plays it right away (double-click works everywhere in the row).

### Built-in player (works without the Spotify app)

The window starts its own Spotify Connect device named "Cr1TiFy" and plays the audio itself, so the official Spotify app does not have to run. The audio comes from Spotify's official Web Playback SDK, which runs in a hidden 1x1 pixel web view inside the window (WebView2, part of Windows 11 and Edge), so there is only one window. It needs a Spotify Premium account and the `streaming` scope: if you logged in with an older version, run `cr1tify login` once more. A small local web server on 127.0.0.1 (random secret in the path) hands the page and fresh access tokens to the web view. The status line at the bottom of the window shows the progress. Once the device is up, "play" uses it whenever no other device is active; if another device is active (your phone, the Spotify app) it keeps playing there until you pick "Cr1TiFy" in the device list. `--no-player` turns this off. Set `CR1TIFY_PLAYER_DEBUG=1` to print the player's state to the terminal. (librespot was tried first, but Spotify refuses its audio keys for many accounts, see librespot issue 1649.)

- Home shows what plays now and your playlists, with a Queue tab. Your Library has Playlists, Albums, Liked Songs and Artists. Playlists and albums are cards: click opens, the green button on a card plays it. Artists are round and play on click.
- Track lists: double-click plays, right-click opens the menu (see "Right-click menu"). Long lists load the next page when you scroll to the end.
- Player bar: cover, title (a click opens the album, single or EP of the song), the artists (a click on a name opens that artist's page), a heart that shows and toggles whether the track is liked, shuffle, previous, play/pause, next, repeat, seek slider, queue, device picker and volume. `space` toggles play and pause, `Ctrl` with left or right skips, `Ctrl` with up or down changes the volume.

### Quick sound controls in the player bar

Two icons in the player bar open a small popup, so you do not have to go to Settings: the sliders icon switches the equalizer on or off, picks a preset, sets the loudness balance and the limiter; the headphones icon lists the audio outputs of the built-in player (with "Refresh" after plugging something in). A click anywhere else or `Esc` closes the popup. Sliders and presets of your own stay in Settings ("All equalizer settings" opens it). The equalizer and the output only change the built-in player ("Cr1TiFy"). When the sound plays on another device, for example the Spotify app on the same computer, the popups say so and offer "Play on Cr1TiFy instead".

### Equalizer

Settings (the gear, or "Settings" in the sidebar) is a page that scrolls: theme, updates, accent color, cover colors, plugins, audio output and the equalizer. `Esc` closes it. It has an equalizer for the built-in player: ten bands from 32 Hz to 16 kHz and a preamp, each plus or minus 12 dB. Pick a preset (Flat, Bass Boost, Treble Boost, Vocal, Rock, Pop, Electronic, Hip-Hop, Acoustic, Classical, Loudness, Late Night), move the sliders, then "Save as" to keep your own preset. A preset of your own can be changed ("Save changes") and deleted; the built-in ones stay as they are. The equalizer is off until you tick it, and what you dialed in is kept for the next start (`eq.json` and `eq-presets.json` in `%APPDATA%\cr1tify`). It works through Web Audio filters in the player page (with a limiter against clipping), so it only affects the audio of the built-in player, not other Spotify devices.

Under the equalizer there are two more switches for the built-in player. "Loudness balance" (Off, Light, Normal, Strong) puts a compressor in front of the output that evens out quiet and loud passages, and "Limiter" keeps peaks from clipping (it is always on while the equalizer is on). Both are saved with the equalizer settings.

Last is "Fade between songs" (Off, or 1 to 12 seconds, also in the quick popup of the player bar): a song fades out in its last seconds and the next one fades in in its first seconds. It is not a crossfade where two songs play over each other, because Spotify's player only plays one song at a time. The fade follows the position of the song, so a seek or a pause needs no care, and a song shorter than twice the fade uses half its length. It sits in front of the equalizer and the visualizer, and only affects the built-in player.

### Mixes made for you

Spotify keeps its own mixes away from apps like this one, and artist objects no longer carry genres, so mixes of our own are built from what you collected: the start of your playlists and your liked songs (read once a day, kept in `mix-source.json`, one request per playlist, at most 30, four at a time, and it stops at the first "too many requests"; the home page shows yesterday's reading at once while the new one loads). Artists that sit in the same playlists belong together. For your favorite artists (top artists of the last 4 weeks, 6 months and all time) the home page section "Made for you" offers "<Artist> Mix": the songs of the playlists that artist is in, the ones you listen to most first, at most three songs of one artist and fifty in all. Liked songs of the artists in such a cluster join the mix and rank higher, and a song starts in one mix only. The "Daily Mix" comes first: a random pick of everything you collected (at most two songs of one artist), a different one every day. A mix opens like a playlist, plays from the song you pick, and "Save as playlist" makes a private playlist of it in your library, under a name you can change in the field next to the button.

### Rediscover

"Rediscover" is a row on the home page, under "Recently played": liked songs you have not played for 60 days (as far as the window saw), at most two songs of one artist, a different pick every day. Besides the newest liked songs (already read for the mixes) two pages of older ones are read at random places once a day (`rediscover.json` in `%APPDATA%\cr1tify`, three requests). A click plays the song and the ones after it.

### Mini player

The small window icon left of the minimize button (or "Switch to the mini player" in the command palette) turns the window into a small player that stays on top of other windows: cover, song, and the controls and position bar. It is the same window, so nothing else is running. The icon in its strip brings the normal window back with its old size and place.

### Notice for new releases

When the daily reading of the radar finds a release of an artist you follow that was not there before, you get a notice in the window and a Windows notification ("New release: Artist - Album", or a count when there are several). The first start only learns what is there, so it does not announce the releases of the last weeks. A window that stays open over midnight asks again for the new day. The notice can be switched off in Settings ("Notify about new releases"; the choice is `release-notify` in the config folder, the releases already announced are in `release-radar-notified.json`). The Windows notification registers the name "Cr1TiFy" for your user in the registry the first time (`HKCU\Software\Classes\AppUserModelId`).

### Right-click menu

Songs, albums, playlists, artists and mixes have the same menu wherever they show up (lists, cards, queue, statistics, search, artist page). It offers Play, Add to queue, Like or Unlike, Add to playlist (only your own playlists), Go to artist, Go to album, Copy link to Spotify and, on a playlist, Clean up.

### Visualizer

Now Playing draws a spectrum along the bottom that follows the sound of the built-in player. The "Visualizer" button on that page opens a window with the choices: eight styles (bars, bars with falling peaks, blocks, mirrored bars, from the center, line, filled area, dots), the color (theme color, cover color, rainbow or an own color), the number of bars (12 to 96), the height, the strength, how slowly the bars fall and the gap between them, and a switch to hide it (the player then stops measuring). The choices are kept in `gui-visualizer-style.json` and `gui-visualizer.txt` in the config folder. Sound from another device has no spectrum, the bars sink then.

### Tray icon

The icon in the notification area shows the song that plays. A click brings the window back, the right-click menu has Show, Play / Pause, Next, Previous, the sleep timer (15, 30 or 60 minutes, or turn it off) and Quit. Closing the window hides it and the music plays on; Settings has "Keep playing in the tray when the window closes" to make the close button quit instead (kept in `gui-tray.txt`). While the window is hidden, each new song shows a Windows notice with the title, artists and album; Settings has a checkbox for that too (`gui-tray-songs.txt`).

### Spotify's own playlists (experimental)

The mixtapes, the Release Radar and the year reviews (Jahresrückblick, Wrapped) are not given to apps by the official Web API any more. With "Read the playlists Spotify makes for me" in Settings the window opens the web player of Spotify (`open.spotify.com`) in a web view of its own, where you log in as in any browser. The page itself runs unchanged; a small script reads what the page shows, like a browser extension would: the playlists its library lists, whether it is logged in, and, when the page opens a playlist, the songs it got for it (more songs are asked for with the page's own request, from inside the page). The token of the web player is never read, nothing but the list of song addresses leaves the page. Only the three kinds are listed (told by a word in the name: mixtape, release radar, jahresrückblick, wrapped); radios, "This Is" lists and moods are left out. "Save a copy" opens that playlist in the hidden page and makes a private playlist of your own from its songs (named with the day). One playlist of your own is also kept for each wanted list (named like "Mixtape 1 (Cr1TiFy)") and brought up to date every hour while the program runs, also from the tray: the page is opened on one list after the other, the songs replace the old ones, a deleted copy is made again. "Update the copies now" does it at once, a checkbox in Settings switches the hourly update off, and `spotify-site-copies.json` in the config folder remembers which playlist belongs to which list and which lists the library showed. If the page shows no songs within 40 seconds (not logged in, or Spotify changed the page), the run stops and is tried again after 10 minutes. The command palette has "Spotify's own playlists". The login stays in `spotify-site-profile` in the config folder and nothing is decrypted: the audio still comes from the built-in player.

This is not an official use and Spotify's terms do not allow it, so it is off until you switch it on, and it can stop working whenever Spotify changes its web player. The web view shows up as one more device ("Web Player") while it is open.

### Media keys and sleep timer

The play/pause, next and previous keys of the keyboard control the window while it is in the background (a global hotkey; a key another program already holds stays with that program). The command palette has "Sleep timer" entries (15, 30 or 60 minutes): the music pauses when the time is up, and the same entry turns the timer off.

### Volume

The last volume is kept in `volume.txt` in the config directory, and the built-in player starts with it instead of 50 %. The speaker icon next to the volume slider mutes the sound and brings the volume back with a second click; a muted volume (0) is not stored, so the player never starts silent. The mouse wheel over the slider changes the volume by 5. The slider works in whole percents (the pointer position is rounded, so the far right end is exactly 100), shows the number above the knob while the pointer is on it, and the classic layout has the percent as a number left of the speaker. The sound follows the knob while you drag it, at most five times a second (Spotify limits the app), and the last value is sent when you let go.

### Now Playing and colors from the cover

A click on the small cover in the player bar opens the Now Playing page: the big cover with title, artist and album, and the synced lyrics next to it when there are some (the same lookup and scrolling as the lyrics page). The page takes its colors from the cover. The cover is read in the largest size Spotify has (640 pixels) and the soft backdrop of the glass theme is a smooth blur of it. "Fullscreen" (or `F11`) fills the whole screen and hides the title bar, the sidebar and the queue; `Esc` or "Close" brings them back.

Settings has "Colors from the cover": the background gradients of the pages and the lyrics follow the cover of the playing song (off by default, `gui-cover-colors.txt` in `%APPDATA%\cr1tify`). The accent color you picked stays. It follows the cover only with the "Theme color" choice or with "Accent color from the cover too" (`gui-cover-accent.txt`). A theme can ask for it itself with `--cover-colors: on;`, and `--backdrop: cover;` paints the blurred cover behind the whole window. The built-in `glass` theme uses both: frosted, see-through panels over the cover.

### Artist page

Clicking an artist (a card, a suggestion in the search, a row in the top artists) opens the artist page: round picture, genres, a play button, the five most popular songs and the discography (albums, singles, compilations) as cards that open or play the release. The popular songs come from the top tracks of the artist, or from a search when Spotify does not give that list to your app. The same goes for the discography: when Spotify limits the releases endpoint for the app (it answers 429 for many hours after heavy use), the releases come from a search. Chips above the discography switch between All, Albums & EPs and Singles (a "single" with four songs or more counts as an EP).

The second row of chips switches the discography between Cards and List. The list shows every release that matches the filter one below the other, newest first, each with its cover, its songs and a play button (the songs are loaded three releases at a time, a release that failed has a Retry). Starting a song plays on through all following releases of the list in order, so the first song of the newest release plays the whole discography; the filter decides which releases are part of it. A song started before the later releases have loaded starts as soon as they have. Up to 100 songs go to Spotify directly. A longer list is put into a private playlist of yours, "Cr1TiFy queue (temporary)", which is made the first time and filled again each time (it can be deleted at any time, it is made again), and that playlist is played.

The new releases of the home page are asked for once a day only (the answer is kept in `release-radar-cache.json`), because that is one request per followed artist, and a stop at the first "too many requests" answer keeps the limit from lasting longer.

### Listening history

The window keeps its own history of what it played (`history-<account id>.jsonl` in `%APPDATA%\cr1tify`, one file per account, never uploaded). A song counts after half its length or 30 seconds, whichever is shorter. Stats has a History page with the last 7 or 30 days or everything: time listened, songs, the days of the last two weeks, the hour of the day you listen most, a grid of weekday against hour ("Time of week") and your most played songs and artists. "Your year" makes a review of a calendar year from it: time listened, days with music, the longest streak, your biggest day, a column per month, new artists (once the history is older than that year) and the songs and artists of the year. Spotify's own numbers on the Overview page only look at 4 weeks to all time, this history is exact and starts on the day you update.

#### Daily listening goal

The History page has a "Daily goal": set a number of minutes per day (the field takes 5 to 1000, "Turn off" removes the goal, the goal is kept in `gui-goal.txt`). A bar shows today's listening time, the song that plays now counts while it is heard. Under it are the goal streak (days in a row that reached the goal, today counts once it is reached, otherwise the streak runs up to yesterday), the best streak of the whole history, and the last 14 days as columns with a goal line, the days below it dimmer. The day ends at local midnight. When the goal is reached the window says so once ("Daily goal reached"); a goal that is already reached when the window starts is not announced again.

#### Your numbers on the artist page

When you have played an artist, the artist page has a "Your listening" part above the popular songs: plays, listening time, first and last time heard and the three songs of that artist you played most (click to play). The history only keeps artist names, so the artist is found by name (case ignored); two artists with the same name are counted together.

### Smart playlists

"Smart playlists..." in the command palette (`Ctrl+Shift+P`) opens the window with the rules. A rule fills a private playlist of yours from the listening history (see above), so it only knows songs you have played with this window:

- Artist contains: part of a name, case ignored (empty takes every artist).
- Played at least N times in the last D days (0 is no limit; with a number of days, songs without a play in that time are left out).
- Not played for D days: the last play is at least that long ago, whatever the other window.
- Order: most played, longest unplayed or random (a new order every day, the same all day), at most 1 to 200 songs.
- "Update once a day while Cr1TiFy is open" refreshes it when the window starts after the login, at most once per day. Otherwise it only runs on "Make the playlist" / "Update the playlist now".

The window shows how many songs match now. The playlist is named `<name> (Cr1TiFy)`, private, made the first time and filled again each time (made again when you deleted it); only that one playlist is ever written, only with songs (no episodes or local files), and when no song matches it is not touched. "Delete rule" asks again and leaves the playlist in your library. The rules are in `smart-playlists.json` in the config folder. Liked Songs are not a source (reading the whole library takes many requests, and Spotify limits this app hard).

### Duplicates in a playlist

"Find duplicates" in the header of a playlist reads it and lists the songs it has more than once. Exact copies (same track) can be removed with one click, the first copy of each stays where it is. Spotify's API removes a track by its URI, which takes out every copy, so the window removes them and puts one back at the right place. The same song from different releases (the single, the album, a remaster) is only listed, which one to keep is up to you. The same works from the command line with `playlist-duplicates`.

### Shuffle that keeps artists apart

"Shuffle, artists apart" (on an opened playlist, album or mix, on Liked Songs, in the right-click menu and in the command palette) is a shuffle of our own: every artist is spread evenly over the list, and two songs of one artist only follow each other when one artist has more than half of the songs. It plays at most 500 songs (of a longer playlist or of Liked Songs a random ten pages from all over the list are read, so Spotify is not asked a hundred times; more than 100 songs go through the temporary queue playlist) and switches Spotify's own shuffle off, which would mix the order up again.

### Cover made of the albums

"New cover" on a playlist of yours (also in its right-click menu) uploads a picture of the covers of the albums with the most songs, three by three, or two by two when there are fewer than nine albums. It replaces the cover of the playlist. The first time Spotify asks in the browser for the permission to upload images (`ugc-image-upload`). Smart playlists have the checkbox "Cover made of its albums", which is on and updates the cover after each refresh.

### Lyrics

The microphone button in the player bar (and "Lyrics" in the sidebar of the Spotube themes) opens the lyrics page, like in the Spotify app: big lines on a colored background, the line that is sung now is bright and stays near the middle, the others are dimmed. Click a line to jump to it, scroll with the mouse wheel to look around (it follows the song again after a few seconds), `Esc` closes the page. Spotify's own lyrics come from a private API, so the lyrics are fetched from [LRCLIB](https://lrclib.net), a free open database without an account. It is asked for the title, artist, album and length of the song, and only when you open the page. Songs it does not know show "No lyrics found".

### Accent color

Settings has an accent color: a few colors, any color through the picker, or "Theme color" for the one the theme brings. It is dodger blue by default and replaces the accent of every theme (`gui-accent.txt` in `%APPDATA%\cr1tify`). Themes can use `--accent-hover`, `--accent-soft` (see-through, for backgrounds), `--accent-ink` (colored text) and `--on-accent` (readable text on the accent) next to `--accent`; they only get values when an accent is chosen, so give them a fallback: `color: var(--on-accent, #ffffff)`.

### Command palette

`Ctrl+Shift+P` opens a box in which you type a few letters and press Enter: go to a page (Home, Library, Liked Songs, Queue, Stats, Lyrics, Now Playing), search, open Settings, play or pause, next, previous, shuffle, repeat, volume, like the song, switch the theme (one entry per theme), turn the cover colors on or off, find duplicates in the open playlist, check for updates, and the commands of plugins. The letters only have to appear in that order ("tglsh" finds "Toggle shuffle"). Arrow keys and Enter choose, `Esc` closes.

### Plugins

Plugins extend the window with small programs of your own, in any language. A plugin is a folder in `%APPDATA%\cr1tify\plugins\` (Settings has a button that opens it) with a `plugin.json`:

```json
{
  "name": "Now Playing File",
  "description": "Keeps now-playing.txt up to date",
  "version": "1.0",
  "run": ["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", "plugin.ps1"],
  "permissions": ["playback"],
  "commands": [{ "id": "clear", "title": "Clear the file" }]
}
```

Plugins are off until you switch them on in Settings. A plugin is a program that runs with your user rights, so switch on only plugins you trust; the `permissions` only limit what the window does when a plugin asks, they are not a sandbox. The window starts the program in the plugin's folder, writes events to its stdin and reads requests from its stdout, one JSON object per line (what the plugin prints on stderr goes to the console). A program that ends is not restarted.

Window to plugin: `{"type":"hello","protocol":1,"version":"0.2.0"}` once at the start, `{"type":"track","uri":..,"name":..,"artists":[..],"album":..,"duration_ms":..,"image":..}` when the song changes (all `null` when nothing plays), `{"type":"playback","playing":true,"volume":50}` when play or pause changes, `{"type":"volume","percent":50}` when the volume changes, `{"type":"seek","position_ms":90000}` when the position jumps by more than 2.5 seconds from where it should be, `{"type":"queue","tracks":[{"uri":..,"name":..,"artists":[..]}]}` with the next 20 songs when the queue changes (while a plugin runs the window loads the queue at each new song), `{"type":"command","id":"clear"}` when its command is picked in the command palette, and `{"type":"quit"}` before the plugin is stopped.

Plugin to window: `{"type":"toast","text":"..."}` shows a notice (always allowed). With the permission `playback`: `{"type":"play"}`, `pause`, `next`, `previous` and `{"type":"volume","percent":40}`. With `queue`: `{"type":"queue","uri":"spotify:track:..."}`. Lines that are not understood or not allowed are printed to the console and skipped, and a plugin may do a handful of player requests per frame.

The command of a running plugin shows up in the command palette as `Plugin name: title`. A Python plugin is this small:

```python
import json, sys
for line in sys.stdin:
    event = json.loads(line)
    if event["type"] == "track" and event["name"]:
        print(json.dumps({"type": "toast", "text": "Now: " + event["name"]}), flush=True)
```

`examples/plugins/now-playing-file` is a complete example (PowerShell, no extra install needed): it writes `Artist - Title` of the playing song into `now-playing.txt` in its folder, for example as a "Text from file" source in OBS. Copy the folder to your plugins folder and switch it on in Settings.

### Search

The search field sits in the title bar and is always there, like in Spotify (`Ctrl+K` jumps into it). While you type, a list drops down with artists, songs, albums and playlists that fit; click one to open it (a song plays, an artist or playlist starts, an album opens), use the arrow keys and Enter, or press Enter on the text to see the results page: chips for All, Songs, Artists and Albums, with cards that open the artist page or the album. `Esc` closes the list.

### Clean up a playlist

The "Clean up" button of a playlist (or the command "Clean up this playlist") finds songs that are in it twice (the same track is removed down to one copy; the same song from different releases is only listed) and sorts the playlist by title, artist, album, release date or the day it was added, optionally in reverse. The web API has no sort, so the playlist is replaced by the same songs in the new order: the "added on" dates start again, and a playlist with local files is not touched. The old order is written to `playlist-backup-<id>.txt` in the config folder before the replacement.

### Home, queue and statistics

"Edit home" on the home page lets you move the sections (recently played, rediscover, new releases, made for you, playlists, albums, artists, top artists, top tracks) up and down and hide the ones you do not need; the choice is kept in `home-layout.txt` in the config directory. The top sections are off by default.

The Queue entry (or the queue icon in the player bar) opens a panel at the right edge with the song that plays and what comes next. It follows shuffle and repeat changes. "Save as playlist" makes a private playlist of the song that plays and the queue (Spotify's API cannot reorder or remove queue entries, so the panel cannot either). Only one right panel is open at a time, so it closes the lyrics and the other way round. The repeat button has three states: off, all (highlighted) and one song (highlighted with a 1).

Stats shows the numbers behind your taste: top tracks and artists for the last 4 weeks, 6 months and all time, your favorite genres (when Spotify sends none, "Your scenes" instead: the groups of artists that share your playlists, from the mixes) and decades, how mainstream your favorites are and a short "type". The Wrapped page turns that into slides. Spotify's own Wrapped has no API, so this one is built from the same data it is made of (`/me/top/...` and `/me/player/recently-played`), and a button opens the official one in the browser. These endpoints need two permissions that older logins do not have; the page shows "Allow access" and logs in again once.

### Audio output

Settings has "Audio output" to choose the speakers or headphones of the built-in player, next to the system default. The player page lists the outputs and switches the audio (`setSinkId` on the Web Audio context). The browser engine only shows the names of the outputs to a page that has been allowed to use the microphone, so the window grants that permission to its hidden player page; it never records, the microphone is released at once, and only when the list is asked for (opening Settings, "Refresh") or a saved output is applied. The choice is kept by the name of the device (`output-device.txt` in `%APPDATA%\cr1tify`); if that device is not there at the next start, the system default is used and the Settings show why. Other Spotify devices (phone, the Spotify app) are not affected.

### Updates

The window looks for a newer release on GitHub when it starts (switch it off in Settings, or press "Check now" there). A bar under the title bar then offers the version and lets you decide: "Update now", "What's new", "Later" or "Skip this version". "What's new" shows the release notes in a window of the app, you do not leave it for GitHub. Nothing is downloaded or replaced before you click "Update now". The update takes `cr1tify-gui-windows-x64.exe` from the release, checks its SHA-256 against `SHA256SUMS.txt` of the same release, moves the running program aside and puts the new one in its place; "Restart now" starts it. It needs write access to the folder of the program. The choices are kept in `update.json` in `%APPDATA%\cr1tify`.

### Releases (GitHub Actions)

`.github/workflows/release.yml` builds the Windows programs. Push a tag that matches the version in `Cargo.toml` and it builds only the window and publishes a release with `cr1tify-gui-windows-x64.exe` and `SHA256SUMS.txt` (no tests and no CLI, to keep it fast: run `cargo test --features gui` before tagging):

```powershell
git tag v0.1.0
git push origin v0.1.0
```

"Run workflow" on the Actions page builds the same files without publishing them. To publish a new version raise `version` in `Cargo.toml` first; the updater compares it with the tag of the latest release.

### Themes (CSS)

The look comes from a CSS file. Seven come with the program (`themes/*.css`): `spotify-dark` (default, neutral gray), `spotify` (black and green like the Spotify client), `glass` (frosted panels over the blurred cover), `daylight`, `synthwave`, and the two Spotube style themes `spotube-dark` and `spotube-light` (flat, with a pill navigation, rows of cards on the home page and the slider above the controls). A theme picks that layout with `--layout: spotube;` in `:root`. Pick one in Settings (saved for the next start) or with `--theme NAME`. Your own theme is a `.css` file in `%APPDATA%\cr1tify\themes` (the Settings page shows the folder), or any file passed as `--theme path\to\file.css`. A file with the name of a built-in theme replaces it. A theme file is reloaded as soon as you save it, so you can edit while the window runs. Problems in a theme (unknown property, bad color) are printed to the console and skipped.

**Import by link.** "Import a theme from a link..." in Settings or in the command palette (or paste the address into the palette) downloads a `.css` file and saves it in your themes folder, then switches to it. Only `https` links are taken, the file may be 128 KB at most, and the link of a file on GitHub (`.../blob/...`) or of a gist works as it is. A theme is only data (colors and sizes, nothing that runs), the file must style at least some of the known parts, and an imported file never replaces one that is there already: if the name is taken it becomes `name-2`.

**Cover colors.** `--backdrop: cover;` in `:root` paints the blurred cover of the playing song behind the whole window (use see-through `rgba()` backgrounds for the panels) and `--cover-colors: on;` makes the page gradients follow the cover, and the accent when none is picked in Settings. `glass.css` is the example.

```css
:root { --accent: #1ed760; }                       /* custom properties, var(--accent) */
.sidebar { background: linear-gradient(to bottom, #242424, #141414); width: 232px; }
.tab.active { color: #fff; border-color: var(--accent); }
.card:hover { background: rgba(255, 255, 255, 0.07); }
.card-image.round { border-radius: 50%; }
```

It is a subset of CSS: class selectors (`.a`, `.a.b`, lists with `,`), the `:hover` pseudo class, `var()`, comments. Properties: `background` (color or vertical `linear-gradient`), `color`, `border-color`, `border-radius`, `font-size`, `width`, `height`, `padding`. Which property matters depends on the element, for example `border-color` is the underline of a tab and the bar next to the active sidebar entry. Classes: `body sidebar sidebar-item sidebar-heading sidebar-caption tab content title subtitle muted accent card card-image card-play row icon button button-primary player slider slider-fill slider-knob input popup status`, with the modifiers `active selected playing round error`. `themes/spotify-dark.css` lists them all and is the best starting point.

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

