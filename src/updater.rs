//! Finds out whether a newer version is published and, when the user agrees, installs it.
//!
//! Releases live on GitHub. The window asks the latest release once at start, shows a bar
//! when it is newer than this build and lets the user choose: update now, later, or skip
//! that version. Nothing is downloaded or replaced without that choice.
//!
//! The installer takes the single `cr1tify-gui-windows-x64.exe` of the release, checks its
//! SHA-256 against `SHA256SUMS.txt` of the same release, moves the running exe aside and
//! puts the new one in its place (a running exe can be renamed but not overwritten on
//! Windows). The old file is removed at the next start.

use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    equalizer::config_dir,
    error::{Error, Result},
};

pub const REPO: &str = "Cr1TiKa7/Cr1TiFy";
pub const API_BASE: &str = "https://api.github.com";
/// The version of this build.
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
/// The file of a release that holds the window program.
pub const GUI_ASSET: &str = "cr1tify-gui-windows-x64.exe";
const SUMS_ASSET: &str = "SHA256SUMS.txt";
/// Downloads come only from the releases of this repository.
const DOWNLOAD_PREFIX: &str = "https://github.com/Cr1TiKa7/Cr1TiFy/releases/download/";
const MAX_DOWNLOAD: u64 = 200 * 1024 * 1024;

/// A published version that is newer than this build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    /// Without a leading `v`, for example `0.2.0`.
    pub version: String,
    /// The release page, for the release notes.
    pub page_url: String,
    pub notes: String,
    /// The download of the window program and the list of checksums. `None` when the
    /// release does not carry them, then the user is only pointed to the page.
    pub download: Option<Download>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Download {
    pub exe_url: String,
    pub sums_url: String,
    pub size: u64,
}

#[derive(Deserialize)]
struct ApiRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    assets: Vec<ApiAsset>,
}

#[derive(Deserialize)]
struct ApiAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

/// `0.1.10` as `[0, 1, 10]`. A leading `v` is ignored; anything else is not a version.
pub fn parse_version(text: &str) -> Option<Vec<u64>> {
    let text = text.trim().trim_start_matches('v');
    let parts: Vec<u64> = text.split('.').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    (!parts.is_empty()).then_some(parts)
}

/// Whether `candidate` is a newer version than `current`.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (parse_version(candidate), parse_version(current)) {
        (Some(mut a), Some(mut b)) => {
            let len = a.len().max(b.len());
            a.resize(len, 0);
            b.resize(len, 0);
            a > b
        }
        _ => false,
    }
}

fn http() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent(concat!("Cr1TiFy/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(60))
        .build()?)
}

/// Asks GitHub (`base_url`) for the latest release of `repo`. `Ok(None)` means this build
/// is up to date (or the repository has no release yet).
pub async fn check(base_url: &str, repo: &str, current: &str) -> Result<Option<Release>> {
    let response = http()?
        .get(format!("{}/repos/{repo}/releases/latest", base_url.trim_end_matches('/')))
        .header("Accept", "application/vnd.github+json")
        .send()
        .await?;
    let status = response.status();
    if status == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !status.is_success() {
        return Err(Error::Update(format!("GitHub answered {status}")));
    }
    Ok(release_from(response.json().await?, current))
}

fn release_from(api: ApiRelease, current: &str) -> Option<Release> {
    let version = api.tag_name.trim().trim_start_matches('v').to_owned();
    if !is_newer(&version, current) {
        return None;
    }
    let find = |name: &str| api.assets.iter().find(|a| a.name == name);
    let download = match (find(GUI_ASSET), find(SUMS_ASSET)) {
        (Some(exe), Some(sums)) => Some(Download {
            exe_url: exe.browser_download_url.clone(),
            sums_url: sums.browser_download_url.clone(),
            size: exe.size,
        }),
        _ => None,
    };
    Some(Release { version, page_url: api.html_url, notes: api.body.unwrap_or_default(), download })
}

/// The lowercase hex SHA-256 of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// The checksum listed for `file` in the text of a `SHA256SUMS.txt` (`<hash>  <name>` lines).
pub fn checksum_for(sums: &str, file: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let (hash, name) = line.split_once(char::is_whitespace)?;
        (name.trim().trim_start_matches('*') == file).then(|| hash.trim().to_ascii_lowercase())
    })
}

fn check_url(url: &str) -> Result<()> {
    if url.starts_with(DOWNLOAD_PREFIX) {
        Ok(())
    } else {
        Err(Error::Update(format!("refusing to download from {url}")))
    }
}

