//! The "History" page of the statistics: what the window itself noted about your listening
//! (see [`crate::history`]), so it can look back further than the 50 plays the API keeps.

use super::*;
use crate::history::{self, Summary};

/// The time ranges of the page: label and how many days back (0 is all of the history).
const RANGES: [(&str, u64); 3] = [("Last 7 days", 7), ("Last 30 days", 30), ("All time", 0)];

impl GuiApp {
    /// Reads the tracker once a second and stores a play when one has ended.
    pub(super) fn track_history(&mut self) {
        if self.history_tick.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.history_tick = Instant::now();
        let now_ms = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
        let entry = self.history_tracker.observe(now_ms, self.app.current_track(), self.app.is_playing());
        self.store_play(entry);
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
            ui.label(rich("Last 14 days", 20.0, title));
            ui.add_space(6.0);
            column_chart(ui, &day_columns(&summary), accent, muted);
            ui.add_space(18.0);
            ui.label(rich("Time of day", 20.0, title));
            ui.add_space(6.0);
            column_chart(ui, &hour_columns(&summary), accent, muted);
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
pub(super) fn column_chart(ui: &mut egui::Ui, columns: &[(String, u64)], color: Color32, label: Color32) {
    let width = ui.available_width().min(760.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 150.0), Sense::hover());
    let max = columns.iter().map(|c| c.1).max().unwrap_or(0).max(1);
    let slot = width / columns.len().max(1) as f32;
    let chart_h = rect.height() - 34.0;
    let painter = ui.painter();
    for (i, (text, value)) in columns.iter().enumerate() {
        let x = rect.left() + slot * i as f32;
        let h = (chart_h * *value as f32 / max as f32).max(if *value > 0 { 3.0 } else { 1.5 });
        let col = Rect::from_min_max(pos2(x + slot * 0.18, rect.top() + chart_h - h), pos2(x + slot * 0.82, rect.top() + chart_h));
        let hovered = resp.hover_pos().is_some_and(|p| p.x >= x && p.x < x + slot);
        painter.rect_filled(col, 3.0, if *value == 0 { Color32::from_white_alpha(20) } else if hovered { Color32::WHITE } else { color });
        for (n, line) in text.lines().enumerate() {
            painter.text(pos2(x + slot / 2.0, rect.top() + chart_h + 6.0 + n as f32 * 13.0), Align2::CENTER_TOP, line, FontId::proportional(11.0), label);
        }
        if hovered {
            painter.text(pos2(x + slot / 2.0, col.top() - 4.0), Align2::CENTER_BOTTOM, history::format_listening(*value), FontId::proportional(11.0), Color32::WHITE);
        }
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
