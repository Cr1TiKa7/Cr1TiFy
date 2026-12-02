//! Drawing. Reads the [`App`] state and paints it, nothing else.

use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Gauge, List, ListItem, ListState, Paragraph, Tabs, Wrap},
};

use super::{
    app::{App, DevicePicker, Tab},
    cover,
};
use crate::models::{Track, format_duration};

const ACCENT: Color = Color::Green;

pub fn render(frame: &mut Frame, app: &App) {
    let [tabs, body, now, help] = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(3),
            Constraint::Length(4),
            Constraint::Length(1),
        ])
        .areas(frame.area());

    render_tabs(frame, app, tabs);
    match app.tab {
        Tab::Playing => render_playing(frame, app, body),
        Tab::Playlists => render_playlists(frame, app, body),
        Tab::Albums => render_albums(frame, app, body),
        Tab::Liked => render_liked(frame, app, body),
        Tab::Artists => render_artists(frame, app, body),
        Tab::Queue => render_queue(frame, app, body),
        Tab::Search => render_search(frame, app, body),
    }
    render_now_playing(frame, app, now);
    render_help(frame, app, help);
    if let Some(picker) = &app.picker {
        render_picker(frame, picker, body);
    }
}

fn render_picker(frame: &mut Frame, picker: &DevicePicker, area: Rect) {
    let width = area.width.clamp(1, 60);
    let height = (picker.devices.len() as u16 + 2).clamp(3, area.height.max(3));
    let popup = Rect {
        x: area.x + (area.width.saturating_sub(width)) / 2,
        y: area.y + (area.height.saturating_sub(height)) / 2,
        width,
        height: height.min(area.height),
    };
    let items = picker
        .devices
        .iter()
        .map(|d| {
            let mark = if d.is_active { "* " } else { "  " };
            ListItem::new(format!("{mark}{} ({})", d.name, d.kind))
        })
        .collect();
    frame.render_widget(Clear, popup);
    let mut state = ListState::default().with_selected(Some(picker.selected));
    let list = list_widget(items, " Devices (Enter to switch, Esc to close) ".into());
    frame.render_stateful_widget(list, popup, &mut state);
}

fn render_tabs(frame: &mut Frame, app: &App, area: Rect) {
    let titles: Vec<Line> = Tab::ALL
        .iter()
        .enumerate()
        .map(|(i, t)| Line::from(format!(" {} {} ", i + 1, t.title())))
        .collect();
    let tabs = Tabs::new(titles)
        .block(Block::default().borders(Borders::ALL).title(" Cr1TiFy "))
        .select(app.tab.index())
        .highlight_style(Style::default().fg(ACCENT).add_modifier(Modifier::BOLD));
    frame.render_widget(tabs, area);
}

fn track_line(t: &Track) -> String {
    let artists = t.artist_names();
    let dur = format_duration(t.duration_ms);
    if artists.is_empty() {
        format!("{}  [{dur}]", t.name)
    } else {
        format!("{}  -  {artists}  [{dur}]", t.name)
    }
}

fn list_widget<'a>(items: Vec<ListItem<'a>>, title: String) -> List<'a> {
    List::new(items)
        .block(Block::default().borders(Borders::ALL).title(title))
        .highlight_style(Style::default().fg(Color::Black).bg(ACCENT))
        .highlight_symbol("> ")
}

fn render_list(frame: &mut Frame, area: Rect, items: Vec<ListItem>, title: String, selected: usize, empty: &str) {
    if items.is_empty() {
        let p = Paragraph::new(empty.to_owned())
            .block(Block::default().borders(Borders::ALL).title(title))
            .style(Style::default().fg(Color::DarkGray));
        frame.render_widget(p, area);
        return;
    }
    let mut state = ListState::default().with_selected(Some(selected));
    frame.render_stateful_widget(list_widget(items, title), area, &mut state);
}

