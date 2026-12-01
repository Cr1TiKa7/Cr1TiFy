//! Drawing. Reads the [`App`] state and paints it, nothing else.

use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, Borders, Gauge, List, ListItem, ListState, Paragraph, Tabs, Wrap},
};

use super::app::{App, Tab};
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
        Tab::Liked => render_liked(frame, app, body),
        Tab::Queue => render_queue(frame, app, body),
        Tab::Search => render_search(frame, app, body),
    }
    render_now_playing(frame, app, now);
    render_help(frame, app, help);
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
    frame.render_widget(Paragraph::new(lines).block(block).wrap(Wrap { trim: true }), area);
}

fn render_playlists(frame: &mut Frame, app: &App, area: Rect) {
    match &app.playlist_view {
        Some(v) => {
            let items = v.tracks.iter().map(|t| ListItem::new(track_line(t))).collect();
            render_list(frame, area, items, format!(" {} ", v.name), app.view_selected, "No tracks");
        }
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
            "space play/pause  n/p skip  +/- vol  </> seek  s shuffle  r repeat  a queue  f/u like/unlike  / search  q quit"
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