async fn get_bytes(http: &reqwest::Client, url: &str, limit: u64) -> Result<Vec<u8>> {
    let response = http.get(url).send().await?;
    let status = response.status();
    if !status.is_success() {
        return Err(Error::Update(format!("download failed: {status}")));
    }
    if response.content_length().is_some_and(|n| n > limit) {
        return Err(Error::Update("the download is too large".into()));
    }
    let bytes = response.bytes().await?;
    if bytes.len() as u64 > limit {
        return Err(Error::Update("the download is too large".into()));
    }
    Ok(bytes.to_vec())
}

/// Downloads the program of `release` and checks it against the published checksum.
/// `allow_any_host` is for tests that serve the files locally.
pub async fn download(release: &Download, allow_any_host: bool) -> Result<Vec<u8>> {
    if !allow_any_host {
        check_url(&release.exe_url)?;
        check_url(&release.sums_url)?;
    }
    let http = http()?;
    let sums = get_bytes(&http, &release.sums_url, 1024 * 1024).await?;
    let sums = String::from_utf8_lossy(&sums);
    let expected = checksum_for(&sums, GUI_ASSET).ok_or_else(|| Error::Update("no checksum for the download".into()))?;
    let bytes = get_bytes(&http, &release.exe_url, MAX_DOWNLOAD).await?;
    if sha256_hex(&bytes) != expected {
        return Err(Error::Update("the download does not match its checksum".into()));
    }
    // A Windows program starts with "MZ". Anything else is not what was published.
    if !bytes.starts_with(b"MZ") {
        return Err(Error::Update("the download is not a program".into()));
    }
    Ok(bytes)
}

fn aside(exe: &Path) -> PathBuf {
    exe.with_extension("old")
}

/// Replaces the program at `exe` with `bytes`. The running file is moved aside first and
/// put back when the new one cannot be written.
pub fn install(exe: &Path, bytes: &[u8]) -> Result<()> {
    let new = exe.with_extension("new");
    let old = aside(exe);
    fs::write(&new, bytes)?;
    let _ = fs::remove_file(&old);
    if let Err(e) = fs::rename(exe, &old) {
        let _ = fs::remove_file(&new);
        return Err(Error::Update(format!("cannot move the running program aside: {e}")));
    }
    if let Err(e) = fs::rename(&new, exe) {
        let _ = fs::rename(&old, exe);
        let _ = fs::remove_file(&new);
        return Err(Error::Update(format!("cannot put the new program in place: {e}")));
    }
    Ok(())
}

/// Removes what an earlier update left next to the running program.
pub fn clean_up() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = fs::remove_file(aside(&exe));
    }
}

/// What the user chose about updates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    /// Look for a new version when the window starts.
    #[serde(default = "yes")]
    pub check: bool,
    /// A version the user does not want to hear about.
    #[serde(default)]
    pub skipped: Option<String>,
}

fn yes() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Settings { check: true, skipped: None }
    }
}

const SETTINGS_FILE: &str = "update.json";

impl Settings {
    pub fn load() -> Settings {
        config_dir()
            .and_then(|d| fs::read(d.join(SETTINGS_FILE)).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(dir) = config_dir() else { return };
        let _ = fs::create_dir_all(&dir);
        if let Ok(json) = serde_json::to_vec_pretty(self) {
            let _ = fs::write(dir.join(SETTINGS_FILE), json);
        }
    }

    /// Whether `release` should be offered.
    pub fn wants(&self, release: &Release) -> bool {
        self.skipped.as_deref() != Some(release.version.as_str())
    }
}

#[cfg(test)]
mod tests {
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    use super::*;

