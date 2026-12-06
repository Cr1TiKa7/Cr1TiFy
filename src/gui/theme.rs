//! Themes for the window, written in a small subset of CSS.
//!
//! ```css
//! :root { --accent: #1ed760; }
//! .sidebar { background: #181818; width: 230px; }
//! .tab.active { color: #fff; border-color: var(--accent); }
//! .row:hover { background: rgba(255, 255, 255, 0.08); }
//! ```
//!
//! Supported: class selectors (`.a`, `.a.b` when both apply, lists with `,`), the `:hover`
//! pseudo class, custom properties with `var(--x)` and `var(--x, fallback)`, comments, and
//! the properties `background` (a color or `linear-gradient`), `color`, `border-color`,
//! `border-radius`, `font-size`, `width`, `height` and `padding`. Colors are `#rgb`,
//! `#rrggbb`, `#rrggbbaa`, `rgb()`, `rgba()` and a few names. Lengths are `px` values;
//! `50%` as a radius means fully round. Later rules win over earlier ones, rules with more
//! classes win over rules with fewer. Unknown things are skipped and reported in
//! [`Theme::warnings`], they never stop a theme from loading.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::SystemTime,
};

use eframe::egui::Color32;

/// The themes that come with the program.
pub const BUILTIN: [(&str, &str); 7] = [
    ("spotify-dark", include_str!("../../themes/spotify-dark.css")),
    ("daylight", include_str!("../../themes/daylight.css")),
    ("synthwave", include_str!("../../themes/synthwave.css")),
    ("spotube-dark", include_str!("../../themes/spotube-dark.css")),
    ("spotube-light", include_str!("../../themes/spotube-light.css")),
    ("spotify", include_str!("../../themes/spotify.css")),
    ("glass", include_str!("../../themes/glass.css")),
];

/// How the window is laid out. A theme picks it with `--layout: spotube;` in `:root`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Layout {
    /// Like the Spotify desktop client: playlists in the sidebar, controls above the slider.
    #[default]
    Spotify,
    /// Like Spotube: brand and pill navigation in the sidebar, rows of cards on the home page,
    /// slider above the controls.
    Spotube,
}

pub const DEFAULT_THEME: &str = "spotify-dark";
/// "Fully round": a radius larger than any element.
pub const ROUND: f32 = 10_000.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fill {
    Solid(Color32),
    /// Top to bottom.
    Gradient(Color32, Color32),
}

impl Fill {
    /// The color to use where a single color is needed.
    pub fn color(self) -> Color32 {
        match self {
            Fill::Solid(c) | Fill::Gradient(c, _) => c,
        }
    }
}

/// What the theme says about one element. Everything the theme does not mention stays `None`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Style {
    pub background: Option<Fill>,
    pub color: Option<Color32>,
    pub border_color: Option<Color32>,
    pub radius: Option<f32>,
    pub font_size: Option<f32>,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub padding: Option<f32>,
}

impl Style {
    fn merge(&mut self, other: &Style) {
        macro_rules! take {
            ($($f:ident),*) => { $( if other.$f.is_some() { self.$f = other.$f; } )* };
        }
        take!(background, color, border_color, radius, font_size, width, height, padding);
    }
}

#[derive(Debug, Clone)]
struct Rule {
    /// The classes that must all be present.
    classes: Vec<String>,
    hover: bool,
    style: Style,
}

#[derive(Debug, Clone)]
pub struct Theme {
    pub name: String,
    rules: Vec<Rule>,
    pub layout: Layout,
    /// `--backdrop: cover;` paints the blurred cover behind the whole window.
    pub backdrop: bool,
    /// `--cover-colors: on;` takes the page backgrounds from the cover, and the accent when
    /// none is picked in Settings (see `effective_accent`).
    pub cover_colors: bool,
    pub warnings: Vec<String>,
}

impl Theme {
    pub fn parse(name: &str, css: &str) -> Theme {
        Self::parse_with_accent(name, css, None)
    }

