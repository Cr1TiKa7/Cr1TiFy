//! The "History" page of the statistics: what the window itself noted about your listening
//! (see [`crate::history`]), so it can look back further than the 50 plays the API keeps.

use super::*;
use crate::history::{self, Summary};

/// The time ranges of the page: label and how many days back (0 is all of the history).
const RANGES: [(&str, u64); 3] = [("Last 7 days", 7), ("Last 30 days", 30), ("All time", 0)];

/// Where the daily goal is kept.
fn goal_file() -> Option<std::path::PathBuf> {
    crate::equalizer::config_dir().map(|d| d.join("gui-goal.txt"))
}

/// The daily goal in minutes, 0 for none.
pub(super) fn load_goal() -> u32 {
    goal_file().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| t.trim().parse().ok()).map_or(0, |m: u32| m.min(MAX_GOAL))
}

fn save_goal(minutes: u32) {
    if cfg!(test) {
        return;
    }
    if let Some(path) = goal_file() {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, minutes.to_string());
    }
}

/// The goal that "Set a goal" starts with, and the most the field takes (a day has 1440).
const DEFAULT_GOAL: u32 = 30;
const MAX_GOAL: u32 = 1000;

impl GuiApp {
    /// Today's listening time: the plays noted plus the song that plays now. The plays are
    /// only counted again when the day or the number of plays changed.
    pub(super) fn listened_today(&mut self, now_secs: u64) -> u64 {
        let day = history::local_day(now_secs, history::local_offset_secs());
        let noted = self.history.len();
        let base = match self.goal_today {
            Some((d, n, ms)) if d == day && n == noted => ms,
            _ => {
                let ms = history::goal_stats(&self.history, now_secs, history::local_offset_secs(), 0, 0).today_ms;
                self.goal_today = Some((day, noted, ms));
                ms
            }
        };
        base + self.history_tracker.in_progress_ms()
    }

    /// Says so once per day when the daily goal is reached.
    pub(super) fn check_goal(&mut self, now_secs: u64) {
        if self.goal_minutes == 0 {
            return;
        }
        let day = history::local_day(now_secs, history::local_offset_secs());
        if self.listened_today(now_secs) >= u64::from(self.goal_minutes) * 60_000 && self.goal_notified != Some(day) {
            self.goal_notified = Some(day);
            if self.goal_seen {
                self.app.apply(Msg::Notice(format!("Daily goal reached: {} of listening today", history::format_listening(u64::from(self.goal_minutes) * 60_000))));
            }
        }
        self.goal_seen = true;
    }

