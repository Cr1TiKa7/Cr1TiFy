//! Importing a theme from a link: a small window (Settings or the command palette) takes
//! the address of a `.css` file, downloads it, checks that it is a theme and saves it in the
//! folder of own themes, then switches to it.
//!
//! A theme is only data: the parser knows colors, sizes and a few names and nothing that
//! loads or runs anything, so a bad file can at worst look ugly. Still, only `https` links
//! are taken, the download is limited in size and time, and a file never replaces one that is
//! there already.

use std::path::Path;
use std::time::Duration;

use super::theme::{self, Theme};
use super::*;

/// Bigger files are not themes.
const MAX_BYTES: usize = 128 * 1024;
const TIMEOUT: Duration = Duration::from_secs(10);

pub(super) enum ImportState {
    Typing,
    Loading,
    Failed(String),
}

pub(super) struct Import {
    url: String,
    state: ImportState,
}

/// A downloaded theme: the name it is saved under and its text.
pub(super) type ImportAnswer = std::result::Result<(String, String), String>;

/// The address to download: GitHub pages of a file are turned into the raw file.
pub(super) fn download_url(input: &str) -> std::result::Result<url::Url, String> {
    let url = url::Url::parse(input.trim()).map_err(|_| "That is not a web address".to_owned())?;
    if url.scheme() != "https" {
        return Err("Only https links are accepted".into());
    }
    let host = url.host_str().unwrap_or("").to_ascii_lowercase();
    let parts: Vec<&str> = url.path_segments().map(|s| s.filter(|p| !p.is_empty()).collect()).unwrap_or_default();
    // https://github.com/user/repo/blob/branch/path/file.css
    if host == "github.com" && parts.len() >= 5 && parts[2] == "blob" {
        let raw = format!("https://raw.githubusercontent.com/{}/{}/{}", parts[0], parts[1], parts[3..].join("/"));
        return url::Url::parse(&raw).map_err(|e| e.to_string());
    }
    // https://gist.github.com/user/id
    if host == "gist.github.com" && parts.len() == 2 {
        let raw = format!("https://gist.githubusercontent.com/{}/{}/raw", parts[0], parts[1]);
        return url::Url::parse(&raw).map_err(|e| e.to_string());
    }
    Ok(url)
}

/// A safe file name (without `.css`) for what the link points to: letters, digits, `-` and `_`.
pub(super) fn theme_name(url: &url::Url) -> String {
    // The file name; for a gist (`.../raw`) the segment before it.
    let segments: Vec<&str> = url.path_segments().map(|s| s.filter(|p| !p.is_empty()).collect()).unwrap_or_default();
    let last = match segments.as_slice() {
        [.., before, "raw"] => *before,
        [.., last] => *last,
        [] => "",
    };
    let stem = last.strip_suffix(".css").unwrap_or(last);
    let mut clean = String::new();
    for c in percent_decode(stem).chars() {
        let c = if c.is_ascii_alphanumeric() || c == '_' { c.to_ascii_lowercase() } else { '-' };
        if c != '-' || !clean.ends_with('-') {
            clean.push(c);
        }
    }
    let clean = clean.trim_matches('-');
    if clean.is_empty() || clean == "raw" { "imported".to_owned() } else { clean.chars().take(40).collect() }
}

