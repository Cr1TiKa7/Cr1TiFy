//! Colors taken from the cover of the playing song: a dark tint for backgrounds, a bright
//! accent for text and buttons, and a tiny version of the cover that, stretched over the
//! window, looks like a blur (used by themes with `--backdrop: cover;`).

use eframe::egui::{self, Color32};
use image::RgbImage;

/// The colors of one cover.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    /// The main color of the cover, darkened so that white text stays readable on it.
    pub tint: Color32,
    /// The main color of the cover, lightened so that it is readable on dark backgrounds.
    pub accent: Color32,
}

impl Palette {
    /// Whether the accent has a color at all. A gray or black and white cover gives a gray
    /// accent, which shows nothing a gray icon does not (the chosen accent is used then).
    pub fn is_colorful(&self) -> bool {
        let (_, s, _) = hsv([self.accent.r() as f32, self.accent.g() as f32, self.accent.b() as f32]);
        s >= MIN_SATURATION
    }
}

/// How saturated (0 to 1) an accent has to be to count as a color.
const MIN_SATURATION: f32 = 0.2;

/// Side of the blur image in pixels.
const BLUR_SIDE: usize = 96;
/// Radius (in cells of the blur image) and number of the box blur passes: three passes
/// come close to a Gaussian blur.
const BLUR_RADIUS: usize = 5;
const BLUR_PASSES: usize = 3;
const HUE_BUCKETS: usize = 12;
/// Brightness (0 to 255) of the tint at most, and of the accent at least.
const TINT_MAX: f32 = 105.0;
const TINT_MIN: f32 = 48.0;
const ACCENT_MIN: f32 = 140.0;

fn lum(c: [f32; 3]) -> f32 {
    0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]
}