    /// The goal of the day: a field for the minutes, today's progress and the goal streak.
    fn draw_goal(&mut self, ui: &mut egui::Ui) {
        let th = self.theme.clone();
        let title = th.color(&["title"], Color32::WHITE);
        let muted = th.color(&["muted"], Color32::GRAY);
        let accent = th.color(&["accent"], Color32::GREEN);
        ui.horizontal(|ui| {
            ui.label(rich("Daily goal", 20.0, title));
            ui.add_space(8.0);
            if self.goal_minutes == 0 {
                if ui.button("Set a goal").on_hover_text("Listening time per day to reach").clicked() {
                    self.goal_minutes = DEFAULT_GOAL;
                    save_goal(self.goal_minutes);
                }
            } else {
                let mut minutes = self.goal_minutes;
                if ui.add(egui::DragValue::new(&mut minutes).range(5..=MAX_GOAL).speed(0.5).suffix(" min per day")).changed() {
                    self.goal_minutes = minutes;
                    save_goal(minutes);
                }
                if ui.small_button("Turn off").clicked() {
                    self.goal_minutes = 0;
                    save_goal(0);
                }
            }
        });
        if self.goal_minutes == 0 {
            ui.label(rich("Pick a listening time per day and this page counts the days you reached it in a row.", 13.0, muted));
            return;
        }
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let goal_ms = u64::from(self.goal_minutes) * 60_000;
        let stats = history::goal_stats(&self.history, now, history::local_offset_secs(), goal_ms, self.history_tracker.in_progress_ms());
        ui.add_space(6.0);
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width().min(760.0), 14.0), Sense::hover());
        ui.painter().rect_filled(rect, 7.0, Color32::from_white_alpha(20));
        let fraction = (stats.today_ms as f32 / goal_ms as f32).clamp(0.0, 1.0);
        if fraction > 0.0 {
            let fill = Rect::from_min_size(rect.min, vec2((rect.width() * fraction).max(14.0), rect.height()));
            ui.painter().rect_filled(fill, 7.0, accent);
        }
        let note = if stats.met_today {
            format!("Goal reached today: {}", history::format_listening(stats.today_ms))
        } else {
            format!("{} of {} today", history::format_listening(stats.today_ms), history::format_listening(goal_ms))
        };
        ui.label(rich(note, 13.0, muted));
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
            let days = |n: u32| if n == 1 { "1 day".to_owned() } else { format!("{n} days") };
            stat_tile(ui, &days(stats.streak), "Goal streak", title, muted);
            stat_tile(ui, &days(stats.best), "Best streak", title, muted);
        });
        ui.add_space(8.0);
        ui.label(rich("Last 14 days", 13.0, muted));
        let columns: Vec<(String, u64)> = stats
            .days
            .iter()
            .map(|(day, ms)| {
                let (_, _, d) = history::civil_from_days(*day);
                (format!("{}\n{d}", history::weekday(*day)), *ms)
            })
            .collect();
        column_chart(ui, &columns, accent, muted, Some(goal_ms));
    }

    /// Reads the tracker once a second and stores a play when one has ended.
    pub(super) fn track_history(&mut self) {
        if self.history_tick.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.history_tick = Instant::now();
        let now_ms = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
        let entry = self.history_tracker.observe(now_ms, self.app.current_track(), self.app.is_playing());
        self.store_play(entry);
        self.check_goal(now_ms / 1000);
    }

    pub(super) fn store_play(&mut self, entry: Option<history::Entry>) {
        if let Some(entry) = entry {
            history::append(&entry);
            self.history.push(entry);
        }
    }

    pub(super) fn draw_history_page(&mut self, ui: &mut egui::Ui) {
        let th = self.theme.clone();
        let title = th.color(&["title"], Color32::WHITE);
        let muted = th.color(&["muted"], Color32::GRAY);
        let accent = th.color(&["accent"], Color32::GREEN);
        ui.horizontal(|ui| {
            for (i, (label, _)) in RANGES.iter().enumerate() {
                if ui.selectable_label(self.history_range == i, *label).clicked() {
                    self.history_range = i;
                }
            }
        });
        ui.add_space(12.0);
        if self.history.is_empty() {
            self.draw_goal(ui);
            ui.add_space(12.0);
            ui.label(rich(
                "Nothing noted yet. From now on every song you listen to for at least 30 seconds is written to a file on this computer, and this page shows listening time, favorites and streaks from it.",
                14.0,
                muted,
            ));
            return;
        }
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let days = RANGES[self.history_range].1;
        let from = if days == 0 { 0 } else { now.saturating_sub(days * 86_400) };
        let offset = history::local_offset_secs();
        let summary = history::summarize(&self.history, now, offset, from, 10);
        let mut actions = Vec::new();
        egui::ScrollArea::vertical().id_salt("history page").auto_shrink([false, false]).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
                stat_tile(ui, &history::format_listening(summary.listened_ms), "Listening time", title, muted);
                stat_tile(ui, &summary.plays.to_string(), "Plays", title, muted);
                stat_tile(ui, &format!("{} days", summary.streak), "Streak", title, muted);
                if let Some(since) = summary.since {
                    let (y, m, d) = history::civil_from_days(history::local_day(since, offset));
                    stat_tile(ui, &format!("{d:02}.{m:02}.{y}"), "Tracking since", title, muted);
                }
            });
            ui.add_space(18.0);
            self.draw_goal(ui);
            ui.add_space(18.0);
            // With a daily goal the days are shown there already, with the line of the goal.
            if self.goal_minutes == 0 {
                ui.label(rich("Last 14 days", 20.0, title));
                ui.add_space(6.0);
                column_chart(ui, &day_columns(&summary), accent, muted, None);
                ui.add_space(18.0);
            }
            ui.label(rich("Time of day", 20.0, title));
            ui.add_space(6.0);
            column_chart(ui, &hour_columns(&summary), accent, muted, None);
            ui.add_space(18.0);
            ui.label(rich("Time of week", 20.0, title));
            ui.add_space(6.0);
            week_grid(ui, &summary.week, accent, muted);
            ui.add_space(18.0);

            let half = ((ui.available_width() - 24.0) / 2.0).max(240.0);
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(half);
                    ui.label(rich("Most played songs", 20.0, title));
                    ui.add_space(6.0);
                    for (i, top) in summary.tracks.iter().enumerate() {
                        let sub = format!("{}  \u{b7}  {} plays", top.detail, top.plays);
                        if self.stat_row(ui, ("htrack", i), i + 1, None, &top.name, &sub, false, Subject::from_uri(&top.uri, &top.name, None)) {
                            actions.push(Action::Play(PlayTarget::Uris(vec![top.uri.clone()])));
                        }
                    }
                });
                ui.add_space(24.0);
                ui.vertical(|ui| {
                    ui.set_width(half);
                    ui.label(rich("Most played artists", 20.0, title));
                    ui.add_space(6.0);
                    let top = summary.artists.first().map_or(1, |a| a.plays).max(1);
                    for a in &summary.artists {
                        bar(ui, &a.name, a.plays as f32 / top as f32, &format!("{} plays", a.plays), half, accent);
                    }
                });
            });
            ui.add_space(14.0);
            ui.label(rich("Kept on this computer only, in history.jsonl in the config folder.", 12.0, muted));
            ui.add_space(20.0);
        });
        self.run(actions);
    }
}

