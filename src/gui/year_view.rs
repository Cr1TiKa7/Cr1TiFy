//! "Your year": the "Year" page of the statistics. Like Spotify's Wrapped, but made of the
//! history the window keeps (see [`crate::history`]), so it works for any year it has seen.

use super::*;
use crate::history::{self, YearReview};

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const TOP: usize = 5;

impl GuiApp {
    pub(super) fn draw_year_page(&mut self, ui: &mut egui::Ui) {
        let th = self.theme.clone();
        let title = th.color(&["title"], Color32::WHITE);
        let muted = th.color(&["muted"], Color32::GRAY);
        let accent = th.color(&["accent"], Color32::GREEN);
        let offset = history::local_offset_secs();
        let years = history::years(&self.history, offset);
        let Some(&newest) = years.first() else {
            ui.label(rich("Nothing noted yet. Your year fills up from the songs you listen to in this window.", 14.0, muted));
            return;
        };
        let year = self.year_pick.filter(|y| years.contains(y)).unwrap_or(newest);
        if years.len() > 1 {
            ui.horizontal(|ui| {
                for y in &years {
                    if ui.selectable_label(year == *y, y.to_string()).clicked() {
                        self.year_pick = Some(*y);
                    }
                }
            });
            ui.add_space(8.0);
        }
        let review = self.year_review_of(year, offset);
        let mut actions = Vec::new();
        egui::ScrollArea::vertical().id_salt("year page").auto_shrink([false, false]).show(ui, |ui| {
            ui.label(rich(format!("Your {year}"), 26.0, title));
            ui.add_space(10.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
                stat_tile(ui, &history::format_listening(review.listened_ms), "Listening time", title, muted);
                stat_tile(ui, &review.plays.to_string(), "Plays", title, muted);
                stat_tile(ui, &review.active_days.to_string(), "Days with music", title, muted);
                stat_tile(ui, &format!("{} days", review.longest_streak), "Longest streak", title, muted);
                if let Some(n) = review.new_artists {
                    stat_tile(ui, &n.to_string(), "New artists", title, muted);
                }
                if let Some(h) = review.peak_hour {
                    stat_tile(ui, &format!("{h}:00"), "Favorite hour", title, muted);
                }
            });
            if let Some((day, ms)) = review.busiest_day {
                let (y, m, d) = history::civil_from_days(day);
                ui.add_space(10.0);
                ui.label(rich(
                    format!("Your biggest day was {} {d:02}.{m:02}.{y} with {}.", history::weekday(day), history::format_listening(ms)),
                    14.0,
                    muted,
                ));
            }
            ui.add_space(18.0);
            ui.label(rich("Month by month", 20.0, title));
            ui.add_space(6.0);
            let columns: Vec<(String, u64)> = MONTHS.iter().zip(review.months).map(|(m, ms)| ((*m).to_owned(), ms)).collect();
            history_view::column_chart(ui, &columns, accent, muted, None);
            ui.add_space(18.0);
            let half = ((ui.available_width() - 24.0) / 2.0).max(240.0);
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(half);
                    ui.label(rich("Songs of the year", 20.0, title));
                    ui.add_space(6.0);
                    for (i, top) in review.tracks.iter().enumerate() {
                        let sub = format!("{}  \u{b7}  {} plays", top.detail, top.plays);
                        if self.stat_row(ui, ("ytrack", i), i + 1, None, &top.name, &sub, false, Subject::from_uri(&top.uri, &top.name, None)) {
                            actions.push(Action::Play(PlayTarget::Uris(vec![top.uri.clone()])));
                        }
                    }
                });
                ui.add_space(24.0);
                ui.vertical(|ui| {
                    ui.set_width(half);
                    ui.label(rich("Artists of the year", 20.0, title));
                    ui.add_space(6.0);
                    let top = review.artists.first().map_or(1, |a| a.plays).max(1);
                    for a in &review.artists {
                        bar(ui, &a.name, a.plays as f32 / top as f32, &format!("{} plays", a.plays), half, accent);
                    }
                });
            });
            ui.add_space(14.0);
            if let Some(since) = self.history.iter().map(|e| e.ts).min() {
                let (y, m, d) = history::civil_from_days(history::local_day(since, offset));
                ui.label(rich(format!("Made of the plays this window noted, since {d:02}.{m:02}.{y}."), 12.0, muted));
            }
            ui.add_space(20.0);
        });
        self.run(actions);
    }

    /// The review of a year, made again only when the history grew or another year is asked for.
    fn year_review_of(&mut self, year: i64, offset: i64) -> std::sync::Arc<YearReview> {
        let key = (year, self.history.len());
        if let Some((k, review)) = &self.year_cache
            && *k == key
        {
            return review.clone();
        }
        let review = std::sync::Arc::new(history::year_review(&self.history, year, offset, TOP));
        self.year_cache = Some((key, review.clone()));
        review
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_month_labels_are_twelve() {
        assert_eq!(super::MONTHS.len(), 12);
    }
}
