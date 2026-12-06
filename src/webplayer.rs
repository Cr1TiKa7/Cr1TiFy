//! The built-in player: Cr1TiFy as a Spotify Connect device that plays the audio itself,
//! so the app works without the official Spotify app.
//!
//! The audio comes from Spotify's own Web Playback SDK, the officially supported way for a
//! third party app to play Spotify audio. It runs in a hidden web view inside the app window
//! (WebView2, which has the DRM support the SDK needs) and talks to this module over a local
//! web server on 127.0.0.1:
//!
//! * `GET  /p/<secret>/`        the player page
//! * `GET  /p/<secret>/token`   a fresh access token for the SDK
//! * `POST /p/<secret>/status`  progress and errors from the page, including the device ID
//! * `POST /p/<secret>/spectrum` the sound spectrum for the visualizer (only while it is wanted)
//!
//! The secret is random per start, so no other page can read the token. When the SDK reports
//! its device, it is registered as the fallback device of the [`Client`]: "play" works even
//! when no other device is active. Everything else (lists, queue, seek, volume) goes through
//! the Web API to that device like to any other. Needs Spotify Premium and the `streaming`
//! scope (log in again with `cr1tify login` after an update from an older version).

use std::{sync::Arc, time::Duration};

use rand::RngExt;
use serde::Deserialize;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

use crate::{client::Client, error::Result};

/// The name of the device in the Spotify device list.
pub const DEVICE_NAME: &str = "Cr1TiFy";
/// How long to wait for the page to report its device before giving up.
const READY_TIMEOUT: Duration = Duration::from_secs(45);
const MAX_REQUEST: usize = 64 * 1024;

/// What the player tells the window while it starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    Info(String),
    Error(String),
}

/// How many bars the spectrum has, from low to high pitch.
pub const SPECTRUM_BINS: usize = 48;
/// The spectrum is only sent while the window asked for it this recently.
const SPECTRUM_WANTED_MS: u64 = 2_000;
/// An old spectrum (the sound stopped, another device plays) counts as none.
const SPECTRUM_FRESH_MS: u64 = 1_000;

static SPECTRUM: std::sync::Mutex<([u8; SPECTRUM_BINS], u64)> = std::sync::Mutex::new(([0; SPECTRUM_BINS], 0));
static SPECTRUM_ASKED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn now_millis() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// Tells the player page that the window shows the visualizer: call it every frame it is shown.
pub fn want_spectrum() {
    SPECTRUM_ASKED.store(now_millis(), std::sync::atomic::Ordering::Relaxed);
}

fn spectrum_wanted() -> bool {
    now_millis().saturating_sub(SPECTRUM_ASKED.load(std::sync::atomic::Ordering::Relaxed)) < SPECTRUM_WANTED_MS
}

/// The newest spectrum of the sound the built-in player makes, bars of 0 to 255, or `None`
/// when there is none (nothing plays, or the sound comes from another device).
pub fn spectrum() -> Option<[u8; SPECTRUM_BINS]> {
    let (bins, at) = *SPECTRUM.lock().unwrap_or_else(|e| e.into_inner());
    (now_millis().saturating_sub(at) < SPECTRUM_FRESH_MS).then_some(bins)
}

fn store_spectrum(body: &[u8]) {
    if let Ok(bins) = <[u8; SPECTRUM_BINS]>::try_from(body) {
        *SPECTRUM.lock().unwrap_or_else(|e| e.into_inner()) = (bins, now_millis());
    }
}

const VOLUME_FILE: &str = "volume.txt";
/// The volume of the first start, in percent.
const DEFAULT_VOLUME: u8 = 50;

fn read_volume(dir: &std::path::Path) -> u8 {
    std::fs::read_to_string(dir.join(VOLUME_FILE))
        .ok()
        .and_then(|t| t.trim().parse::<u8>().ok())
        .map_or(DEFAULT_VOLUME, |v| v.min(100))
}

fn write_volume(dir: &std::path::Path, percent: u8) {
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::write(dir.join(VOLUME_FILE), percent.min(100).to_string());
}

/// The volume (percent) the user set last. The player page starts with it, so the app does
/// not come back at 50 % after a restart.
pub fn load_volume() -> u8 {
    crate::equalizer::config_dir().map_or(DEFAULT_VOLUME, |d| read_volume(&d))
}

/// Remembers the volume (percent). Does nothing in tests, so they leave the real one alone.
pub fn save_volume(percent: u8) {
    if cfg!(test) {
        return;
    }
    if let Some(dir) = crate::equalizer::config_dir() {
        write_volume(&dir, percent);
    }
}

