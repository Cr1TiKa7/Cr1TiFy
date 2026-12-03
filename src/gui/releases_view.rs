//! The list of new releases of the artists you follow, newest first, as rows with the cover,
//! the date and the kind of release. The home page shows the last weeks as cards, this page
//! goes back further and can be filtered.

use super::*;
use crate::release_radar::{self, WINDOW_DAYS, WIDE_DAYS};

/// The time spans the page offers, in days.
const SPANS: [(u64, &str); 2] = [(WINDOW_DAYS, "4 weeks"), (WIDE_DAYS, "3 months")];

/// The releases within `days` of `today` that `kind` shows, newest first. Releases that only
/// know their year or month are not in the list: nothing says they are new.
pub(super) fn releases_within(all: &[Album], today: u64, days: u64, kind: artist_view::Disco) -> Vec<&Album> {
    let mut list: Vec<(u64, &Album)> = all
        .iter()
        .filter(|a| kind.shows(a))
        .filter_map(|a| Some((release_radar::release_day(a.release_date.as_deref()?)?, a)))
        .filter(|(day, _)| *day <= today && today - *day <= days)
        .collect();
    list.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
    list.into_iter().map(|(_, a)| a).collect()
}

impl GuiApp {
    pub(super) fn open_releases(&mut self) {
        self.close_overlays();
        self.show_releases = true;
        self.mark_radar_seen();
    }

    pub(super) fn draw_releases(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let th = self.theme.clone();
        let muted = th.color(&["muted"], Color32::GRAY);
        let title = th.color(&["title"], Color32::WHITE);
        let all = self.app.releases.clone();
        let list: Vec<Album> = releases_within(&all, release_radar::today(), SPANS[self.releases_span].0, self.releases_kind).into_iter().cloned().collect();
        let mut open: Option<usize> = None;
        ui.scope_builder(UiBuilder::new().max_rect(rect.shrink(28.0)), |ui| {
            ui.horizontal(|ui| {
                ui.label(rich("New releases", 26.0, title));
                ui.add_space(12.0);
                for (i, (_, label)) in SPANS.iter().enumerate() {
                    if ui.selectable_label(self.releases_span == i, rich(*label, 14.0, Color32::PLACEHOLDER)).clicked() {
                        self.releases_span = i;
                    }
                }
                ui.add_space(12.0);
                for (kind, label) in [(artist_view::Disco::All, "All"), (artist_view::Disco::Albums, "Albums & EPs"), (artist_view::Disco::Singles, "Singles")] {
                    if ui.selectable_label(self.releases_kind == kind, rich(label, 14.0, Color32::PLACEHOLDER)).clicked() {
                        self.releases_kind = kind;
                    }
                }
            });
            ui.label(rich(format!("{} releases of the artists you follow", list.len()), 13.0, muted));
            ui.add_space(8.0);
            if list.is_empty() {
                ui.label(rich(if all.is_empty() { "Nothing loaded yet." } else { "Nothing of this kind in this time." }, 14.0, muted));
            }
            egui::ScrollArea::vertical().id_salt("releases page").auto_shrink([false, false]).show_rows(ui, stats_view::ROW_HEIGHT, list.len(), |ui, range| {
                for i in range {
                    let album = &list[i];
                    let date = album.release_date.as_deref().unwrap_or("");
                    let artists = album.artists.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ");
                    let kind = match album.album_type.as_deref() {
                        Some("single") if album.total_tracks.unwrap_or(1) <= 3 => "Single",
                        Some("single") => "EP",
                        Some("compilation") => "Compilation",
                        _ => "Album",
                    };
                    let image = image_url(&album.images);
                    if self.stat_row(ui, ("release", i), 0, image.as_deref(), &album.name, &format!("{date}  \u{b7}  {artists}  \u{b7}  {kind}"), false, Some(Subject::from_album(album))) {
                        open = Some(i);
                    }
                }
            });
        });
        if let Some(i) = open
            && let Some(id) = list[i].id.clone()
        {
            let album = &list[i];
            self.open_album_by_uri(id, album.name.clone(), album.uri.clone(), image_url(&album.images));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn album(id: &str, date: &str, kind: &str, tracks: u32) -> Album {
        serde_json::from_value(serde_json::json!({ "id": id, "name": id, "uri": format!("spotify:album:{id}"), "release_date": date, "album_type": kind, "total_tracks": tracks })).unwrap()
    }

    #[test]
    fn the_list_is_newest_first_within_the_span_and_filtered_by_kind() {
        let today = release_radar::release_day("2026-12-02").unwrap();
        let all = vec![
            album("old", "2026-08-01", "album", 10),
            album("mid", "2026-11-20", "single", 1),
            album("new", "2026-12-01", "album", 9),
            album("future", "2026-12-20", "album", 9),
            album("year", "2026", "album", 9),
            album("ep", "2026-11-25", "single", 5),
        ];
        let names = |days, kind| releases_within(&all, today, days, kind).iter().map(|a| a.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(WINDOW_DAYS, artist_view::Disco::All), ["new", "ep", "mid"]);
        assert_eq!(names(WIDE_DAYS, artist_view::Disco::All), ["new", "ep", "mid"]);
        assert_eq!(names(WINDOW_DAYS, artist_view::Disco::Singles), ["mid"]);
        assert_eq!(names(WINDOW_DAYS, artist_view::Disco::Albums), ["new", "ep"]);
        assert_eq!(names(150, artist_view::Disco::All).last().map(String::as_str), Some("old"));
    }
}
