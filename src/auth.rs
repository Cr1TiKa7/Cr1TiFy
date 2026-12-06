//! OAuth 2.0 Authorization Code flow with PKCE (no client secret needed),
//! a loopback callback server and a small on-disk session store.

use std::{
    path::PathBuf,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rand::RngExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::timeout,
};
use url::Url;

use crate::error::{Error, Result};

pub const AUTH_URL: &str = "https://accounts.spotify.com/authorize";
pub const TOKEN_URL: &str = "https://accounts.spotify.com/api/token";
/// Spotify no longer accepts `localhost`, only loopback IPs.
pub const DEFAULT_REDIRECT_URI: &str = "http://127.0.0.1:8888/callback";
pub const DEFAULT_SCOPES: &[&str] = &[
    "user-read-private",
    "user-read-email",
    "user-read-playback-state",
    "user-modify-playback-state",
    "user-read-currently-playing",
    "user-library-read",
    "user-library-modify",
    "user-follow-read",
    "user-follow-modify",
    "playlist-modify-private",
    "playlist-modify-public",
    "playlist-read-private",
    "playlist-read-collaborative",
    // Uploading a cover made of the albums of a playlist.
    "ugc-image-upload",
    // Top tracks and artists, and the recently played list, for the statistics page.
    "user-top-read",
    "user-read-recently-played",
    // Lets the web player (Web Playback SDK) play audio in a browser window.
    "streaming",
];

const CALLBACK_TIMEOUT: Duration = Duration::from_secs(300);
const PKCE_CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~";

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Token {
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: Option<String>,
    /// Unix timestamp (seconds) at which the access token expires.
    pub expires_at: u64,
    #[serde(default)]
    pub scope: String,
}

impl Token {
    /// True if the token is expired or expires within `margin_secs`.
    pub fn is_expiring(&self, margin_secs: u64) -> bool {
        now_secs() + margin_secs >= self.expires_at
    }
}

/// Everything needed to talk to the API after a login.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    pub client_id: String,
    pub redirect_uri: String,
    pub token: Token,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    scope: Option<String>,
    expires_in: u64,
}

#[derive(Deserialize)]
struct TokenError {
    error: String,
    #[serde(default)]
    error_description: Option<String>,
}

pub struct Pkce {
    pub verifier: String,
    pub challenge: String,
}

impl Pkce {
    pub fn generate() -> Self {
        Self::from_verifier(random_string(64, PKCE_CHARS))
    }

    pub fn from_verifier(verifier: String) -> Self {
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        Self {
            verifier,
            challenge,
        }
    }
}

fn random_string(len: usize, charset: &[u8]) -> String {
    let mut rng = rand::rng();
    (0..len)
        .map(|_| charset[rng.random_range(0..charset.len())] as char)
        .collect()
}

pub fn authorize_url(
    client_id: &str,
    redirect_uri: &str,
    scopes: &[&str],
    challenge: &str,
    state: &str,
) -> Result<String> {
    let mut url = Url::parse(AUTH_URL)?;
    url.query_pairs_mut()
        .append_pair("client_id", client_id)
        .append_pair("response_type", "code")
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("scope", &scopes.join(" "))
        .append_pair("code_challenge_method", "S256")
        .append_pair("code_challenge", challenge)
        .append_pair("state", state);
    Ok(url.into())
}

async fn token_request(
    http: &reqwest::Client,
    token_url: &str,
    form: &[(&str, &str)],
    previous_refresh: Option<&str>,
) -> Result<Token> {
    let resp = http.post(token_url).form(form).send().await?;
    let status = resp.status();
    let body = resp.text().await?;
    if !status.is_success() {
        let msg = match serde_json::from_str::<TokenError>(&body) {
            Ok(e) => match e.error_description {
                Some(d) => format!("{}: {d}", e.error),
                None => e.error,
            },
            Err(_) => format!("HTTP {status}"),
        };
        return Err(Error::Auth(msg));
    }
    let r: TokenResponse = serde_json::from_str(&body)?;
    Ok(Token {
        access_token: r.access_token,
        // Refreshing may not return a new refresh token, keep the old one then.
        refresh_token: r.refresh_token.or_else(|| previous_refresh.map(str::to_owned)),
        expires_at: now_secs() + r.expires_in,
        scope: r.scope.unwrap_or_default(),
    })
}