const PAGE: &str = r#"<!doctype html>
<html><head><meta charset="utf-8"><title>Cr1TiFy player</title>
<style>
  body { font-family: "Segoe UI", sans-serif; background: #181818; color: #fff; margin: 18px; }
  h3 { margin: 0 0 8px; } p { margin: 4px 0; color: #b3b3b3; font-size: 13px; }
  #s { color: #1ed760; font-size: 14px; } #s.err { color: #ff6b6b; }
</style></head><body>
<h3>Cr1TiFy player</h3>
<p id="s">Starting...</p>
<p>This window plays the audio. Keep it open, you can minimize it.</p>
<script>
const base = location.pathname;
const el = document.getElementById('s');
function report(kind, text, extra) {
  el.textContent = text; el.className = kind === 'error' ? 'err' : '';
  fetch(base + 'status', { method: 'POST', body: JSON.stringify(Object.assign({ kind, text }, extra || {})) }).catch(() => {});
}
window.onSpotifyWebPlaybackSDKReady = () => {
  const player = new Spotify.Player({
    name: '__NAME__',
    volume: __VOLUME__,
    getOAuthToken: cb => fetch(base + 'token').then(r => r.json()).then(j => cb(j.access_token)),
  });
  player.addListener('ready', ({ device_id }) => report('ready', 'Ready, playing as "__NAME__"', { device_id }));
  player.addListener('not_ready', () => report('error', 'The player went offline'));
  for (const e of ['initialization_error', 'authentication_error', 'account_error', 'playback_error']) {
    player.addListener(e, ({ message }) => report('error', e.replace('_', ' ') + ': ' + message));
  }
  player.addListener('player_state_changed', st => {
    if (!st) { el.textContent = 'Idle'; return; }
    const t = st.track_window.current_track;
    fetch(base + 'status', { method: 'POST', body: JSON.stringify({ kind: 'debug', text: JSON.stringify({ paused: st.paused, pos: st.position, loading: st.loading, track: t.name }) }) }).catch(() => {});
    el.textContent = (st.paused ? 'Paused: ' : 'Playing: ') + t.name + ' ' + Math.floor(st.position / 1000) + 's' + (st.loading ? ' (loading)' : '');
  });
  player.addListener('autoplay_failed', () => { el.textContent = 'Autoplay blocked: click once in this window'; el.className = 'err'; });
  player.connect().then(ok => { if (!ok) report('error', 'Could not connect to Spotify'); });
};
</script>
<script src="https://sdk.scdn.co/spotify-player.js"></script>
</body></html>
"#;

#[derive(Debug, Deserialize)]
struct StatusBody {
    kind: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    device_id: Option<String>,
}

/// The equalizer settings the window edits and the player page polls.
pub type SharedEq = Arc<std::sync::Mutex<crate::equalizer::Settings>>;

/// One audio output the player page can play on.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct OutputDevice {
    pub id: String,
    pub label: String,
}

/// Which audio output the player uses, shared between the window and the player page.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Output {
    /// The name of the chosen device. Empty means the system default.
    pub selected: String,
    /// Counts up whenever the window wants a fresh list of devices.
    pub refresh: u64,
    /// The devices the page found, after the last refresh.
    pub devices: Vec<OutputDevice>,
    /// Why the page could not use the chosen device or list the devices, if it could not.
    pub problem: Option<String>,
}

pub type SharedOutput = Arc<std::sync::Mutex<Output>>;

/// Script that runs in every frame of the player view, including the SDK's own iframe where
/// the audio element lives. It puts the equalizer between that element and the speakers:
/// preamp, ten filters and a limiter, with the values polled from `eq_url`. When the
/// equalizer is off the audio goes straight to the speakers. The iframe is another origin,
/// so it reports with `no-cors` and `eq_url` answers with a CORS header.
pub fn hook_script(status_url: &str, eq_url: &str) -> String {
    let bands = crate::equalizer::BANDS.map(|b| b.to_string()).join(",");
    HOOK.replace("__STATUS__", status_url).replace("__EQ__", eq_url).replace("__BANDS__", &bands).replace("__BARS__", &SPECTRUM_BINS.to_string())
}