    /// Like [`Theme::parse`], with the accent color of the theme replaced by `accent`.
    /// Themes can use `--on-accent` (readable text on the accent), `--accent-hover`,
    /// `--accent-ink` (accent colored text) and `--accent-soft` (a see-through accent for backgrounds).
    pub fn parse_with_accent(name: &str, css: &str, accent: Option<Color32>) -> Theme {
        let mut warnings = Vec::new();
        let blocks = blocks(&strip_comments(css), &mut warnings);

        // Custom properties from every block are global, later ones win.
        let mut vars: HashMap<String, String> = HashMap::new();
        for (_, decls) in &blocks {
            for (prop, value) in decls {
                if prop.starts_with("--") {
                    vars.insert(prop.clone(), value.clone());
                }
            }
        }

        if let Some(c) = accent {
            let hex = |c: Color32| format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b());
            let light = 0.299 * c.r() as f32 + 0.587 * c.g() as f32 + 0.114 * c.b() as f32 > 150.0;
            let hover = Color32::from_rgb(
                c.r() + ((255 - c.r()) as f32 * 0.22) as u8,
                c.g() + ((255 - c.g()) as f32 * 0.22) as u8,
                c.b() + ((255 - c.b()) as f32 * 0.22) as u8,
            );
            vars.insert("--accent".into(), hex(c));
            vars.insert("--accent-hover".into(), hex(hover));
            vars.insert("--on-accent".into(), if light { "#000000" } else { "#ffffff" }.into());
            vars.insert("--accent-ink".into(), hex(c));
            vars.insert("--accent-soft".into(), format!("rgba({}, {}, {}, 0.22)", c.r(), c.g(), c.b()));
        }

        let layout = match vars.get("--layout").map(|v| v.trim().to_ascii_lowercase()).as_deref() {
            None | Some("spotify") => Layout::Spotify,
            Some("spotube") => Layout::Spotube,
            Some(other) => {
                warnings.push(format!("unknown layout `{other}`, using spotify"));
                Layout::Spotify
            }
        };
        let flag = |name: &str, on: &str| vars.get(name).is_some_and(|v| v.trim().eq_ignore_ascii_case(on));
        let (backdrop, cover_colors) = (flag("--backdrop", "cover"), flag("--cover-colors", "on"));
        let mut rules = Vec::new();
        for (selectors, decls) in &blocks {
            let mut style = Style::default();
            for (prop, value) in decls {
                if prop.starts_with("--") {
                    continue;
                }
                match resolve_vars(value, &vars, 0) {
                    Some(v) => {
                        if !set_property(&mut style, prop, &v) {
                            warnings.push(format!("ignored `{prop}: {value}`"));
                        }
                    }
                    None => warnings.push(format!("unknown variable in `{prop}: {value}`")),
                }
            }
            for selector in selectors.split(',') {
                match parse_selector(selector) {
                    Some(Selector::Rule { classes, hover }) => {
                        rules.push(Rule { classes, hover, style });
                    }
                    Some(Selector::Root) => {}
                    None => warnings.push(format!("ignored selector `{}`", selector.trim())),
                }
            }
        }
        // Stable sort: more classes means more specific, equal ones keep source order.
        rules.sort_by_key(|r| (r.classes.len(), r.hover));
        Theme { name: name.to_owned(), rules, layout, backdrop, cover_colors, warnings }
    }

    /// The style of an element that has all of `classes`. `hover` adds the `:hover` rules.
    pub fn style(&self, classes: &[&str], hover: bool) -> Style {
        let mut out = Style::default();
        for rule in &self.rules {
            if (!rule.hover || hover) && rule.classes.iter().all(|c| classes.contains(&c.as_str())) {
                out.merge(&rule.style);
            }
        }
        out
    }

    pub fn color(&self, classes: &[&str], fallback: Color32) -> Color32 {
        self.style(classes, false).color.unwrap_or(fallback)
    }
}

enum Selector {
    Root,
    Rule { classes: Vec<String>, hover: bool },
}

fn parse_selector(text: &str) -> Option<Selector> {
    let text = text.trim();
    if text == ":root" || text == "*" {
        return Some(Selector::Root);
    }
    let (text, hover) = match text.strip_suffix(":hover") {
        Some(t) => (t, true),
        None => (text, false),
    };
    // `body` is a class like any other.
    let text = if text == "body" { ".body" } else { text };
    let rest = text.strip_prefix('.')?;
    let classes: Vec<String> = rest.split('.').map(str::to_owned).collect();
    let valid = |c: &String| !c.is_empty() && c.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_');
    (classes.iter().all(valid)).then_some(Selector::Rule { classes, hover })
}

fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        match rest[start + 2..].find("*/") {
            Some(end) => rest = &rest[start + 2 + end + 2..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

type Block = (String, Vec<(String, String)>);

/// Splits `selectors { prop: value; ... }` blocks. Broken blocks are reported and skipped.
fn blocks(css: &str, warnings: &mut Vec<String>) -> Vec<Block> {
    let mut out = Vec::new();
    let mut rest = css;
    while let Some(open) = rest.find('{') {
        let selectors = rest[..open].trim().to_owned();
        let Some(close) = rest[open..].find('}') else {
            warnings.push(format!("block `{selectors}` is not closed"));
            break;
        };
        let body = &rest[open + 1..open + close];
        rest = &rest[open + close + 1..];
        let decls = body
            .split(';')
            .filter_map(|d| {
                let (prop, value) = d.split_once(':')?;
                let (prop, value) = (prop.trim().to_ascii_lowercase(), value.trim().to_owned());
                (!prop.is_empty() && !value.is_empty()).then_some((prop, value))
            })
            .collect();
        out.push((selectors, decls));
    }
    out
}

/// Replaces `var(--name)` and `var(--name, fallback)`. `None` if a variable is unknown and
/// has no fallback.
fn resolve_vars(value: &str, vars: &HashMap<String, String>, depth: u32) -> Option<String> {
    if depth > 8 {
        return None;
    }
    let mut out = String::new();
    let mut rest = value;
    while let Some(start) = rest.find("var(") {
        out.push_str(&rest[..start]);
        let inner_start = start + 4;
        let mut level = 1;
        let mut end = None;
        for (i, ch) in rest[inner_start..].char_indices() {
            match ch {
                '(' => level += 1,
                ')' => {
                    level -= 1;
                    if level == 0 {
                        end = Some(inner_start + i);
                        break;
                    }
                }
                _ => {}
            }
        }
        let end = end?;
        let inner = &rest[inner_start..end];
        let (name, fallback) = match inner.split_once(',') {
            Some((n, f)) => (n.trim(), Some(f.trim())),
            None => (inner.trim(), None),
        };
        let replacement = match vars.get(name) {
            Some(v) => resolve_vars(v, vars, depth + 1)?,
            None => resolve_vars(fallback?, vars, depth + 1)?,
        };
        out.push_str(&replacement);
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    Some(out)
}

fn set_property(style: &mut Style, prop: &str, value: &str) -> bool {
    match prop {
        "background" | "background-color" => parse_fill(value).map(|f| style.background = Some(f)).is_some(),
        "color" => parse_color(value).map(|c| style.color = Some(c)).is_some(),
        "border-color" => parse_color(value).map(|c| style.border_color = Some(c)).is_some(),
        "border-radius" => parse_radius(value).map(|v| style.radius = Some(v)).is_some(),
        "font-size" => parse_px(value).map(|v| style.font_size = Some(v)).is_some(),
        "width" => parse_px(value).map(|v| style.width = Some(v)).is_some(),
        "height" => parse_px(value).map(|v| style.height = Some(v)).is_some(),
        "padding" => parse_px(value).map(|v| style.padding = Some(v)).is_some(),
        _ => false,
    }
}

pub fn parse_px(text: &str) -> Option<f32> {
    let t = text.trim();
    t.strip_suffix("px").unwrap_or(t).trim().parse().ok()
}

fn parse_radius(text: &str) -> Option<f32> {
    let t = text.trim();
    match t.strip_suffix('%') {
        Some(p) => (p.trim().parse::<f32>().ok()? >= 50.0).then_some(ROUND),
        None => parse_px(t),
    }
}

/// Splits at commas that are not inside parentheses.
fn split_args(text: &str) -> Vec<&str> {
    let (mut out, mut level, mut start) = (Vec::new(), 0, 0);
    for (i, ch) in text.char_indices() {
        match ch {
            '(' => level += 1,
            ')' => level -= 1,
            ',' if level == 0 => {
                out.push(text[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(text[start..].trim());
    out
}

fn parse_fill(text: &str) -> Option<Fill> {
    let t = text.trim();
    if let Some(args) = t.strip_prefix("linear-gradient(").and_then(|r| r.strip_suffix(')')) {
        let args = split_args(args);
        let mut colors: Vec<Color32> = args.iter().filter_map(|a| parse_color(a)).collect();
        if colors.len() < 2 {
            return None;
        }
        let (top, bottom) = (colors.remove(0), colors.pop()?);
        // `to top` and 0deg run from the bottom up.
        let up = args.first().is_some_and(|a| *a == "to top" || *a == "0deg");
        return Some(if up { Fill::Gradient(bottom, top) } else { Fill::Gradient(top, bottom) });
    }
    parse_color(t).map(Fill::Solid)
}

pub fn parse_color(text: &str) -> Option<Color32> {
    let t = text.trim().to_ascii_lowercase();
    if let Some(hex) = t.strip_prefix('#') {
        let digit = |i: usize| u8::from_str_radix(hex.get(i..i + 1)?, 16).ok().map(|d| d * 17);
        let pair = |i: usize| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok();
        return match hex.len() {
            3 => Some(Color32::from_rgb(digit(0)?, digit(1)?, digit(2)?)),
            4 => Some(Color32::from_rgba_unmultiplied(digit(0)?, digit(1)?, digit(2)?, digit(3)?)),
            6 => Some(Color32::from_rgb(pair(0)?, pair(2)?, pair(4)?)),
            8 => Some(Color32::from_rgba_unmultiplied(pair(0)?, pair(2)?, pair(4)?, pair(6)?)),
            _ => None,
        };
    }
    for func in ["rgba(", "rgb("] {
        if let Some(args) = t.strip_prefix(func).and_then(|r| r.strip_suffix(')')) {
            let parts = split_args(args);
            let channel = |s: &str| -> Option<u8> {
                let v: f32 = s.trim().parse().ok()?;
                Some(v.clamp(0.0, 255.0).round() as u8)
            };
            let (r, g, b) = (channel(parts.first()?)?, channel(parts.get(1)?)?, channel(parts.get(2)?)?);
            let a = match parts.get(3) {
                Some(a) => {
                    let v: f32 = a.trim_end_matches('%').trim().parse().ok()?;
                    let v = if a.ends_with('%') { v / 100.0 } else { v };
                    (v.clamp(0.0, 1.0) * 255.0).round() as u8
                }
                None => 255,
            };
            return Some(Color32::from_rgba_unmultiplied(r, g, b, a));
        }
    }
    match t.as_str() {
        "transparent" => Some(Color32::TRANSPARENT),
        "white" => Some(Color32::WHITE),
        "black" => Some(Color32::BLACK),
        "red" => Some(Color32::RED),
        "green" => Some(Color32::from_rgb(0, 128, 0)),
        "blue" => Some(Color32::BLUE),
        "gray" | "grey" => Some(Color32::GRAY),
        _ => None,
    }
}

/// A theme that can be picked: a built-in one or a `.css` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeSource {
    pub name: String,
    /// `None` for the built-in themes.
    pub path: Option<PathBuf>,
}

impl ThemeSource {
    pub fn load(&self) -> Theme {
        self.load_with_accent(None)
    }

    /// Loads the theme with its accent color replaced by `accent`, if given.
    pub fn load_with_accent(&self, accent: Option<Color32>) -> Theme {
        match &self.path {
            Some(path) => match std::fs::read_to_string(path) {
                Ok(css) => Theme::parse_with_accent(&self.name, &css, accent),
                Err(e) => {
                    let mut t = Theme::parse_with_accent(&self.name, "", accent);
                    t.warnings.push(format!("cannot read {}: {e}", path.display()));
                    t
                }
            },
            None => {
                let css = BUILTIN.iter().find(|(n, _)| *n == self.name).map_or("", |(_, c)| c);
                Theme::parse_with_accent(&self.name, css, accent)
            }
        }
    }

    /// When the file was last changed, to reload a theme while it is being edited.
    pub fn modified(&self) -> Option<SystemTime> {
        std::fs::metadata(self.path.as_ref()?).ok()?.modified().ok()
    }
}

/// The folder where own themes go: `<config dir>/cr1tify/themes`.
pub fn user_dir() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("cr1tify").join("themes"))
}

/// The built-in themes followed by every `.css` file in `dir`. A file that has the name of a
/// built-in theme replaces it.
pub fn available(dir: Option<&Path>) -> Vec<ThemeSource> {
    let mut list: Vec<ThemeSource> = BUILTIN
        .iter()
        .map(|(n, _)| ThemeSource { name: (*n).to_owned(), path: None })
        .collect();
    let Some(entries) = dir.and_then(|d| std::fs::read_dir(d).ok()) else {
        return list;
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("css")))
        .collect();
    files.sort();
    for path in files {
        let Some(name) = path.file_stem().and_then(|s| s.to_str()).map(str::to_owned) else {
            continue;
        };
        let source = ThemeSource { name: name.clone(), path: Some(path) };
        match list.iter_mut().find(|s| s.name == name) {
            Some(existing) => *existing = source,
            None => list.push(source),
        }
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(r: u8, g: u8, b: u8) -> Color32 {
        Color32::from_rgb(r, g, b)
    }

    #[test]
    fn an_accent_replaces_the_one_of_the_theme() {
        let css = ":root { --accent: #ff0000; } .accent { color: var(--accent); } .card-play { background: var(--accent); color: var(--on-accent, #123456); }";
        let own = Theme::parse("t", css);
        assert_eq!(own.color(&["accent"], Color32::BLACK), Color32::from_rgb(255, 0, 0));
        assert_eq!(own.color(&["card-play"], Color32::BLACK), Color32::from_rgb(0x12, 0x34, 0x56));

        let blue = Color32::from_rgb(30, 144, 255);
        let themed = Theme::parse_with_accent("t", css, Some(blue));
        assert_eq!(themed.color(&["accent"], Color32::BLACK), blue);
        // White text on a dark accent, black text on a light one.
        assert_eq!(themed.color(&["card-play"], Color32::BLACK), Color32::WHITE);
        let light = Theme::parse_with_accent("t", css, Some(Color32::from_rgb(255, 230, 80)));
        assert_eq!(light.color(&["card-play"], Color32::WHITE), Color32::BLACK);
    }

    #[test]
    fn the_icons_that_are_on_take_the_accent_in_every_bundled_theme() {
        let blue = Color32::from_rgb(30, 144, 255);
        for (name, css) in BUILTIN {
            let theme = Theme::parse_with_accent(name, css, Some(blue));
            for hover in [false, true] {
                assert_eq!(theme.style(&["icon", "active"], hover).color, Some(blue), "{name} hover {hover}");
            }
            assert_ne!(theme.style(&["icon"], false).color, Some(blue), "{name}: off is not the accent");
        }
    }

    #[test]
    fn parses_colors() {
        assert_eq!(parse_color("#fff"), Some(c(255, 255, 255)));
        assert_eq!(parse_color("#1ed760"), Some(c(30, 215, 96)));
        assert_eq!(parse_color("#1ED760"), Some(c(30, 215, 96)));
        assert_eq!(parse_color("#00000080"), Some(Color32::from_rgba_unmultiplied(0, 0, 0, 128)));
        assert_eq!(parse_color("rgb(1, 2, 3)"), Some(c(1, 2, 3)));
        assert_eq!(parse_color("rgba(255, 255, 255, 0.5)"), Some(Color32::from_rgba_unmultiplied(255, 255, 255, 128)));
        assert_eq!(parse_color("transparent"), Some(Color32::TRANSPARENT));
        assert_eq!(parse_color("#12"), None);
        assert_eq!(parse_color("#ggg"), None);
        assert_eq!(parse_color("nope"), None);
    }

    #[test]
    fn parses_gradients_and_lengths() {
        assert_eq!(
            parse_fill("linear-gradient(to bottom, #000, rgb(255, 0, 0))"),
            Some(Fill::Gradient(c(0, 0, 0), c(255, 0, 0)))
        );
        assert_eq!(parse_fill("linear-gradient(to top, #000, #fff)"), Some(Fill::Gradient(c(255, 255, 255), c(0, 0, 0))));
        assert_eq!(parse_fill("linear-gradient(#000)"), None);
        assert_eq!(parse_px("12px"), Some(12.0));
        assert_eq!(parse_px(" 7 "), Some(7.0));
        assert_eq!(parse_px("1em"), None);
        assert_eq!(parse_radius("50%"), Some(ROUND));
        assert_eq!(parse_radius("6px"), Some(6.0));
    }

    #[test]
    fn variables_and_fallbacks() {
        let t = Theme::parse(
            "t",
            ":root { --accent: #1ed760; --text: var(--accent); }
             .a { color: var(--text); background: var(--missing, #000); border-color: var(--missing2); }",
        );
        let s = t.style(&["a"], false);
        assert_eq!(s.color, Some(c(30, 215, 96)));
        assert_eq!(s.background, Some(Fill::Solid(c(0, 0, 0))));
        assert_eq!(s.border_color, None);
        assert!(t.warnings.iter().any(|w| w.contains("missing2")), "{:?}", t.warnings);
    }

    #[test]
    fn later_and_more_specific_rules_win() {
        let t = Theme::parse(
            "t",
            ".tab.active { color: #fff; }
             .tab { color: #888; font-size: 15px; }
             .tab { color: #777; }
             .tab:hover { color: #aaa; }",
        );
        // The compound rule is listed first but is more specific.
        assert_eq!(t.style(&["tab", "active"], false).color, Some(c(255, 255, 255)));
        assert_eq!(t.style(&["tab"], false).color, Some(c(0x77, 0x77, 0x77)));
        assert_eq!(t.style(&["tab"], false).font_size, Some(15.0));
        assert_eq!(t.style(&["tab"], true).color, Some(c(0xaa, 0xaa, 0xaa)));
        assert_eq!(t.style(&["other"], false), Style::default());
    }

    #[test]
    fn selector_lists_comments_and_junk() {
        let t = Theme::parse(
            "t",
            "/* a comment { color: red; } */
             .a, .b { color: #010203; /* inline */ border-radius: 50%; unknown: 3; }
             div > p { color: #fff; }
             .c { color: banana; }
             .broken { color: #fff;",
        );
        assert_eq!(t.style(&["a"], false).color, Some(c(1, 2, 3)));
        assert_eq!(t.style(&["b"], false).radius, Some(ROUND));
        assert_eq!(t.style(&["c"], false).color, None);
        assert!(t.warnings.iter().any(|w| w.contains("unknown")));
        assert!(t.warnings.iter().any(|w| w.contains("div > p")));
        assert!(t.warnings.iter().any(|w| w.contains("banana")));
        assert!(t.warnings.iter().any(|w| w.contains("not closed")));
    }

    #[test]
    fn body_is_a_class_and_root_only_holds_variables() {
        let t = Theme::parse("t", "body { background: #101010; } :root { color: red; }");
        assert_eq!(t.style(&["body"], false).background, Some(Fill::Solid(c(16, 16, 16))));
        assert_eq!(t.style(&["root"], false), Style::default());
    }

    #[test]
    fn the_built_in_themes_parse_cleanly_and_cover_the_core_classes() {
        for (name, css) in BUILTIN {
            let t = Theme::parse(name, css);
            assert!(t.warnings.is_empty(), "{name}: {:?}", t.warnings);
            for class in ["body", "sidebar", "tab", "content", "player", "card", "row", "button-primary", "slider-fill"] {
                assert!(t.style(&[class], false) != Style::default(), "{name} misses .{class}");
            }
        }
    }

    #[test]
    fn a_theme_picks_its_layout() {
        assert_eq!(Theme::parse("a", ":root { --layout: spotube; }").layout, Layout::Spotube);
        assert_eq!(Theme::parse("a", ".x { color: #fff; }").layout, Layout::Spotify);
        let odd = Theme::parse("a", ":root { --layout: tiles; }");
        assert_eq!(odd.layout, Layout::Spotify);
        assert_eq!(odd.warnings.len(), 1);
        assert_eq!(Theme::parse("spotube-dark", BUILTIN[3].1).layout, Layout::Spotube);
        assert_eq!(Theme::parse("spotube-light", BUILTIN[4].1).layout, Layout::Spotube);
    }

    #[test]
    fn a_theme_can_ask_for_the_cover() {
        let plain = Theme::parse("a", ".x { color: #fff; }");
        assert!(!plain.backdrop && !plain.cover_colors);
        let t = Theme::parse("a", ":root { --backdrop: cover; --cover-colors: on; }");
        assert!(t.backdrop && t.cover_colors);
        let glass = Theme::parse("glass", BUILTIN[6].1);
        assert!(glass.backdrop && glass.cover_colors);
        assert!(!Theme::parse("spotify", BUILTIN[5].1).backdrop);
    }

    #[test]
    fn user_files_are_listed_and_replace_built_ins_of_the_same_name() {
        let dir = std::env::temp_dir().join(format!("cr1tify-themes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("mine.css"), ".a { color: #123456; }").unwrap();
        std::fs::write(dir.join("daylight.css"), ".a { color: #654321; }").unwrap();
        std::fs::write(dir.join("notes.txt"), "x").unwrap();
        let list = available(Some(&dir));
        let names: Vec<&str> = list.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["spotify-dark", "daylight", "synthwave", "spotube-dark", "spotube-light", "spotify", "glass", "mine"]);
        assert!(list[1].path.is_some() && list[0].path.is_none());
        assert_eq!(list[7].load().style(&["a"], false).color, Some(c(0x12, 0x34, 0x56)));
        assert_eq!(list[1].load().style(&["a"], false).color, Some(c(0x65, 0x43, 0x21)));
        assert!(list[7].modified().is_some() && list[0].modified().is_none());
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(available(Some(&dir)).len(), BUILTIN.len());
    }
}