/// The last 14 days as columns: label and listening time.
fn day_columns(summary: &Summary) -> Vec<(String, u64)> {
    summary
        .days
        .iter()
        .map(|(day, ms)| {
            let (_, _, d) = history::civil_from_days(*day);
            (format!("{}\n{d}", history::weekday(*day)), *ms)
        })
        .collect()
}

/// The 24 hours of the day as columns, labelled every third hour.
fn hour_columns(summary: &Summary) -> Vec<(String, u64)> {
    summary
        .hours
        .iter()
        .enumerate()
        .map(|(h, ms)| (if h % 3 == 0 { format!("{h}") } else { String::new() }, *ms))
        .collect()
}

/// Columns side by side, the tallest one fills the height. The labels sit under the columns.
pub(super) fn column_chart(ui: &mut egui::Ui, columns: &[(String, u64)], color: Color32, label: Color32, goal: Option<u64>) {
    let width = ui.available_width().min(760.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 150.0), Sense::hover());
    let max = columns.iter().map(|c| c.1).chain(goal).max().unwrap_or(0).max(1);
    let slot = width / columns.len().max(1) as f32;
    let chart_h = rect.height() - 34.0;
    let painter = ui.painter();
    for (i, (text, value)) in columns.iter().enumerate() {
        let x = rect.left() + slot * i as f32;
        let h = (chart_h * *value as f32 / max as f32).max(if *value > 0 { 3.0 } else { 1.5 });
        let col = Rect::from_min_max(pos2(x + slot * 0.18, rect.top() + chart_h - h), pos2(x + slot * 0.82, rect.top() + chart_h));
        let hovered = resp.hover_pos().is_some_and(|p| p.x >= x && p.x < x + slot);
        // With a goal, the days that missed it are dimmer.
        let fill = if goal.is_some_and(|g| *value < g) { color.gamma_multiply(0.55) } else { color };
        painter.rect_filled(col, 3.0, if *value == 0 { Color32::from_white_alpha(20) } else if hovered { Color32::WHITE } else { fill });
        for (n, line) in text.lines().enumerate() {
            painter.text(pos2(x + slot / 2.0, rect.top() + chart_h + 6.0 + n as f32 * 13.0), Align2::CENTER_TOP, line, FontId::proportional(11.0), label);
        }
        if hovered {
            painter.text(pos2(x + slot / 2.0, col.top() - 4.0), Align2::CENTER_BOTTOM, history::format_listening(*value), FontId::proportional(11.0), Color32::WHITE);
        }
    }
    if let Some(goal) = goal {
        let y = rect.top() + chart_h - chart_h * goal as f32 / max as f32;
        painter.hline(rect.left()..=rect.left() + width, y, Stroke::new(1.0, Color32::from_white_alpha(110)));
        painter.text(pos2(rect.left() + width, y - 2.0), Align2::RIGHT_BOTTOM, "goal", FontId::proportional(10.0), label);
    }
}

const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