const HOOK: &str = r#"(() => {
  const statusUrl = '__STATUS__', eqUrl = '__EQ__', freqs = [__BANDS__];
  const send = o => fetch(statusUrl, { method: 'POST', mode: 'no-cors', body: JSON.stringify({ kind: 'debug', text: JSON.stringify(o) }) }).catch(() => {});
  const answer = (kind, text) => fetch(statusUrl, { method: 'POST', mode: 'no-cors', body: JSON.stringify({ kind, text }) }).catch(() => {});
  // The SDK's frame may only choose the audio output and list the devices if the page that
  // embeds it allows that. Every frame the page creates gets those two permissions.
  const extra = 'microphone *; speaker-selection *';
  const makeFrame = Document.prototype.createElement;
  Document.prototype.createElement = function (tag) {
    const el = makeFrame.apply(this, arguments);
    if (typeof tag === 'string' && tag.toLowerCase() === 'iframe') {
      const set = el.setAttribute;
      el.setAttribute = function (name, value) { return set.call(this, name, String(name).toLowerCase() === 'allow' ? value + '; ' + extra : value); };
      try {
        Object.defineProperty(el, 'allow', { configurable: true, get: () => el.getAttribute('allow') || '', set: v => set.call(el, 'allow', v + '; ' + extra) });
      } catch (e) {}
      set.call(el, 'allow', extra);
    }
    return el;
  };
  // Device names are only visible once the page has had the microphone for a moment, which
  // is asked for just when a device is chosen or the list is wanted, and let go at once.
  async function outputs() {
    let all = await navigator.mediaDevices.enumerateDevices();
    if (all.some(d => d.kind === 'audiooutput' && !d.label)) {
      const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
      stream.getTracks().forEach(t => t.stop());
      all = await navigator.mediaDevices.enumerateDevices();
    }
    return all.filter(d => d.kind === 'audiooutput' && d.deviceId !== 'default' && d.deviceId !== 'communications');
  }
  // The page itself lists the outputs whenever the window asks, so this works before the
  // first song has played. Only the names are used, the ids differ from frame to frame.
  if (window === window.top) {
    let seen = 0;
    setInterval(() => fetch(eqUrl, { cache: 'no-store' }).then(r => r.json()).then(s => {
      if (s.refresh === seen) return;
      seen = s.refresh;
      outputs().then(list => answer('devices', JSON.stringify(list.map(d => ({ id: d.deviceId, label: d.label })))))
        .catch(e => answer('output', 'The outputs cannot be listed: ' + String(e && e.message || e)));
    }).catch(() => {}), 800);
  }
  const hooked = new WeakSet();
  const origPlay = HTMLMediaElement.prototype.play;
  HTMLMediaElement.prototype.play = function () {
    if (!hooked.has(this)) { hooked.add(this); try { attach(this); } catch (e) { send({ eqError: String(e) }); } }
    return origPlay.apply(this, arguments);
  };
  function attach(el) {
    const ctx = new AudioContext();
    const src = ctx.createMediaElementSource(el);
    const pre = ctx.createGain();
    const filters = freqs.map((f, i) => {
      const n = ctx.createBiquadFilter();
      n.type = i === 0 ? 'lowshelf' : i === freqs.length - 1 ? 'highshelf' : 'peaking';
      n.frequency.value = f; n.Q.value = 1.1; n.gain.value = 0;
      return n;
    });
    // Catches the peaks a boost can create, so they do not clip.
    const limiter = ctx.createDynamicsCompressor();
    limiter.threshold.value = -2; limiter.knee.value = 0; limiter.ratio.value = 20;
    limiter.attack.value = 0.003; limiter.release.value = 0.12;
    // Loudness balance: a gentle compressor over the whole sound. The browser adds make-up
    // gain itself, so quiet parts come up while loud ones stay where they are.
    const leveler = ctx.createDynamicsCompressor();
    const levels = [null, { t: -26, k: 24, r: 3 }, { t: -32, k: 20, r: 5 }, { t: -40, k: 12, r: 9 }];
    leveler.attack.value = 0.02; leveler.release.value = 0.3;
    // The fade between songs: a gain right behind the element that goes down in the last
    // seconds of a song and up in the first seconds of the next. It follows the position of
    // the element, so a seek or a pause needs no care of its own.
    const fade = ctx.createGain();
    src.connect(fade);
    let fadeSecs = 0;
    const gainAt = (t, d) => {
      if (!fadeSecs || !isFinite(d) || d <= 0 || !isFinite(t)) return 1;
      const n = Math.min(fadeSecs, d / 2);
      return Math.max(0, Math.min(1, t / n, (d - t) / n));
    };
    let ticks = 0;
    setInterval(() => {
      const now = ctx.currentTime, t = el.currentTime, d = el.duration;
      // With CR1TIFY_PLAYER_DEBUG set this shows what the fade goes by, every two seconds.
      if (fadeSecs && !el.paused && ++ticks % 20 === 0) send({ fadeAt: t, fadeOf: d, gain: fade.gain.value });
      fade.gain.cancelScheduledValues(now);
      fade.gain.setValueAtTime(gainAt(t, d), now);
      fade.gain.linearRampToValueAtTime(gainAt(el.paused ? t : t + 0.1 * el.playbackRate, d), now + 0.1);
    }, 100);
    let on = null, last = '', wantSink = null;
    const useSink = async () => {
      try {
        let id = '';
        if (wantSink) {
          const found = (await outputs()).find(d => d.label === wantSink);
          if (!found) throw new Error('The output "' + wantSink + '" is not available, the system default is used');
          id = found.deviceId;
        }
        await ctx.setSinkId(id);
        answer('output', '');
      } catch (e) {
        ctx.setSinkId('').catch(() => {});
        answer('output', String(e && e.message || e));
      }
    };
    // The chain is built from what is switched on: equalizer, loudness balance, limiter. With
    // nothing on, the audio goes straight to the speakers.
    // The visualizer listens to what leaves the chain. It is only read while the window shows it.
    const analyser = ctx.createAnalyser();
    analyser.fftSize = 2048; analyser.smoothingTimeConstant = 0.55;
    const spec = new Uint8Array(analyser.frequencyBinCount);
    const specUrl = eqUrl.replace(/eq$/, 'spectrum');
    const BARS = __BARS__, LOW = 40, HIGH = 16000;
    let viz = false;
    setInterval(() => {
      if (!viz || ctx.state !== 'running') return;
      analyser.getByteFrequencyData(spec);
      const nyquist = ctx.sampleRate / 2, out = new Uint8Array(BARS);
      for (let i = 0; i < BARS; i++) {
        const lo = LOW * Math.pow(HIGH / LOW, i / BARS), hi = LOW * Math.pow(HIGH / LOW, (i + 1) / BARS);
        const a = Math.floor(lo / nyquist * spec.length), b = Math.max(a + 1, Math.ceil(hi / nyquist * spec.length));
        let m = 0;
        for (let k = a; k < b && k < spec.length; k++) m = Math.max(m, spec[k]);
        out[i] = m;
      }
      fetch(specUrl, { method: 'POST', mode: 'no-cors', body: out }).catch(() => {});
    }, 50);
    const route = (eq, level, lim) => {
      const key = [eq, level, lim].join();
      if (key === on) return;
      on = key;
      fade.disconnect();
      [pre, ...filters, leveler, limiter].forEach(n => { try { n.disconnect(); } catch (e) {} });
      const nodes = [];
      if (eq) nodes.push(pre, ...filters);
      if (level) nodes.push(leveler);
      if (eq || lim) nodes.push(limiter);
      let prev = fade;
      nodes.forEach(n => { prev.connect(n); prev = n; });
      prev.connect(ctx.destination);
      prev.connect(analyser);
    };
    route(false, 0, false);
    const poll = () => fetch(eqUrl, { cache: 'no-store' }).then(r => r.json()).then(s => {
      viz = !!s.viz;
      fadeSecs = s.fade | 0;
      if ((s.output || '') !== wantSink) { wantSink = s.output || ''; useSink(); }
      const key = JSON.stringify(s);
      if (key !== last) {
        last = key;
        pre.gain.setTargetAtTime(Math.pow(10, s.preamp / 20), ctx.currentTime, 0.03);
        filters.forEach((n, i) => n.gain.setTargetAtTime(s.gains[i] || 0, ctx.currentTime, 0.03));
        const lv = levels[s.leveling | 0];
        if (lv) {
          leveler.threshold.setTargetAtTime(lv.t, ctx.currentTime, 0.03);
          leveler.knee.setTargetAtTime(lv.k, ctx.currentTime, 0.03);
          leveler.ratio.setTargetAtTime(lv.r, ctx.currentTime, 0.03);
        }
        route(!!s.enabled, lv ? 1 : 0, !!s.limiter);
        send({ eq: s.enabled ? s.preset : 'off', leveling: s.leveling | 0, limiter: !!s.limiter, fade: s.fade | 0 });
      }
    }).catch(() => {});
    poll();
    setInterval(poll, 400);
    send({ eqReady: true, frame: location.hostname, mediaKeys: !!el.mediaKeys });
  }
})();"#;