/// `%20` and friends turned back into characters (bad sequences stay as they are).
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[i] == b'%' && i + 2 < bytes.len() && let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
            out.push((h * 16 + l) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `name`, or `name-2`, `name-3`... when a built-in theme or a file has the name already.
pub(super) fn unique_name(dir: &Path, name: &str) -> String {
    let taken = |n: &str| theme::BUILTIN.iter().any(|(b, _)| *b == n) || dir.join(format!("{n}.css")).exists();
    if !taken(name) {
        return name.to_owned();
    }
    (2..).map(|i| format!("{name}-{i}")).find(|n| !taken(n)).expect("endless range")
}

/// Whether the text looks like a theme of ours: it must style some of the known elements.
pub(super) fn looks_like_a_theme(css: &str) -> bool {
    let t = Theme::parse("check", css);
    ["body", "sidebar", "content", "player", "card", "row", "tab"].iter().any(|c| t.style(&[c], false) != theme::Style::default())
}

/// Downloads the file. Returns the text, or what went wrong in words for the window.
pub(super) async fn fetch(url: url::Url) -> std::result::Result<String, String> {
    let policy = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.url().scheme() != "https" {
            attempt.error("the link leads to a page that is not https")
        } else if attempt.previous().len() >= 4 {
            attempt.error("too many redirects")
        } else {
            attempt.follow()
        }
    });
    let client = reqwest::Client::builder()
        .timeout(TIMEOUT)
        .redirect(policy)
        .user_agent("cr1tify theme import")
        .build()
        .map_err(|e| e.to_string())?;
    let mut response = client.get(url).send().await.map_err(|e| format!("Could not download: {e}"))?;
    if !response.status().is_success() {
        return Err(format!("The server answered {}", response.status()));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| format!("Download failed: {e}"))? {
        body.extend_from_slice(&chunk);
        if body.len() > MAX_BYTES {
            return Err("That file is too big for a theme".into());
        }
    }
    String::from_utf8(body).map_err(|_| "That file is not text".to_owned())
}

impl GuiApp {
    pub(super) fn open_theme_import(&mut self) {
        self.import = Some(Import { url: String::new(), state: ImportState::Typing });
    }

    /// Starts the download for `input`, or reports at once that the link is not usable.
    pub(super) fn start_theme_import(&mut self, input: &str) {
        let import = self.import.get_or_insert(Import { url: input.to_owned(), state: ImportState::Typing });
        import.url = input.to_owned();
        let url = match download_url(input) {
            Ok(u) => u,
            Err(e) => {
                import.state = ImportState::Failed(e);
                return;
            }
        };
        import.state = ImportState::Loading;
        let name = theme_name(&url);
        let tx = self.import_tx.clone();
        tokio::spawn(async move {
            let answer = match fetch(url).await {
                Ok(css) if looks_like_a_theme(&css) => Ok((name, css)),
                Ok(_) => Err("That file is not a Cr1TiFy theme (it styles none of the known parts)".to_owned()),
                Err(e) => Err(e),
            };
            let _ = tx.send(answer);
        });
    }

    /// Saves a finished download and switches to the theme.
    pub(super) fn collect_theme_import(&mut self) {
        while let Ok(answer) = self.import_rx.try_recv() {
            let Some(import) = self.import.as_mut() else { continue };
            match answer {
                Err(e) => import.state = ImportState::Failed(e),
                Ok((name, css)) => match self.save_imported(&name, &css) {
                    Ok(saved) => {
                        self.import = None;
                        let warnings = self.theme.warnings.len();
                        let note = if warnings > 0 { format!(" ({warnings} warnings, see the console)") } else { String::new() };
                        self.app.apply(Msg::Notice(format!("Imported the theme {saved}{note}")));
                    }
                    Err(e) => {
                        if let Some(import) = self.import.as_mut() {
                            import.state = ImportState::Failed(e);
                        }
                    }
                },
            }
        }
    }