/// (hue 0..360, saturation 0..1, value 0..1)
fn hsv(c: [f32; 3]) -> (f32, f32, f32) {
    let [r, g, b] = [c[0] / 255.0, c[1] / 255.0, c[2] / 255.0];
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        60.0 * (((g - b) / d) % 6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    (if h < 0.0 { h + 360.0 } else { h }, if max == 0.0 { 0.0 } else { d / max }, max)
}

/// The color the eye sees as the main one: the most colorful hue, weighted by how saturated
/// and bright its pixels are. Gray or black and white covers give their average.
fn main_color(img: &RgbImage) -> [f32; 3] {
    let pixels = (img.width() * img.height()).max(1) as usize;
    let step = (pixels / 4096).max(1);
    let mut buckets = [([0.0f32; 3], 0.0f32); HUE_BUCKETS];
    let mut average = ([0.0f32; 3], 0.0f32);
    for p in img.pixels().step_by(step) {
        let c = [p[0] as f32, p[1] as f32, p[2] as f32];
        for i in 0..3 {
            average.0[i] += c[i];
        }
        average.1 += 1.0;
        let (h, s, v) = hsv(c);
        if s < 0.18 || v < 0.18 {
            continue;
        }
        let w = s * (0.35 + v);
        let b = ((h / 360.0 * HUE_BUCKETS as f32) as usize).min(HUE_BUCKETS - 1);
        for i in 0..3 {
            buckets[b].0[i] += c[i] * w;
        }
        buckets[b].1 += w;
    }
    let all = average.1.max(1.0);
    let mean = [average.0[0] / all, average.0[1] / all, average.0[2] / all];
    let (sum, weight) = buckets.iter().copied().fold(([0.0; 3], 0.0f32), |best, b| if b.1 > best.1 { b } else { best });
    // Too little color in the whole cover: take the average instead.
    if weight < 0.04 * all {
        return mean;
    }
    [sum[0] / weight, sum[1] / weight, sum[2] / weight]
}

fn rgb(c: [f32; 3]) -> Color32 {
    Color32::from_rgb(c[0].round().clamp(0.0, 255.0) as u8, c[1].round().clamp(0.0, 255.0) as u8, c[2].round().clamp(0.0, 255.0) as u8)
}

/// Scales a color toward black (`factor` below 1) or toward white (`factor` above 1).
fn mix_to(c: [f32; 3], target: f32, amount: f32) -> [f32; 3] {
    [c[0] + (target - c[0]) * amount, c[1] + (target - c[1]) * amount, c[2] + (target - c[2]) * amount]
}

/// The tint and the accent of a cover.
pub fn palette(img: &RgbImage) -> Palette {
    let main = main_color(img);

    let mut tint = main;
    let l = lum(tint);
    if l > TINT_MAX {
        let k = TINT_MAX / l;
        tint = [tint[0] * k, tint[1] * k, tint[2] * k];
    } else if l < TINT_MIN {
        // A very dark cover still gets a visible, neutral lift.
        tint = mix_to(tint, 255.0, (TINT_MIN - l) / (255.0 - l));
    }

    let mut accent = main;
    // Pull toward white in small steps until it reads on a dark background.
    for _ in 0..12 {
        if lum(accent) >= ACCENT_MIN {
            break;
        }
        accent = mix_to(accent, 255.0, 0.12);
    }
    Palette { tint: rgb(tint), accent: rgb(accent) }
}

/// A soft blur of the cover: its average on a 96 x 96 grid, blurred some more. Stretched over
/// the window with linear filtering it has no visible blocks.
pub fn blur_image(img: &RgbImage) -> egui::ColorImage {
    let (w, h) = (img.width().max(1) as usize, img.height().max(1) as usize);
    let span = |c: usize, len: usize| {
        let from = (c * len / BLUR_SIDE).min(len - 1);
        (from, ((c + 1) * len / BLUR_SIDE).clamp(from + 1, len))
    };
    let mut chan: [Vec<f32>; 3] = std::array::from_fn(|_| vec![0f32; BLUR_SIDE * BLUR_SIDE]);
    for cy in 0..BLUR_SIDE {
        let (y0, y1) = span(cy, h);
        for cx in 0..BLUR_SIDE {
            let (x0, x1) = span(cx, w);
            let mut sum = [0f32; 3];
            for y in y0..y1 {
                for x in x0..x1 {
                    let p = img.get_pixel(x as u32, y as u32);
                    sum[0] += p[0] as f32;
                    sum[1] += p[1] as f32;
                    sum[2] += p[2] as f32;
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as f32;
            for c in 0..3 {
                chan[c][cy * BLUR_SIDE + cx] = sum[c] / n;
            }
        }
    }
    for ch in &mut chan {
        for _ in 0..BLUR_PASSES {
            box_blur(ch, BLUR_SIDE, BLUR_RADIUS, true);
            box_blur(ch, BLUR_SIDE, BLUR_RADIUS, false);
        }
    }
    let pixels = (0..BLUR_SIDE * BLUR_SIDE)
        .map(|i| Color32::from_rgb(chan[0][i].round() as u8, chan[1][i].round() as u8, chan[2][i].round() as u8))
        .collect();
    egui::ColorImage::new([BLUR_SIDE, BLUR_SIDE], pixels)
}

/// One box blur pass along rows (`horizontal`) or columns of a `side` x `side` grid. The
/// edges repeat their outermost cell.
fn box_blur(v: &mut [f32], side: usize, radius: usize, horizontal: bool) {
    let mut line = vec![0f32; side];
    let window = (2 * radius + 1) as f32;
    for outer in 0..side {
        let at = |inner: usize| if horizontal { outer * side + inner } else { inner * side + outer };
        for (i, slot) in line.iter_mut().enumerate() {
            *slot = v[at(i)];
        }
        let get = |i: isize| line[i.clamp(0, side as isize - 1) as usize];
        let mut sum: f32 = (-(radius as isize)..=radius as isize).map(get).sum();
        for i in 0..side {
            v[at(i)] = sum / window;
            sum += get(i as isize + radius as isize + 1) - get(i as isize - radius as isize);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(r: u8, g: u8, b: u8) -> RgbImage {
        RgbImage::from_pixel(64, 64, image::Rgb([r, g, b]))
    }

    #[test]
    fn a_bright_red_cover_gives_a_dark_red_tint_and_a_red_accent() {
        let p = palette(&solid(230, 30, 30));
        assert!(lum([p.tint.r() as f32, p.tint.g() as f32, p.tint.b() as f32]) <= TINT_MAX + 1.0);
        assert!(p.tint.r() > p.tint.g() && p.tint.r() > p.tint.b());
        assert!(p.accent.r() > 200 && p.accent.g() < 120);
    }

    #[test]
    fn dark_covers_are_lifted_for_the_accent() {
        let p = palette(&solid(10, 20, 60));
        assert!(lum([p.accent.r() as f32, p.accent.g() as f32, p.accent.b() as f32]) >= ACCENT_MIN - 1.0);
        assert!(p.tint.b() > p.tint.r(), "still bluish: {:?}", p.tint);
    }

    #[test]
    fn the_colorful_part_wins_over_a_big_gray_area() {
        let mut img = solid(120, 120, 120);
        for y in 0..20 {
            for x in 0..20 {
                img.put_pixel(x, y, image::Rgb([20, 200, 60]));
            }
        }
        let p = palette(&img);
        assert!(p.accent.g() > p.accent.r() + 40, "{:?}", p.accent);
    }

    #[test]
    fn only_a_cover_with_color_gives_a_colored_accent() {
        assert!(!palette(&solid(128, 128, 128)).is_colorful());
        assert!(!palette(&solid(20, 20, 22)).is_colorful());
        assert!(!palette(&solid(235, 235, 235)).is_colorful());
        assert!(palette(&solid(230, 30, 30)).is_colorful());
        assert!(palette(&solid(60, 100, 200)).is_colorful(), "a blue cover keeps its blue");
        assert!(!palette(&solid(10, 20, 60)).is_colorful(), "a very dark one is lifted to nearly white");
    }

    #[test]
    fn gray_covers_stay_gray() {
        let p = palette(&solid(128, 128, 128));
        assert_eq!(p.tint.r(), p.tint.g());
        assert_eq!(p.tint.g(), p.tint.b());
    }

    #[test]
    fn the_blur_image_is_smooth_and_keeps_the_colors() {
        let mut img = solid(0, 0, 0);
        for y in 0..64 {
            for x in 32..64 {
                img.put_pixel(x, y, image::Rgb([200, 100, 0]));
            }
        }
        let blur = blur_image(&img);
        assert_eq!(blur.resolution(), [BLUR_SIDE, BLUR_SIDE]);
        let row = BLUR_SIDE / 2 * BLUR_SIDE;
        // Dark on the left, orange on the right, and no jump between neighbours.
        assert!(blur.pixels()[row].r() < 10);
        assert!(blur.pixels()[row + BLUR_SIDE - 1].r() > 190);
        let steps = (1..BLUR_SIDE).map(|x| blur.pixels()[row + x].r().abs_diff(blur.pixels()[row + x - 1].r()));
        assert!(steps.max().unwrap() < 25, "a hard edge is left");
    }

    #[test]
    fn a_flat_cover_stays_flat_even_when_small() {
        let blur = blur_image(&RgbImage::from_pixel(8, 8, image::Rgb([40, 80, 120])));
        assert!(blur.pixels().iter().all(|c| *c == Color32::from_rgb(40, 80, 120)));
    }
}