/// One parsed HTTP request.
#[derive(Debug, PartialEq, Eq)]
struct Request {
    method: String,
    path: String,
    host: String,
    body: Vec<u8>,
}

/// Parses a request once the whole head is there. `Ok(None)` means more bytes are needed.
fn parse_request(buf: &[u8]) -> std::result::Result<Option<Request>, &'static str> {
    let Some(head_end) = buf.windows(4).position(|w| w == b"\r\n\r\n") else {
        return Ok(None);
    };
    let head = std::str::from_utf8(&buf[..head_end]).map_err(|_| "bad encoding")?;
    let mut lines = head.split("\r\n");
    let mut first = lines.next().unwrap_or("").split(' ');
    let (method, path) = (first.next().unwrap_or(""), first.next().unwrap_or(""));
    if method.is_empty() || path.is_empty() {
        return Err("bad request line");
    }
    let (mut host, mut length) = (String::new(), 0usize);
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            match name.trim().to_ascii_lowercase().as_str() {
                "host" => host = value.trim().to_owned(),
                "content-length" => length = value.trim().parse().map_err(|_| "bad length")?,
                _ => {}
            }
        }
    }
    if length > MAX_REQUEST {
        return Err("too large");
    }
    let body_start = head_end + 4;
    if buf.len() < body_start + length {
        return Ok(None);
    }
    Ok(Some(Request {
        method: method.to_owned(),
        path: path.to_owned(),
        host,
        body: buf[body_start..body_start + length].to_vec(),
    }))
}