pub async fn exchange_code(
    http: &reqwest::Client,
    token_url: &str,
    client_id: &str,
    redirect_uri: &str,
    code: &str,
    verifier: &str,
) -> Result<Token> {
    token_request(
        http,
        token_url,
        &[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", redirect_uri),
            ("client_id", client_id),
            ("code_verifier", verifier),
        ],
        None,
    )
    .await
}

pub async fn refresh_token(
    http: &reqwest::Client,
    token_url: &str,
    client_id: &str,
    refresh_token: &str,
) -> Result<Token> {
    token_request(
        http,
        token_url,
        &[
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
            ("client_id", client_id),
        ],
        Some(refresh_token),
    )
    .await
}

/// Runs the full browser login. `on_url` receives the authorization URL so the
/// caller can open it or print it. The callback listener is bound before that,
/// so the redirect can never arrive too early.
pub async fn login(
    http: &reqwest::Client,
    client_id: &str,
    redirect_uri: &str,
    scopes: &[&str],
    on_url: impl FnOnce(&str),
) -> Result<Session> {
    let redirect = Url::parse(redirect_uri)?;
    let host = redirect
        .host_str()
        .ok_or_else(|| Error::Auth("redirect uri has no host".into()))?
        .to_owned();
    let port = redirect
        .port_or_known_default()
        .ok_or_else(|| Error::Auth("redirect uri has no port".into()))?;
    let listener = TcpListener::bind((host.as_str(), port)).await?;

    let pkce = Pkce::generate();
    let state = random_string(16, PKCE_CHARS);
    let url = authorize_url(client_id, redirect_uri, scopes, &pkce.challenge, &state)?;
    on_url(&url);

    let code = timeout(
        CALLBACK_TIMEOUT,
        wait_for_code(&listener, redirect.path(), &state),
    )
    .await
    .map_err(|_| Error::Auth("timed out waiting for the browser login".into()))??;

    let token = exchange_code(http, TOKEN_URL, client_id, redirect_uri, &code, &pkce.verifier).await?;
    Ok(Session {
        client_id: client_id.to_owned(),
        redirect_uri: redirect_uri.to_owned(),
        token,
    })
}

async fn wait_for_code(listener: &TcpListener, path: &str, state: &str) -> Result<String> {
    loop {
        let (mut stream, _) = listener.accept().await?;
        let mut buf = vec![0u8; 8192];
        let n = stream.read(&mut buf).await?;
        let request = String::from_utf8_lossy(&buf[..n]);
        match parse_callback(&request, path, state) {
            Ok(Some(code)) => {
                respond(&mut stream, 200, "Login successful. You can close this tab.").await;
                return Ok(code);
            }
            // Unrelated request such as /favicon.ico, keep waiting.
            Ok(None) => respond(&mut stream, 404, "Not found").await,
            Err(e) => {
                respond(&mut stream, 400, &format!("Login failed: {e}")).await;
                return Err(e);
            }
        }
    }
}

async fn respond(stream: &mut TcpStream, status: u16, message: &str) {
    let reason = if status == 200 { "OK" } else { "Error" };
    let body = format!("<!doctype html><title>Cr1TiFy</title><p>{message}</p>");
    let response = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.shutdown().await;
}

/// Parses the first request line of the redirect. `Ok(None)` means the request
/// was not for the callback path.
pub fn parse_callback(request: &str, path: &str, expected_state: &str) -> Result<Option<String>> {
    let target = request
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .ok_or_else(|| Error::Auth("malformed callback request".into()))?;
    let url = Url::parse(&format!("http://localhost{target}"))?;
    if url.path() != path {
        return Ok(None);
    }
    let mut code = None;
    let mut state = None;
    for (k, v) in url.query_pairs() {
        match k.as_ref() {
            "error" => return Err(Error::Auth(format!("authorization denied: {v}"))),
            "code" => code = Some(v.into_owned()),
            "state" => state = Some(v.into_owned()),
            _ => {}
        }
    }
    if state.as_deref() != Some(expected_state) {
        return Err(Error::Auth("state mismatch".into()));
    }
    code.map(Some)
        .ok_or_else(|| Error::Auth("callback had no code".into()))
}