    fn save_imported(&mut self, name: &str, css: &str) -> std::result::Result<String, String> {
        let dir = theme::user_dir().ok_or("There is no config folder for own themes")?;
        std::fs::create_dir_all(&dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
        let name = unique_name(&dir, name);
        let path = dir.join(format!("{name}.css"));
        std::fs::write(&path, css).map_err(|e| format!("Cannot save {}: {e}", path.display()))?;
        self.sources = theme::available(Some(&dir));
        if let Some(i) = self.sources.iter().position(|s| s.name == name) {
            self.set_theme(i);
            save_theme(&name);
        }
        Ok(name)
    }

    pub(super) fn draw_theme_import(&mut self, ctx: &egui::Context) {
        let Some(import) = &self.import else { return };
        let mut url = import.url.clone();
        let loading = matches!(import.state, ImportState::Loading);
        let error = match &import.state {
            ImportState::Failed(e) => Some(e.clone()),
            _ => None,
        };
        let (mut go, mut close) = (false, false);
        egui::Window::new("Import a theme from a link")
            .id(egui::Id::NULL.with("theme import"))
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .default_width(480.0)
            .show(ctx, |ui| {
                ui.label("The address of a .css theme file (https). Links to a file on GitHub or to a gist work as they are.");
                ui.add_space(4.0);
                let edit = ui.add_enabled(
                    !loading,
                    egui::TextEdit::singleline(&mut url).hint_text("https://...").desired_width(f32::INFINITY),
                );
                if !loading && edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    go = true;
                }
                if let Some(e) = &error {
                    ui.add_space(4.0);
                    ui.colored_label(Color32::LIGHT_RED, e);
                }
                if loading {
                    ui.add_space(4.0);
                    ui.label("Downloading...");
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.add_enabled(!loading && !url.trim().is_empty(), egui::Button::new("Import")).clicked() {
                        go = true;
                    }
                    if ui.button("Close").clicked() {
                        close = true;
                    }
                });
            });
        if close {
            self.import = None;
        } else if go {
            self.start_theme_import(&url);
        } else if let Some(import) = self.import.as_mut() {
            import.url = url;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(s: &str) -> url::Url {
        url::Url::parse(s).unwrap()
    }

    #[test]
    fn only_https_links_are_taken() {
        assert!(download_url("http://example.com/a.css").is_err());
        assert!(download_url("file:///c:/a.css").is_err());
        assert!(download_url("not a link").is_err());
        assert_eq!(download_url("  https://example.com/a.css ").unwrap().as_str(), "https://example.com/a.css");
    }

    #[test]
    fn github_pages_become_raw_files() {
        assert_eq!(
            download_url("https://github.com/me/themes/blob/main/css/night.css").unwrap().as_str(),
            "https://raw.githubusercontent.com/me/themes/main/css/night.css"
        );
        assert_eq!(download_url("https://gist.github.com/me/abc123").unwrap().as_str(), "https://gist.githubusercontent.com/me/abc123/raw");
        // Other GitHub pages stay as they are.
        assert_eq!(download_url("https://github.com/me/themes").unwrap().as_str(), "https://github.com/me/themes");
    }

    #[test]
    fn names_are_made_safe() {
        assert_eq!(theme_name(&url("https://example.com/themes/Night Owl.css")), "night-owl");
        assert_eq!(theme_name(&url("https://example.com/a/..%2Fevil.css")), "evil");
        assert_eq!(theme_name(&url("https://example.com/")), "imported");
        assert_eq!(theme_name(&url("https://gist.githubusercontent.com/me/abc/raw")), "abc");
        assert!(theme_name(&url("https://example.com/%E2%98%83.css")).is_ascii());
    }

    #[test]
    fn a_name_that_is_taken_gets_a_number() {
        let dir = std::env::temp_dir().join(format!("cr1tify-import-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(unique_name(&dir, "mine"), "mine");
        assert_eq!(unique_name(&dir, "glass"), "glass-2", "built-in names are not replaced");
        std::fs::write(dir.join("mine.css"), "x").unwrap();
        std::fs::write(dir.join("mine-2.css"), "x").unwrap();
        assert_eq!(unique_name(&dir, "mine"), "mine-3");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Needs the internet: `cargo test --features gui -- --ignored fetch_a_theme`.
    #[tokio::test]
    #[ignore]
    async fn fetch_a_theme_from_github() {
        let link = download_url("https://github.com/Cr1TiKa7/Cr1TiFy/blob/main/themes/spotify.css").unwrap();
        assert_eq!(theme_name(&link), "spotify");
        let css = fetch(link).await.unwrap();
        assert!(looks_like_a_theme(&css));
        let missing = download_url("https://github.com/Cr1TiKa7/Cr1TiFy/blob/main/themes/nope.css").unwrap();
        assert!(fetch(missing).await.unwrap_err().contains("404"));
    }

    #[test]
    fn only_theme_like_text_passes() {
        assert!(looks_like_a_theme(".sidebar { background: #101010; } .body { color: #fff; }"));
        assert!(looks_like_a_theme(theme::BUILTIN[0].1));
        assert!(!looks_like_a_theme("<html><body>404</body></html>"));
        assert!(!looks_like_a_theme(".nothing-we-know { color: red; }"));
        assert!(!looks_like_a_theme(""));
    }
}