fn response(status: &str, content_type: &str, body: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

/// A local web server for the player page. Hands out the page, tokens and takes status reports.
struct Server {
    listener: TcpListener,
    secret: String,
    eq: SharedEq,
    output: SharedOutput,
}

impl Server {
    async fn bind(eq: SharedEq, output: SharedOutput) -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let secret: String = (0..24)
            .map(|_| char::from(b"abcdefghijklmnopqrstuvwxyz0123456789"[rand::rng().random_range(0..36)]))
            .collect();
        Ok(Self { listener, secret, eq, output })
    }

    fn url(&self) -> Result<String> {
        Ok(format!("http://127.0.0.1:{}/p/{}/", self.listener.local_addr()?.port(), self.secret))
    }

    /// Serves requests until the page reports a device, then keeps serving in the background
    /// (the SDK asks for new tokens for as long as it runs). Reports go to `notify`.
    async fn serve(self, client: Arc<Client>, notify: Arc<dyn Fn(Notice) + Send + Sync>) {
        let prefix = format!("/p/{}/", self.secret);
        loop {
            let Ok((stream, _)) = self.listener.accept().await else { break };
            let (client, notify, prefix, eq, output) =
                (client.clone(), notify.clone(), prefix.clone(), self.eq.clone(), self.output.clone());
            tokio::spawn(async move {
                let _ = handle(stream, &prefix, &client, &*notify, &eq, &output).await;
            });
        }
    }
}

async fn handle(
    mut stream: TcpStream,
    prefix: &str,
    client: &Client,
    notify: &(dyn Fn(Notice) + Send + Sync),
    eq: &SharedEq,
    output: &SharedOutput,
) -> std::io::Result<()> {
    let mut buf = Vec::new();
    let request = loop {
        let mut chunk = [0u8; 4096];
        let n = tokio::time::timeout(Duration::from_secs(10), stream.read(&mut chunk))
            .await
            .map_err(|_| std::io::ErrorKind::TimedOut)??;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&chunk[..n]);
        match parse_request(&buf) {
            Ok(Some(req)) => break req,
            Ok(None) if buf.len() < MAX_REQUEST => {}
            _ => return stream.write_all(&response("400 Bad Request", "text/plain", "bad request")).await,
        }
    };
    let reply = route(&request, prefix, client, notify, eq, output).await;
    stream.write_all(&reply).await
}