fn render_playing(frame: &mut Frame, app: &App, area: Rect) {
    let block = Block::default().borders(Borders::ALL).title(" Playing ");
    let inner = block.inner(area);
    frame.render_widget(block, area);

    // The cover takes the left side, at most 60 percent of the width, the text goes next to it.
    let text_area = match &app.cover {
        Some(c) => {
            let max_cols = (inner.width as u32 * 6 / 10) as u16;
            let (cols, rows) = cover::fit_size(c.image.width(), c.image.height(), max_cols, inner.height);
            frame.render_widget(
                cover::Cover(&c.image),
                Rect { x: inner.x, y: inner.y, width: cols, height: rows },
            );
            let used = cols.saturating_add(2).min(inner.width);
            Rect { x: inner.x + used, y: inner.y, width: inner.width - used, height: inner.height }
        }
        None => inner,
    };

    let mut lines: Vec<Line> = Vec::new();
    match app.current_track() {
        Some(t) => {
            lines.push(Line::from(t.name.clone().bold().fg(ACCENT)));
            lines.push(Line::from(t.artist_names()));
            if let Some(a) = &t.album {
                lines.push(Line::from(a.name.clone().dim()));
            }
        }
        None => lines.push(Line::from("Nothing is playing. Press / to search or 2 for playlists.".dim())),
    }
    if let Some(d) = app.playback.as_ref().and_then(|p| p.device.as_ref()) {
        lines.push(Line::from(""));
        lines.push(Line::from(format!("Device: {} ({})", d.name, d.kind)));
    }
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }), text_area);
}

/// The tracks of an opened playlist or album, with a "loaded x of y" hint while more pages exist.
fn render_detail(frame: &mut Frame, app: &App, area: Rect, v: &crate::tui::app::DetailView) {
    let items = v.tracks.iter().map(|t| ListItem::new(track_line(t))).collect();
    let title = if v.offset < v.total {
        format!(" {} ({} of {} loaded, Esc to go back) ", v.name, v.tracks.len(), v.total)
    } else {
        format!(" {} (Esc to go back) ", v.name)
    };
    render_list(frame, area, items, title, app.view_selected, "No tracks");
}

fn render_albums(frame: &mut Frame, app: &App, area: Rect) {
    if let Some(v) = app.detail_view() {
        return render_detail(frame, app, area, v);
    }
    let items = app
        .albums
        .iter()
        .map(|a| {
            let artists = a.artists.iter().map(|x| x.name.as_str()).collect::<Vec<_>>().join(", ");
            let year = a.release_date.as_deref().and_then(|d| d.get(..4)).unwrap_or("");
            ListItem::new(format!("{}  -  {artists}  {year}", a.name))
        })
        .collect();
    let title = if app.albums_total as usize > app.albums.len() {
        format!(" Saved Albums ({} of {} loaded) ", app.albums.len(), app.albums_total)
    } else {
        " Saved Albums ".to_owned()
    };
    render_list(frame, area, items, title, app.selection(), "Loading albums...");
}

fn render_artists(frame: &mut Frame, app: &App, area: Rect) {
    let items = app.artists.iter().map(|a| ListItem::new(a.name.clone())).collect();
    let title = if app.artists_total as usize > app.artists.len() {
        format!(" Followed Artists ({} of {} loaded, Enter plays) ", app.artists.len(), app.artists_total)
    } else {
        " Followed Artists (Enter plays) ".to_owned()
    };
    render_list(frame, area, items, title, app.selection(), "Loading artists...");
}

fn render_playlists(frame: &mut Frame, app: &App, area: Rect) {
    match app.detail_view() {
        Some(v) => render_detail(frame, app, area, v),
        None => {
            let items = app
                .playlists
                .iter()
                .map(|p| {
                    let count = p.tracks.as_ref().map(|t| format!("  ({})", t.total)).unwrap_or_default();
                    ListItem::new(format!("{}{count}", p.name))
                })
                .collect();
            render_list(frame, area, items, " Playlists ".into(), app.selection(), "Loading playlists...");
        }
    }
}

fn render_liked(frame: &mut Frame, app: &App, area: Rect) {
    let items = app.liked.iter().map(|t| ListItem::new(track_line(t))).collect();
    let title = if app.liked_total as usize > app.liked.len() {
        format!(" Liked Songs ({} of {} loaded) ", app.liked.len(), app.liked_total)
    } else {
        " Liked Songs ".to_owned()
    };
    render_list(frame, area, items, title, app.selection(), "Loading liked songs...");
}

fn render_queue(frame: &mut Frame, app: &App, area: Rect) {
    let items = app
        .queue
        .as_ref()
        .map(|q| q.queue.iter().map(|t| ListItem::new(track_line(t))).collect())
        .unwrap_or_default();
    render_list(frame, area, items, " Up next ".into(), app.selection(), "The queue is empty");
}

