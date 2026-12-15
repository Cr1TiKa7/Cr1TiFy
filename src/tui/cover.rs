//! Cover art in the terminal, drawn with half blocks: every cell shows two pixels,
//! the upper one as the foreground of `▀` and the lower one as the background.
//! That works in any terminal with true color, without a graphics protocol.

use image::{RgbImage, imageops::FilterType};
use ratatui::{buffer::Buffer, layout::Rect, style::Color, widgets::Widget};

/// Small covers (cards, lists) are kept at most this many pixels wide or high.
pub const THUMB_SIZE: u32 = 160;
/// The cover of the playing song is kept at full size: the Now Playing page shows it large.
pub const COVER_SIZE: u32 = 640;

/// Decodes JPEG or PNG bytes into an RGB image at most `max` pixels wide or high, never
/// enlarged. `None` if the data is not an image.
pub fn decode(bytes: &[u8], max: u32) -> Option<RgbImage> {
    let img = image::load_from_memory(bytes).ok()?;
    let img = if img.width() > max || img.height() > max { img.thumbnail(max, max) } else { img };
    Some(img.to_rgb8())
}

/// Size in cells (columns, rows) of an image of `img_w` x `img_h` pixels when it is fitted
/// into `max_cols` x `max_rows` cells. A cell is one pixel wide and two pixels high.
pub fn fit_size(img_w: u32, img_h: u32, max_cols: u16, max_rows: u16) -> (u16, u16) {
    if img_w == 0 || img_h == 0 || max_cols == 0 || max_rows == 0 {
        return (0, 0);
    }
    let (avail_w, avail_h) = (max_cols as f64, max_rows as f64 * 2.0);
    let scale = (avail_w / img_w as f64).min(avail_h / img_h as f64);
    let cols = ((img_w as f64 * scale).floor() as u16).clamp(1, max_cols);
    let rows = (((img_h as f64 * scale) / 2.0).ceil() as u16).clamp(1, max_rows);
    (cols, rows)
}

/// Draws an image into the top left corner of the area, as large as fits.
pub struct Cover<'a>(pub &'a RgbImage);

impl Widget for Cover<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let (cols, rows) = fit_size(self.0.width(), self.0.height(), area.width, area.height);
        if cols == 0 || rows == 0 {
            return;
        }
        let resized = image::imageops::resize(self.0, cols as u32, rows as u32 * 2, FilterType::Triangle);
        for row in 0..rows {
            for col in 0..cols {
                let top = resized.get_pixel(col as u32, row as u32 * 2).0;
                let bottom = resized.get_pixel(col as u32, row as u32 * 2 + 1).0;
                buf[(area.x + col, area.y + row)]
                    .set_symbol("▀")
                    .set_fg(Color::Rgb(top[0], top[1], top[2]))
                    .set_bg(Color::Rgb(bottom[0], bottom[1], bottom[2]));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use image::Rgb;
    use ratatui::{Terminal, backend::TestBackend, layout::Rect};

    use super::*;

    #[test]
    fn fit_keeps_the_aspect_ratio() {
        // A square image is twice as many columns as rows.
        assert_eq!(fit_size(300, 300, 40, 10), (20, 10));
        assert_eq!(fit_size(300, 300, 10, 10), (10, 5));
        // A wide image fills the width.
        assert_eq!(fit_size(200, 100, 40, 40), (40, 10));
        assert_eq!(fit_size(0, 100, 10, 10), (0, 0));
        assert_eq!(fit_size(100, 100, 0, 10), (0, 0));
    }

    #[test]
    fn half_blocks_carry_the_top_and_bottom_pixel() {
        // 4x4 pixels fill 4 columns and 2 rows exactly, so nothing is blended by scaling.
        let mut img = RgbImage::new(4, 4);
        for (_, y, px) in img.enumerate_pixels_mut() {
            *px = if y < 2 { Rgb([255, 0, 0]) } else { Rgb([0, 0, 255]) };
        }
        let mut terminal = Terminal::new(TestBackend::new(10, 6)).unwrap();
        terminal
            .draw(|f| f.render_widget(Cover(&img), Rect::new(1, 1, 4, 2)))
            .unwrap();
        let buf = terminal.backend().buffer().clone();
        // Upper cell row is red over red, lower cell row is blue over blue.
        assert_eq!(buf[(1, 1)].symbol(), "▀");
        assert_eq!(buf[(1, 1)].fg, Color::Rgb(255, 0, 0));
        assert_eq!(buf[(1, 1)].bg, Color::Rgb(255, 0, 0));
        assert_eq!(buf[(4, 2)].fg, Color::Rgb(0, 0, 255));
        assert_eq!(buf[(4, 2)].bg, Color::Rgb(0, 0, 255));
        // Outside the area nothing is drawn.
        assert_eq!(buf[(0, 0)].symbol(), " ");
        assert_eq!(buf[(5, 1)].symbol(), " ");
    }

    #[test]
    fn a_split_cell_shows_both_colors() {
        // 2 pixels high, so one cell row: red above blue.
        let mut img = RgbImage::new(1, 2);
        img.put_pixel(0, 0, Rgb([255, 0, 0]));
        img.put_pixel(0, 1, Rgb([0, 0, 255]));
        let mut terminal = Terminal::new(TestBackend::new(3, 3)).unwrap();
        terminal
            .draw(|f| f.render_widget(Cover(&img), Rect::new(0, 0, 1, 1)))
            .unwrap();
        let cell = terminal.backend().buffer()[(0, 0)].clone();
        assert_eq!(cell.fg, Color::Rgb(255, 0, 0));
        assert_eq!(cell.bg, Color::Rgb(0, 0, 255));
    }

    #[test]
    fn empty_areas_do_not_panic() {
        let img = RgbImage::new(10, 10);
        let mut terminal = Terminal::new(TestBackend::new(5, 5)).unwrap();
        terminal.draw(|f| f.render_widget(Cover(&img), Rect::new(0, 0, 0, 3))).unwrap();
        terminal.draw(|f| f.render_widget(Cover(&img), Rect::new(0, 0, 3, 0))).unwrap();
    }

    #[test]
    fn decode_handles_png_and_garbage() {
        let img = RgbImage::from_pixel(300, 200, Rgb([10, 20, 30]));
        let mut png = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let small = decode(&png, THUMB_SIZE).unwrap();
        // Shrunk to the stored size, aspect ratio kept.
        assert_eq!(small.width(), 160);
        assert_eq!(small.height(), 107);
        // Smaller than the limit: kept as it is.
        let full = decode(&png, COVER_SIZE).unwrap();
        assert_eq!((full.width(), full.height()), (300, 200));
        assert!(decode(b"not an image", THUMB_SIZE).is_none());
    }
}