async fn route(
    req: &Request,
    prefix: &str,
    client: &Client,
    notify: &(dyn Fn(Notice) + Send + Sync),
    eq: &SharedEq,
    output: &SharedOutput,
) -> Vec<u8> {
    // A page of another site must not be able to reach the token through a rebinding trick.
    if !req.host.starts_with("127.0.0.1") {
        return response("403 Forbidden", "text/plain", "forbidden");
    }
    let Some(rest) = req.path.strip_prefix(prefix) else {
        return response("404 Not Found", "text/plain", "not found");
    };
    match (req.method.as_str(), rest) {
        ("GET", "") => response("200 OK", "text/html; charset=utf-8", &PAGE.replace("__NAME__", DEVICE_NAME).replace("__VOLUME__", &format!("{:.2}", load_volume() as f32 / 100.0))),
        ("GET", "token") => match client.token().await {
            Ok(token) => response("200 OK", "application/json", &serde_json::json!({ "access_token": token }).to_string()),
            Err(e) => response("500 Internal Server Error", "text/plain", &e.to_string()),
        },
        ("GET", "eq") => {
            let settings = eq.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let mut body = serde_json::to_value(&settings).unwrap_or_else(|_| serde_json::json!({}));
            {
                let out = output.lock().unwrap_or_else(|e| e.into_inner());
                body["output"] = out.selected.clone().into();
                body["refresh"] = out.refresh.into();
            }
            body["viz"] = spectrum_wanted().into();
            let body = body.to_string();
            // The SDK frame is another origin and has to be allowed to read this.
            let mut reply = response("200 OK", "application/json", &body);
            let head_end = reply.windows(2).position(|w| w == b"\r\n").unwrap_or(0);
            reply.splice(head_end + 2..head_end + 2, b"Access-Control-Allow-Origin: *\r\n".iter().copied());
            reply
        }
        ("POST", "spectrum") => {
            store_spectrum(&req.body);
            response("204 No Content", "text/plain", "")
        }
        ("POST", "status") => {
            if let Ok(status) = serde_json::from_slice::<StatusBody>(&req.body) {
                apply_status(status, client, notify, output);
            }
            response("204 No Content", "text/plain", "")
        }
        _ => response("404 Not Found", "text/plain", "not found"),
    }
}

fn apply_status(status: StatusBody, client: &Client, notify: &(dyn Fn(Notice) + Send + Sync), output: &SharedOutput) {
    if status.kind != "debug" && std::env::var_os("CR1TIFY_PLAYER_DEBUG").is_some() {
        eprintln!("[player] {}: {}", status.kind, status.text);
    }
    match (status.kind.as_str(), status.device_id) {
        ("ready", Some(id)) => {
            client.set_fallback_device(Some(id));
            notify(Notice::Info(format!("Built-in player ready as \"{DEVICE_NAME}\"")));
        }
        ("error", _) => {
            client.set_fallback_device(None);
            notify(Notice::Error(format!("Built-in player: {}", status.text)));
        }
        ("devices", _) => {
            if let Ok(devices) = serde_json::from_str::<Vec<OutputDevice>>(&status.text) {
                output.lock().unwrap_or_else(|e| e.into_inner()).devices = devices;
            }
        }
        // The page answers every try to use a device or to list them; empty text is success.
        ("output", _) => {
            output.lock().unwrap_or_else(|e| e.into_inner()).problem = Some(status.text).filter(|t| !t.is_empty());
        }
        ("debug", _) if std::env::var_os("CR1TIFY_PLAYER_DEBUG").is_some() => eprintln!("[player] {}", status.text),
        _ => {}
    }
}

/// Starts the player's local server in the background. The returned channel yields the page
/// URL as soon as the server listens; the window shows it in a hidden web view (see
/// [`crate::gui`]), so there is just one window. Progress and problems go to `notify`.
pub fn spawn(client: Arc<Client>, eq: SharedEq, output: SharedOutput, notify: impl Fn(Notice) + Send + Sync + 'static) -> std::sync::mpsc::Receiver<String> {
    let (url_tx, url_rx) = std::sync::mpsc::channel();
    tokio::spawn(async move {
        let notify: Arc<dyn Fn(Notice) + Send + Sync> = Arc::new(notify);
        if let Err(e) = run(client, eq, output, notify.clone(), url_tx).await {
            notify(Notice::Error(e.to_string()));
        }
    });
    url_rx
}