fn render_search(frame: &mut Frame, app: &App, area: Rect) {
    let [input, results] = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(1)])
        .areas(area);

    let cursor = if app.search_editing { "_" } else { "" };
    let style = if app.search_editing {
        Style::default().fg(ACCENT)
    } else {
        Style::default()
    };
    let p = Paragraph::new(format!("{}{cursor}", app.search_input))
        .style(style)
        .block(Block::default().borders(Borders::ALL).title(" Search tracks (/ to edit, Enter to run) "));
    frame.render_widget(p, input);

    let items = app.search_results.iter().map(|t| ListItem::new(track_line(t))).collect();
    render_list(frame, results, items, " Results ".into(), app.selection(), "No results yet");
}

fn render_now_playing(frame: &mut Frame, app: &App, area: Rect) {
    let block = Block::default().borders(Borders::ALL);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let [info, bar] = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Length(1)])
        .areas(inner);

    let Some(track) = app.current_track() else {
        frame.render_widget(Paragraph::new("Nothing is playing".dim()), info);
        return;
    };
    let icon = if app.is_playing() { ">" } else { "||" };
    let mut spans = vec![
        Span::styled(format!("{icon} "), Style::default().fg(ACCENT)),
        Span::styled(track.name.clone(), Style::default().add_modifier(Modifier::BOLD)),
        Span::raw(format!("  {}", track.artist_names())),
    ];
    let mut flags = Vec::new();
    if let Some(v) = app.volume() {
        flags.push(format!("vol {v}%"));
    }
    if app.playback.as_ref().and_then(|p| p.shuffle_state) == Some(true) {
        flags.push("shuffle".into());
    }
    match app.playback.as_ref().and_then(|p| p.repeat_state.as_deref()) {
        Some("track") => flags.push("repeat track".into()),
        Some("context") => flags.push("repeat all".into()),
        _ => {}
    }
    if !flags.is_empty() {
        spans.push(Span::styled(format!("   [{}]", flags.join(", ")), Style::default().fg(Color::DarkGray)));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), info);

    let progress = app.progress_ms();
    let ratio = if track.duration_ms > 0 {
        (progress as f64 / track.duration_ms as f64).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let gauge = Gauge::default()
        .gauge_style(Style::default().fg(ACCENT))
        .ratio(ratio)
        .label(format!("{} / {}", format_duration(progress), format_duration(track.duration_ms)));
    frame.render_widget(gauge, bar);
}

fn render_help(frame: &mut Frame, app: &App, area: Rect) {
    let text = if let Some(status) = &app.status {
        let style = if status.error { Color::Red } else { ACCENT };
        Line::styled(status.text.clone(), Style::default().fg(style))
    } else if app.search_editing {
        Line::from("Type to search, Enter run, Esc cancel".dim())
    } else {
        Line::from(
            "space play/pause  n/p skip  +/- vol  </> seek  s shuffle  r repeat  a queue  f/u like/unlike  d device  / search  q quit"
                .dim(),
        )
    };
    frame.render_widget(Paragraph::new(text), area);
}

#[cfg(test)]
mod tests {
    use ratatui::{Terminal, backend::TestBackend};

    use super::*;
    use crate::tui::app::{Msg, tests_support};