    #[test]
    fn versions_compare_numerically() {
        assert_eq!(parse_version("v0.1.10"), Some(vec![0, 1, 10]));
        assert_eq!(parse_version("nightly"), None);
        assert!(is_newer("0.1.10", "0.1.9"));
        assert!(is_newer("v1.0.0", "0.9.9"));
        assert!(is_newer("0.2", "0.1.5"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.1.0", "0.1"));
        assert!(!is_newer("0.0.9", "0.1.0"));
        assert!(!is_newer("garbage", "0.1.0"));
    }

    fn api(tag: &str, assets: &[&str]) -> ApiRelease {
        ApiRelease {
            tag_name: tag.into(),
            html_url: "https://github.com/x/y/releases/tag/v".into(),
            body: Some("notes".into()),
            assets: assets
                .iter()
                .map(|n| ApiAsset { name: (*n).into(), browser_download_url: format!("{DOWNLOAD_PREFIX}{tag}/{n}"), size: 7 })
                .collect(),
        }
    }

    #[test]
    fn only_a_newer_release_is_offered() {
        assert_eq!(release_from(api("v0.1.0", &[GUI_ASSET, SUMS_ASSET]), "0.1.0"), None);
        let r = release_from(api("v0.2.0", &[GUI_ASSET, SUMS_ASSET]), "0.1.0").unwrap();
        assert_eq!(r.version, "0.2.0");
        let d = r.download.unwrap();
        assert!(d.exe_url.ends_with(GUI_ASSET) && d.sums_url.ends_with(SUMS_ASSET) && d.size == 7);
        // Without the files there is nothing to install, only the page to open.
        assert_eq!(release_from(api("v0.2.0", &[GUI_ASSET]), "0.1.0").unwrap().download, None);
    }

    #[test]
    fn checksums_are_read_from_the_list() {
        let sums = "AAAA  cr1tify-windows-x64.exe\nBbBb *cr1tify-gui-windows-x64.exe\n";
        assert_eq!(checksum_for(sums, GUI_ASSET).as_deref(), Some("bbbb"));
        assert_eq!(checksum_for(sums, "other.exe"), None);
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn downloads_are_limited_to_the_releases_of_the_repository() {
        assert!(check_url(&format!("{DOWNLOAD_PREFIX}v0.2.0/x.exe")).is_ok());
        assert!(check_url("https://evil.example/Cr1TiKa7/Cr1TiFy/releases/download/x").is_err());
        assert!(check_url("https://github.com/someone/else/releases/download/v1/x.exe").is_err());
    }

    #[test]
    fn install_swaps_the_file_and_keeps_the_old_one_aside() {
        let dir = std::env::temp_dir().join(format!("cr1tify-install-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("app.exe");
        fs::write(&exe, b"old").unwrap();
        install(&exe, b"new").unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"new");
        assert_eq!(fs::read(aside(&exe)).unwrap(), b"old");
        // A second update replaces the leftover.
        install(&exe, b"newer").unwrap();
        assert_eq!(fs::read(aside(&exe)).unwrap(), b"new");
        // A missing program cannot be replaced, and nothing is left behind.
        let missing = dir.join("gone.exe");
        assert!(install(&missing, b"x").is_err());
        assert!(!missing.with_extension("new").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn skipping_hides_exactly_that_version() {
        let release = release_from(api("v0.2.0", &[]), "0.1.0").unwrap();
        let mut settings = Settings::default();
        assert!(settings.check && settings.wants(&release));
        settings.skipped = Some("0.2.0".into());
        assert!(!settings.wants(&release));
        let newer = release_from(api("v0.3.0", &[]), "0.1.0").unwrap();
        assert!(settings.wants(&newer));
    }

    /// Serves `routes` (path to body) until the test ends.
    async fn serve(routes: Vec<(&'static str, Vec<u8>)>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else { return };
                let mut buf = vec![0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = request.split_whitespace().nth(1).unwrap_or("").to_owned();
                let (status, body) = match routes.iter().find(|(p, _)| *p == path) {
                    Some((_, body)) => ("200 OK", body.clone()),
                    None => ("404 Not Found", b"{}".to_vec()),
                };
                let head = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = stream.write_all(head.as_bytes()).await;
                let _ = stream.write_all(&body).await;
            }
        });
        url
    }

    #[tokio::test]
    async fn check_reads_the_latest_release() {
        let body = format!(
            r#"{{"tag_name":"v0.3.0","html_url":"https://github.com/r","body":"fixes","assets":[{{"name":"{GUI_ASSET}","browser_download_url":"u1","size":5}},{{"name":"{SUMS_ASSET}","browser_download_url":"u2"}}]}}"#
        );
        let url = serve(vec![("/repos/o/r/releases/latest", body.into_bytes())]).await;
        let release = check(&url, "o/r", "0.1.0").await.unwrap().unwrap();
        assert_eq!((release.version.as_str(), release.notes.as_str()), ("0.3.0", "fixes"));
        assert_eq!(check(&url, "o/r", "0.3.0").await.unwrap(), None);
        // No release yet is not an error.
        assert_eq!(check(&url, "o/none", "0.1.0").await.unwrap(), None);
    }

    #[tokio::test]
    async fn download_verifies_the_checksum() {
        let exe = b"MZ fake program".to_vec();
        let good = format!("{}  {GUI_ASSET}\n", sha256_hex(&exe));
        let bad = format!("{}  {GUI_ASSET}\n", sha256_hex(b"something else"));
        let url = serve(vec![
            ("/exe", exe.clone()),
            ("/good", good.into_bytes()),
            ("/bad", bad.into_bytes()),
            ("/text", b"not a program".to_vec()),
        ])
        .await;
        let dl = |sums: &str| Download { exe_url: format!("{url}/exe"), sums_url: format!("{url}/{sums}"), size: 0 };
        assert_eq!(download(&dl("good"), true).await.unwrap(), exe);
        assert!(download(&dl("bad"), true).await.is_err());
        // The real host check refuses a local address.
        assert!(download(&dl("good"), false).await.is_err());
    }
}