/// Weekday against hour of the day: the darker the cell, the more listening. Hovering a cell
/// says how much.
fn week_grid(ui: &mut egui::Ui, grid: &[[u64; 24]; 7], color: Color32, label: Color32) {
    let label_w = 34.0;
    let width = ui.available_width().min(760.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 7.0 * 20.0 + 38.0), Sense::hover());
    let cell_w = (width - label_w) / 24.0;
    let max = grid.iter().flatten().copied().max().unwrap_or(0).max(1);
    let painter = ui.painter();
    let mut hovered = None;
    for (d, row) in grid.iter().enumerate() {
        let y = rect.top() + d as f32 * 20.0;
        painter.text(pos2(rect.left(), y + 10.0), Align2::LEFT_CENTER, WEEKDAYS[d], FontId::proportional(11.0), label);
        for (h, ms) in row.iter().enumerate() {
            let cell = Rect::from_min_size(pos2(rect.left() + label_w + h as f32 * cell_w, y), vec2(cell_w - 2.0, 18.0));
            let strength = *ms as f32 / max as f32;
            let fill = if *ms == 0 { Color32::from_white_alpha(14) } else { color.gamma_multiply(0.25 + 0.75 * strength) };
            painter.rect_filled(cell, 3.0, fill);
            if resp.hover_pos().is_some_and(|p| cell.expand2(vec2(1.0, 1.0)).contains(p)) {
                painter.rect_stroke(cell, 3.0, Stroke::new(1.5, Color32::WHITE), egui::StrokeKind::Outside);
                hovered = Some((d, h, *ms));
            }
        }
    }
    for h in (0..24).step_by(3) {
        painter.text(pos2(rect.left() + label_w + h as f32 * cell_w + cell_w / 2.0, rect.top() + 7.0 * 20.0 + 4.0), Align2::CENTER_TOP, h.to_string(), FontId::proportional(11.0), label);
    }
    let note = match hovered {
        Some((d, h, ms)) => format!("{} {h}:00  \u{b7}  {}", WEEKDAYS[d], history::format_listening(ms)),
        None => "Hover a cell to see the time.".to_owned(),
    };
    painter.text(pos2(rect.left() + label_w, rect.bottom() - 2.0), Align2::LEFT_BOTTOM, note, FontId::proportional(11.0), label);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_goal_is_announced_once_a_day_and_not_when_it_was_reached_before_the_start() {
        let mut gui = super::super::tests::gui();
        let play = |ts: u64, ms: u64| history::Entry { ts, uri: "u".into(), name: "n".into(), artists: vec![], album: String::new(), duration_ms: 200_000, listened_ms: ms, image: None };
        let now = 1_800_000_000u64;
        gui.goal_minutes = 10;
        gui.history = vec![play(now - 10, 11 * 60_000)];
        let said = |gui: &GuiApp| gui.app.status.as_ref().is_some_and(|s| s.text.starts_with("Daily goal reached"));
        gui.check_goal(now);
        assert!(!said(&gui), "reached before the window looked: no announcement");
        assert_eq!(gui.goal_notified, Some(history::local_day(now, history::local_offset_secs())));

        // The next day starts at zero and the goal is reached while the window runs.
        let tomorrow = now + 86_400;
        gui.history.clear();
        gui.check_goal(tomorrow);
        assert!(!said(&gui));
        gui.history.push(play(tomorrow, 10 * 60_000));
        gui.check_goal(tomorrow + 5);
        assert!(said(&gui), "{:?}", gui.app.status);
        // Said once only.
        gui.app.status = None;
        gui.check_goal(tomorrow + 10);
        assert!(!said(&gui));
        // No goal, no announcement and nothing counted.
        gui.goal_minutes = 0;
        gui.goal_notified = None;
        gui.check_goal(tomorrow + 20);
        assert_eq!(gui.goal_notified, None);
    }

    #[tokio::test]
    async fn the_history_page_draws_with_and_without_a_goal() {
        let ctx = egui::Context::default();
        let mut gui = super::super::tests::gui();
        let play = |ts: u64| history::Entry { ts, uri: "u".into(), name: "n".into(), artists: vec!["a".into()], album: String::new(), duration_ms: 200_000, listened_ms: 120_000, image: None };
        for goal in [0, 5, 1000] {
            for entries in [Vec::new(), vec![play(1_800_000_000), play(1_800_000_100)]] {
                gui.goal_minutes = goal;
                gui.history = entries;
                gui.show_stats = true;
                gui.stats_page = StatsPage::History;
                super::super::tests::frame(&mut gui, &ctx);
            }
        }
    }

    #[test]
    fn the_charts_have_one_column_per_day_and_hour() {
        let summary = Summary { days: (0..14).map(|d| (d, 1000)).collect(), ..Summary::default() };
        assert_eq!(day_columns(&summary).len(), 14);
        assert!(day_columns(&summary)[0].0.starts_with("Thu"));
        let hours = hour_columns(&summary);
        assert_eq!(hours.len(), 24);
        assert_eq!(hours[6].0, "6");
        assert_eq!(hours[7].0, "");
    }
}