/// Stores the session as JSON in the user's config directory.
#[derive(Debug, Clone)]
pub struct SessionStore {
    path: PathBuf,
}

impl SessionStore {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn default_path() -> Result<PathBuf> {
        let dir = dirs::config_dir()
            .ok_or_else(|| Error::Auth("no config directory on this system".into()))?;
        Ok(dir.join("cr1tify").join("session.json"))
    }

    pub fn open_default() -> Result<Self> {
        Ok(Self::new(Self::default_path()?))
    }

    pub fn path(&self) -> &std::path::Path {
        &self.path
    }

    pub fn load(&self) -> Result<Session> {
        match std::fs::read_to_string(&self.path) {
            Ok(text) => Ok(serde_json::from_str(&text)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(Error::NotLoggedIn),
            Err(e) => Err(e.into()),
        }
    }

    pub fn save(&self, session: &Session) -> Result<()> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&self.path, serde_json::to_string_pretty(session)?)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&self.path, std::fs::Permissions::from_mode(0o600))?;
        }
        Ok(())
    }

    /// Returns true if a session file existed.
    pub fn delete(&self) -> Result<bool> {
        match std::fs::remove_file(&self.path) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_matches_rfc7636_example() {
        let p = Pkce::from_verifier("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk".into());
        assert_eq!(p.challenge, "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
    }

    #[test]
    fn generated_verifier_is_valid() {
        let p = Pkce::generate();
        assert_eq!(p.verifier.len(), 64);
        assert!(p.verifier.bytes().all(|b| PKCE_CHARS.contains(&b)));
    }

    #[test]
    fn authorize_url_has_required_params() {
        let url = authorize_url("cid", "http://127.0.0.1:8888/callback", &["a", "b"], "chal", "st").unwrap();
        let url = Url::parse(&url).unwrap();
        let q: std::collections::HashMap<_, _> = url.query_pairs().into_owned().collect();
        assert_eq!(q["client_id"], "cid");
        assert_eq!(q["response_type"], "code");
        assert_eq!(q["scope"], "a b");
        assert_eq!(q["code_challenge_method"], "S256");
        assert_eq!(q["state"], "st");
    }

    #[test]
    fn callback_accepts_code_with_matching_state() {
        let req = "GET /callback?code=abc&state=xyz HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n";
        assert_eq!(parse_callback(req, "/callback", "xyz").unwrap().as_deref(), Some("abc"));
    }

    #[test]
    fn callback_rejects_wrong_state_and_errors() {
        let bad_state = "GET /callback?code=abc&state=nope HTTP/1.1\r\n\r\n";
        assert!(parse_callback(bad_state, "/callback", "xyz").is_err());
        let denied = "GET /callback?error=access_denied&state=xyz HTTP/1.1\r\n\r\n";
        assert!(parse_callback(denied, "/callback", "xyz").is_err());
    }

    #[test]
    fn callback_ignores_other_paths() {
        let req = "GET /favicon.ico HTTP/1.1\r\n\r\n";
        assert!(parse_callback(req, "/callback", "xyz").unwrap().is_none());
    }

    #[test]
    fn token_expiry_margin() {
        let t = Token {
            access_token: "a".into(),
            refresh_token: None,
            expires_at: now_secs() + 30,
            scope: String::new(),
        };
        assert!(t.is_expiring(60));
        assert!(!t.is_expiring(5));
    }

    #[test]
    fn store_roundtrip() {
        let dir = std::env::temp_dir().join(format!("cr1tify-test-{}", now_secs()));
        let store = SessionStore::new(dir.join("session.json"));
        assert!(matches!(store.load(), Err(Error::NotLoggedIn)));
        let session = Session {
            client_id: "cid".into(),
            redirect_uri: DEFAULT_REDIRECT_URI.into(),
            token: Token {
                access_token: "at".into(),
                refresh_token: Some("rt".into()),
                expires_at: 1,
                scope: "s".into(),
            },
        };
        store.save(&session).unwrap();
        assert_eq!(store.load().unwrap().token.refresh_token.as_deref(), Some("rt"));
        assert!(store.delete().unwrap());
        assert!(!store.delete().unwrap());
        let _ = std::fs::remove_dir_all(dir);
    }
}