async fn run(
    client: Arc<Client>,
    eq: SharedEq,
    output: SharedOutput,
    notify: Arc<dyn Fn(Notice) + Send + Sync>,
    url_tx: std::sync::mpsc::Sender<String>,
) -> Result<()> {
    notify(Notice::Info("Starting the built-in player...".into()));
    let server = Server::bind(eq, output).await?;
    let _ = url_tx.send(server.url()?);
    tokio::spawn(server.serve(client.clone(), notify.clone()));
    tokio::time::sleep(READY_TIMEOUT).await;
    if !client.has_fallback_device() {
        notify(Notice::Error(
            "The built-in player did not start. Log in again with `cr1tify login` if the streaming scope is missing, and check that the Edge WebView2 runtime is installed".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    #[test]
    fn the_last_volume_is_remembered() {
        let dir = std::env::temp_dir().join(format!("cr1tify-volume-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(read_volume(&dir), 50);
        write_volume(&dir, 23);
        assert_eq!(read_volume(&dir), 23);
        write_volume(&dir, 250);
        assert_eq!(read_volume(&dir), 100);
        std::fs::write(dir.join(VOLUME_FILE), "loud").unwrap();
        assert_eq!(read_volume(&dir), 50);
        std::fs::remove_dir_all(&dir).unwrap();
    }
    use crate::auth::{Session, Token};

    fn client() -> Arc<Client> {
        let session = Session {
            client_id: "cid".into(),
            redirect_uri: "http://127.0.0.1:8888/callback".into(),
            token: Token {
                access_token: "tok123".into(),
                refresh_token: None,
                expires_at: u64::MAX,
                scope: String::new(),
            },
        };
        Arc::new(Client::new(session, None))
    }

    #[test]
    fn the_hook_script_carries_the_urls_and_all_bands() {
        let script = hook_script("http://127.0.0.1:1/p/x/status", "http://127.0.0.1:1/p/x/eq");
        assert!(script.contains("'http://127.0.0.1:1/p/x/status'") && script.contains("'http://127.0.0.1:1/p/x/eq'"));
        assert!(script.contains("freqs = [32,64,125,250,500,1000,2000,4000,8000,16000]"));
        assert!(script.contains("const BARS = 48"));
        // The fade between songs follows the position of the element and the polled setting.
        assert!(script.contains("fadeSecs = s.fade | 0") && script.contains("el.currentTime") && script.contains("let prev = fade;"));
        assert!(!script.contains("__"), "every placeholder is filled");
    }

    #[test]
    fn parses_requests_incrementally() {
        let raw = b"POST /p/x/status HTTP/1.1\r\nHost: 127.0.0.1:5\r\nContent-Length: 4\r\n\r\nabcd";
        assert_eq!(parse_request(&raw[..20]), Ok(None));
        // Head complete but the body is not.
        assert_eq!(parse_request(&raw[..raw.len() - 1]), Ok(None));
        let req = parse_request(raw).unwrap().unwrap();
        assert_eq!((req.method.as_str(), req.path.as_str(), req.host.as_str()), ("POST", "/p/x/status", "127.0.0.1:5"));
        assert_eq!(req.body, b"abcd");
        assert!(parse_request(b"\r\n\r\n").is_err());
        assert!(parse_request(b"GET / HTTP/1.1\r\nContent-Length: 99999999\r\n\r\n").is_err());
    }

    async fn request(port: u16, raw: &str) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        s.write_all(raw.as_bytes()).await.unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).await.unwrap();
        out
    }

    #[tokio::test]
    async fn the_spectrum_is_asked_for_and_taken_in_only_when_whole() {
        let eq: SharedEq = Arc::new(std::sync::Mutex::new(crate::equalizer::Settings::default()));
        let server = Server::bind(eq, SharedOutput::default()).await.unwrap();
        let url = server.url().unwrap();
        let port: u16 = url.split(':').nth(2).unwrap().split('/').next().unwrap().parse().unwrap();
        let secret = server.secret.clone();
        let notify: Arc<dyn Fn(Notice) + Send + Sync> = Arc::new(|_| {});
        tokio::spawn(server.serve(client(), notify));
        let eq_request = format!("GET /p/{secret}/eq HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n");
        let get_eq = || request(port, &eq_request);

        // Nobody asked yet: the page is told not to send.
        SPECTRUM_ASKED.store(0, std::sync::atomic::Ordering::Relaxed);
        assert!(get_eq().await.contains(r#""viz":false"#));
        want_spectrum();
        assert!(get_eq().await.contains(r#""viz":true"#));

        // A whole spectrum is kept, a broken one is not.
        let post = |body: &str| format!("POST /p/{secret}/spectrum HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: {}\r\n\r\n{body}", body.len());
        assert!(request(port, &post("short")).await.starts_with("HTTP/1.1 204"));
        assert_eq!(spectrum(), None, "five bytes are no spectrum");
        let whole = "A".repeat(SPECTRUM_BINS);
        assert!(request(port, &post(&whole)).await.starts_with("HTTP/1.1 204"));
        assert_eq!(spectrum(), Some([b'A'; SPECTRUM_BINS]));
        // An old one counts as none.
        SPECTRUM.lock().unwrap().1 = 1;
        assert_eq!(spectrum(), None);
    }

    #[tokio::test]
    async fn serves_page_token_and_status_only_under_the_secret() {
        let client = client();
        let notices = Arc::new(Mutex::new(Vec::new()));
        let sink = notices.clone();
        let notify: Arc<dyn Fn(Notice) + Send + Sync> = Arc::new(move |n| sink.lock().unwrap().push(n));
        let eq: SharedEq = Arc::new(std::sync::Mutex::new(crate::equalizer::Settings::default()));
        let output = SharedOutput::default();
        let server = Server::bind(eq.clone(), output.clone()).await.unwrap();
        let url = server.url().unwrap();
        let port: u16 = url.split(':').nth(2).unwrap().split('/').next().unwrap().parse().unwrap();
        let secret = server.secret.clone();
        tokio::spawn(server.serve(client.clone(), notify));

        let page = request(port, &format!("GET /p/{secret}/ HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n")).await;
        assert!(page.starts_with("HTTP/1.1 200 OK"), "{page}");
        assert!(page.contains("Spotify.Player") && page.contains("name: 'Cr1TiFy'"));

        let token = request(port, &format!("GET /p/{secret}/token HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n")).await;
        assert!(token.contains(r#""access_token":"tok123""#), "{token}");

        // The equalizer values are readable by the SDK frame (CORS) and follow the window.
        eq.lock().unwrap().enabled = true;
        eq.lock().unwrap().gains[0] = 6.0;
        eq.lock().unwrap().fade = 5;
        let eq_reply = request(port, &format!("GET /p/{secret}/eq HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n")).await;
        assert!(eq_reply.starts_with("HTTP/1.1 200 OK"), "{eq_reply}");
        assert!(eq_reply.contains("Access-Control-Allow-Origin: *"), "{eq_reply}");
        assert!(eq_reply.contains(r#""enabled":true"#) && eq_reply.contains(r#""gains":[6.0,"#), "{eq_reply}");
        assert!(eq_reply.contains(r#""fade":5"#), "{eq_reply}");
        assert!(!page.contains("Access-Control-Allow-Origin"), "only the equalizer values are open to other origins");

        // The chosen output goes the same way, and the page reports the devices it found.
        output.lock().unwrap().selected = "Headphones".into();
        output.lock().unwrap().refresh = 3;
        let eq_reply = request(port, &format!("GET /p/{secret}/eq HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n")).await;
        assert!(eq_reply.contains(r#""output":"Headphones""#) && eq_reply.contains(r#""refresh":3"#), "{eq_reply}");
        let post = |body: &str| {
            format!("POST /p/{secret}/status HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: {}\r\n\r\n{body}", body.len())
        };
        let devices = r#"{"kind":"devices","text":"[{\"id\":\"a\",\"label\":\"Headphones\"}]"}"#;
        assert!(request(port, &post(devices)).await.starts_with("HTTP/1.1 204"));
        assert_eq!(output.lock().unwrap().devices, [OutputDevice { id: "a".into(), label: "Headphones".into() }]);
        request(port, &post(r#"{"kind":"output","text":"gone"}"#)).await;
        assert_eq!(output.lock().unwrap().problem.as_deref(), Some("gone"));
        request(port, &post(r#"{"kind":"output","text":""}"#)).await;
        assert_eq!(output.lock().unwrap().problem, None);

        // Wrong secret, wrong host: nothing is handed out.
        let wrong = request(port, &format!("GET /p/nope/token HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n")).await;
        assert!(wrong.starts_with("HTTP/1.1 404") && !wrong.contains("tok123"));
        let rebind = request(port, &format!("GET /p/{secret}/token HTTP/1.1\r\nHost: evil.example\r\n\r\n")).await;
        assert!(rebind.starts_with("HTTP/1.1 403") && !rebind.contains("tok123"));

        // The page reports its device: it becomes the fallback and the window is told.
        let body = r#"{"kind":"ready","text":"ok","device_id":"dev42"}"#;
        let status = request(
            port,
            &format!("POST /p/{secret}/status HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: {}\r\n\r\n{body}", body.len()),
        )
        .await;
        assert!(status.starts_with("HTTP/1.1 204"), "{status}");
        assert!(client.has_fallback_device());
        assert_eq!(notices.lock().unwrap().last(), Some(&Notice::Info("Built-in player ready as \"Cr1TiFy\"".into())));

        // An error from the page clears the fallback again.
        let body = r#"{"kind":"error","text":"account error: premium required"}"#;
        request(
            port,
            &format!("POST /p/{secret}/status HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: {}\r\n\r\n{body}", body.len()),
        )
        .await;
        assert!(!client.has_fallback_device());
        assert!(matches!(notices.lock().unwrap().last(), Some(Notice::Error(t)) if t.contains("premium")));
    }
}