    fn draw(app: &App, w: u16, h: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
        terminal.draw(|f| render(f, app)).unwrap();
        let buf = terminal.backend().buffer().clone();
        (0..h)
            .map(|y| (0..w).map(|x| buf[(x, y)].symbol().to_owned()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn empty_app_renders_without_panicking_on_every_tab() {
        let mut app = App::new();
        for tab in Tab::ALL {
            app.tab = tab;
            let out = draw(&app, 80, 24);
            assert!(out.contains("Cr1TiFy"));
            assert!(out.contains("Nothing is playing"));
        }
    }

    #[test]
    fn now_playing_bar_shows_track_progress_and_flags() {
        let mut app = App::new();
        let mut state = tests_support::playing_state();
        state.is_playing = false;
        state.shuffle_state = Some(true);
        app.apply(Msg::Playback(Some(state)));
        let out = draw(&app, 100, 24);
        assert!(out.contains("1:00 / 3:20"), "{out}");
        assert!(out.contains("vol 50%"));
        assert!(out.contains("shuffle"));
        assert!(out.contains("||"));
    }

    #[test]
    fn lists_show_rows_and_selection_marker() {
        let mut app = App::new();
        app.apply(Msg::Liked {
            tracks: vec![tests_support::track("Alpha"), tests_support::track("Beta")],
            total: 500,
            offset: 2,
            append: false,
        });
        app.tab = Tab::Liked;
        let out = draw(&app, 100, 24);
        assert!(out.contains("> Alpha"), "{out}");
        assert!(out.contains("Beta"));
        assert!(out.contains("2 of 500 loaded"));
    }

    #[test]
    fn albums_and_artists_tabs_render_their_rows() {
        let mut app = App::new();
        app.apply(Msg::Albums {
            albums: vec![crate::models::Album {
                id: Some("1".into()),
                name: "Starfire".into(),
                uri: "spotify:album:1".into(),
                artists: vec![crate::models::Artist {
                    id: None,
                    name: "Darko US".into(),
                    uri: String::new(),
                    genres: Vec::new(),
                    images: Vec::new(),
                }],
                release_date: Some("2024-06-05".into()),
                total_tracks: Some(19),
                album_type: None,
                images: Vec::new(),
            }],
            total: 218,
            offset: 1,
            append: false,
        });
        app.tab = Tab::Albums;
        let out = draw(&app, 100, 24);
        assert!(out.contains("> Starfire  -  Darko US  2024"), "{out}");
        assert!(out.contains("1 of 218 loaded"));
        assert!(out.contains("Albums"));

        app.apply(Msg::Artists {
            artists: vec![crate::models::Artist {
                id: None,
                name: "Sleep Token".into(),
                uri: "spotify:artist:1".into(),
                genres: Vec::new(),
                images: Vec::new(),
            }],
            total: 1,
            next: None,
            append: false,
        });
        app.tab = Tab::Artists;
        assert!(draw(&app, 100, 24).contains("> Sleep Token"));
    }

    #[test]
    fn opened_album_shows_the_back_hint() {
        let mut app = App::new();
        app.tab = Tab::Albums;
        app.apply(Msg::DetailTracks {
            tab: Tab::Albums,
            name: "Starfire".into(),
            uri: "spotify:album:1".into(),
            tracks: vec![tests_support::track("Intro")],
            total: 1,
            offset: 1,
            append: false,
        });
        let out = draw(&app, 100, 24);
        assert!(out.contains("Starfire (Esc to go back)"), "{out}");
        assert!(out.contains("> Intro"));
    }

    #[test]
    fn device_picker_is_drawn_on_top() {
        let mut app = App::new();
        app.apply(Msg::Devices(vec![
            crate::models::Device {
                id: Some("a".into()),
                name: "PKORDAS".into(),
                kind: "Computer".into(),
                is_active: true,
                volume_percent: None,
            },
            crate::models::Device {
                id: Some("b".into()),
                name: "Echo Dot".into(),
                kind: "Speaker".into(),
                is_active: false,
                volume_percent: None,
            },
        ]));
        let out = draw(&app, 100, 24);
        assert!(out.contains("Devices"), "{out}");
        assert!(out.contains("> * PKORDAS (Computer)"), "{out}");
        assert!(out.contains("Echo Dot (Speaker)"));
        // Also on a tiny screen.
        draw(&app, 10, 5);
        draw(&app, 1, 1);
    }

    #[test]
    fn playing_tab_draws_the_cover_next_to_the_text() {
        let mut app = App::new();
        let mut state = tests_support::playing_state();
        state.item.as_mut().unwrap().name = "Cover Song".into();
        app.apply(Msg::Playback(Some(state)));
        app.cover = Some(crate::tui::app::CoverImage {
            url: "u".into(),
            image: image::RgbImage::from_pixel(64, 64, image::Rgb([200, 30, 30])),
        });
        let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
        terminal.draw(|f| render(f, &app)).unwrap();
        let buf = terminal.backend().buffer().clone();
        // The cover starts inside the frame, top left.
        assert_eq!(buf[(1, 4)].symbol(), "▀");
        assert_eq!(buf[(1, 4)].fg, ratatui::style::Color::Rgb(200, 30, 30));
        let text: String = (0..24)
            .map(|y| (0..100).map(|x| buf[(x, y)].symbol().to_owned()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("Cover Song"), "{text}");
    }

    #[test]
    fn tiny_terminal_does_not_panic() {
        let mut app = App::new();
        app.apply(Msg::Playback(Some(tests_support::playing_state())));
        for tab in Tab::ALL {
            app.tab = tab;
            draw(&app, 10, 5);
            draw(&app, 1, 1);
        }
    }

    #[test]
    fn notice_status_is_shown_too() {
        let mut app = App::new();
        app.apply(Msg::Notice("Added to the queue".into()));
        assert!(draw(&app, 80, 24).contains("Added to the queue"));
    }

    #[test]
    fn error_status_replaces_the_help_line() {
        let mut app = App::new();
        app.apply(Msg::Error("Spotify said no".into()));
        assert!(draw(&app, 80, 24).contains("Spotify said no"));
    }
}
