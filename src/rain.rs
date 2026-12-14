//! The rain a window opens and closes with (`oxin.animations.style =
//! "rain"`), after hexe's floats: glyphs fall down it column by column,
//! uncovering the window as it opens and wiping it away as it closes.
//!
//! The window is cut into cells. Each column has its own head falling from
//! the top, starting a little later or sooner than the next and falling a
//! little faster or slower, with a trail of glyphs behind it. Opening, the
//! window shows above the head and its trail is tinted with the rain;
//! closing, it shows below the head and the trail falls over nothing. The
//! head is the brightest glyph, the trail fades out behind it, and now and
//! then a glyph changes.
//!
//! This module only lays the rain out, as boxes in the window, so it can be
//! tested without a GPU: `visible` is what of the window shows, `quads` the
//! tints and glyphs drawn over it. The renderer (`render::frame`) cuts the
//! window to the first and draws the second from a texture of the glyphs
//! (`atlas`).

use crate::anim::Rect;

/// A cell's size, in logical pixels.
const CELL_W: i32 = 12;
const CELL_H: i32 = 18;

/// A glyph is drawn twice its bitmap's size, centred in its cell.
const GLYPH_W: i32 = 5;
const GLYPH_H: i32 = 7;
const GLYPH_SCALE: i32 = 2;

/// The glyphs the rain falls in, 5 × 7 pixels each, a row per byte with the
/// leftmost pixel in bit 4: digits, shapes like half-width katakana, and a
/// few marks. Drawn by hand, as 0xin has no font to draw them with.
#[rustfmt::skip]
const GLYPHS: [[u8; 7]; 33] = [
    [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110], // 0
    [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110], // 1
    [0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111], // 2
    [0b11111, 0b00010, 0b00100, 0b00010, 0b00001, 0b10001, 0b01110], // 3
    [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010], // 4
    [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110], // 5
    [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110], // 6
    [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000], // 7
    [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110], // 8
    [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100], // 9
    [0b11111, 0b00001, 0b00110, 0b00100, 0b00100, 0b01000, 0b10000], // a
    [0b00001, 0b00010, 0b00100, 0b01100, 0b10100, 0b00100, 0b00100], // i
    [0b00100, 0b11111, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000], // u
    [0b00000, 0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b11111], // e
    [0b00010, 0b11111, 0b00010, 0b00110, 0b01010, 0b10010, 0b00010], // o
    [0b01000, 0b11111, 0b01001, 0b01001, 0b01001, 0b10001, 0b10010], // ka
    [0b00100, 0b11111, 0b00100, 0b11111, 0b00100, 0b00100, 0b00100], // ki
    [0b01000, 0b01111, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000], // ku
    [0b01000, 0b01111, 0b10010, 0b00010, 0b00010, 0b00100, 0b01000], // ke
    [0b00000, 0b11111, 0b00001, 0b00001, 0b00001, 0b00001, 0b11111], // ko
    [0b01010, 0b11111, 0b01010, 0b01010, 0b00010, 0b00100, 0b01000], // sa
    [0b11000, 0b00001, 0b11001, 0b00001, 0b00010, 0b00100, 0b11000], // shi
    [0b10101, 0b10101, 0b10101, 0b00001, 0b00010, 0b00100, 0b01000], // tsu
    [0b01110, 0b00000, 0b11111, 0b00100, 0b00100, 0b00100, 0b01000], // te
    [0b00100, 0b11111, 0b00100, 0b00100, 0b00100, 0b01000, 0b10000], // na
    [0b00000, 0b01010, 0b01010, 0b10001, 0b10001, 0b10001, 0b00000], // ha
    [0b11100, 0b00011, 0b11100, 0b00011, 0b00000, 0b11100, 0b00011], // mi
    [0b10001, 0b10001, 0b10001, 0b10001, 0b00001, 0b00010, 0b00100], // ri
    [0b00000, 0b01100, 0b01100, 0b00000, 0b01100, 0b01100, 0b00000], // :
    [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b01100, 0b01100], // .
    [0b00000, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0b00000], // +
    [0b00000, 0b10101, 0b01110, 0b11111, 0b01110, 0b10101, 0b00000], // *
    [0b00000, 0b00000, 0b11111, 0b00000, 0b11111, 0b00000, 0b00000], // =
];

/// Glyphs sit side by side in the atlas, a transparent pixel apart so a
/// neighbour never bleeds in; after them, one solid cell for the tints.
const ATLAS_STRIDE: i32 = GLYPH_W + 1;
const SOLID: usize = GLYPHS.len();

/// How often a flickering glyph changes, and how many glyphs flicker (one
/// in this many).
const FLICKER_MS: u32 = 95;
const FLICKER_ONE_IN: u32 = 16;

/// The rain over one window, at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Rain {
    /// Uncovering the window (opening), or wiping it away (closing).
    pub(crate) showing: bool,
    /// How far along, eased: 0 at the start, 1 at the end.
    pub(crate) p: f32,
    /// Which rain: every run falls a little differently.
    pub(crate) seed: u32,
    /// Since it started, for the glyphs that flicker.
    pub(crate) elapsed_ms: u32,
}

/// A box to draw over the window: a glyph, or (None) a solid tint. `color`
/// is premultiplied.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Quad {
    pub(crate) rect: Rect,
    pub(crate) glyph: Option<usize>,
    pub(crate) color: [f32; 4],
}

/// One column of the rain: when its head starts falling (as a part of the
/// whole run), how fast, how long its trail is, which colour it falls in.
struct Column {
    delay: f32,
    speed: f32,
    trail: i32,
    color: usize,
}

/// A well-mixed 32-bit hash (lowbias32).
fn hash(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    x
}

/// A number in 0..1 for column `i`'s `salt`.
fn unit(seed: u32, i: i32, salt: u32) -> f32 {
    let h = hash(seed ^ hash((i as u32).wrapping_mul(4).wrapping_add(salt)));
    (h >> 8) as f32 / (1u32 << 24) as f32
}

/// Ease-out: quick at first, settling (opening).
pub(crate) fn ease_out_quad(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t) * (1.0 - t)
}

/// Ease-in-out: slow, quick, slow (closing).
pub(crate) fn ease_in_out_quad(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        2.0 * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(2) / 2.0
    }
}

/// The columns and rows a `w` × `h` window is cut into: whole cells, at
/// least one each way.
fn grid(w: i32, h: i32) -> (i32, i32) {
    ((w / CELL_W).max(1), (h / CELL_H).max(1))
}

/// Where cell boundary `i` of `n` falls across `size`: cells share out the
/// leftover pixels, so together they cover the window exactly.
fn edge(i: i32, n: i32, size: i32) -> i32 {
    (i64::from(i) * i64::from(size) / i64::from(n)) as i32
}

impl Rain {
    fn column(&self, i: i32, colors: usize) -> Column {
        // A slow wave across the columns, plus jitter, as hexe staggers them.
        let phase = unit(self.seed, -1, 0) * std::f32::consts::TAU;
        let wave = 0.08 * (0.5 + 0.5 * (i as f32 * 0.45 + phase).sin());
        let jitter = unit(self.seed, i, 0) * 0.16;
        Column {
            delay: (jitter + wave + 0.06).clamp(0.0, 0.3),
            speed: 1.0 + unit(self.seed, i, 1) * 0.38,
            trail: 6 + (unit(self.seed, i, 2) * 8.0) as i32,
            color: ((unit(self.seed, i, 3) * colors as f32) as usize).min(colors.max(1) - 1),
        }
    }

    /// The row column `c`'s head is in: -1 before it starts, `rows + trail`
    /// once it and its trail have fallen past the bottom.
    fn head(&self, c: &Column, rows: i32) -> i32 {
        let q = ((self.p - c.delay) / (1.0 - c.delay) * c.speed).clamp(0.0, 1.0);
        (q * (rows + c.trail + 1) as f32).floor() as i32 - 1
    }

    /// What of a `w` × `h` window shows, as boxes in it: above each head
    /// as it opens, below it as it closes.
    pub(crate) fn visible(&self, w: i32, h: i32) -> Vec<Rect> {
        let (cols, rows) = grid(w, h);
        let mut out = Vec::new();
        for i in 0..cols {
            let (x0, x1) = (edge(i, cols, w), edge(i + 1, cols, w));
            let head = self.head(&self.column(i, 1), rows);
            let (from, to) = if self.showing {
                (0, head.clamp(0, rows))
            } else {
                ((head + 1).clamp(0, rows), rows)
            };
            if from < to {
                let (y0, y1) = (edge(from, rows, h), edge(to, rows, h));
                out.push(Rect {
                    x: x0,
                    y: y0,
                    w: x1 - x0,
                    h: y1 - y0,
                });
            }
        }
        out
    }

    /// What is drawn over a `w` × `h` window, bottom to top: tints first
    /// (opening only), then glyphs, each column in one of `colors`.
    pub(crate) fn quads(&self, w: i32, h: i32, colors: &[(f32, f32, f32)]) -> Vec<Quad> {
        let (cols, rows) = grid(w, h);
        let fallback = [(1.0, 1.0, 1.0)];
        let colors = if colors.is_empty() {
            &fallback[..]
        } else {
            colors
        };
        let (mut tints, mut glyphs) = (Vec::new(), Vec::new());
        for i in 0..cols {
            let (x0, x1) = (edge(i, cols, w), edge(i + 1, cols, w));
            let c = self.column(i, colors.len());
            let head = self.head(&c, rows);
            let (r, g, b) = colors[c.color];
            for d in 0..=c.trail {
                let row = head - d;
                if row < 0 {
                    break;
                }
                if row >= rows {
                    continue;
                }
                let (y0, y1) = (edge(row, rows, h), edge(row + 1, rows, h));
                let cell = Rect {
                    x: x0,
                    y: y0,
                    w: x1 - x0,
                    h: y1 - y0,
                };
                // How much of the trail is left behind this cell: 1 at the
                // head, towards 0 at its end.
                let left = 1.0 - d as f32 / (c.trail + 1) as f32;
                if self.showing && d > 0 {
                    tints.push(Quad {
                        rect: cell,
                        glyph: None,
                        color: premultiply((r, g, b), 0.45 * left),
                    });
                }
                // Gaps in the trail, so it reads as rain, not a bar.
                if d > 0 && hash(self.seed ^ hash((i * 7919 + row) as u32)).is_multiple_of(4) {
                    continue;
                }
                let (color, alpha) = match d {
                    // The head: much of the way to white.
                    0 => (mix((1.0, 1.0, 1.0), (r, g, b), 0.55), 1.0),
                    1 | 2 => ((r, g, b), 1.0),
                    _ => ((r, g, b), (left * 1.15).clamp(0.15, 1.0)),
                };
                let (gw, gh) = (GLYPH_W * GLYPH_SCALE, GLYPH_H * GLYPH_SCALE);
                if cell.w < gw || cell.h < gh {
                    continue;
                }
                glyphs.push(Quad {
                    rect: Rect {
                        x: cell.x + (cell.w - gw) / 2,
                        y: cell.y + (cell.h - gh) / 2,
                        w: gw,
                        h: gh,
                    },
                    glyph: Some(self.glyph(i, row)),
                    color: premultiply(color, alpha),
                });
            }
        }
        tints.extend(glyphs);
        tints
    }

    /// The glyph in column `i`, row `row`: fixed for the run, but one in
    /// `FLICKER_ONE_IN` changes every `FLICKER_MS`.
    fn glyph(&self, i: i32, row: i32) -> usize {
        let at = hash(self.seed ^ hash((i as u32) << 16 ^ row as u32));
        let tick = if at.is_multiple_of(FLICKER_ONE_IN) {
            self.elapsed_ms / FLICKER_MS
        } else {
            0
        };
        (hash(at ^ tick.wrapping_mul(0x9e37_79b9)) as usize) % GLYPHS.len()
    }
}

fn mix(a: (f32, f32, f32), b: (f32, f32, f32), t: f32) -> (f32, f32, f32) {
    (
        a.0 + (b.0 - a.0) * t,
        a.1 + (b.1 - a.1) * t,
        a.2 + (b.2 - a.2) * t,
    )
}

fn premultiply((r, g, b): (f32, f32, f32), a: f32) -> [f32; 4] {
    let c = |v: f32| v.clamp(0.0, 1.0) * a;
    [c(r), c(g), c(b), a]
}

/// The texture the glyphs are drawn from: its size, and its pixels (RGBA,
/// white, the glyph in the alpha).
pub(crate) fn atlas() -> (i32, i32, Vec<u8>) {
    let (w, h) = (ATLAS_STRIDE * (GLYPHS.len() as i32 + 1), GLYPH_H);
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let solid = [0b11111u8; 7];
    for (g, bitmap) in GLYPHS.iter().chain(std::iter::once(&solid)).enumerate() {
        for (y, bits) in bitmap.iter().enumerate() {
            for x in 0..GLYPH_W {
                if bits & (1 << (GLYPH_W - 1 - x)) != 0 {
                    let at = ((y as i32 * w + g as i32 * ATLAS_STRIDE + x) * 4) as usize;
                    pixels[at..at + 4].copy_from_slice(&[255, 255, 255, 255]);
                }
            }
        }
    }
    (w, h, pixels)
}

/// Where in the atlas `glyph` is (None: the solid cell), normalised: x, y,
/// width, height.
pub(crate) fn atlas_box(glyph: Option<usize>) -> (f32, f32, f32, f32) {
    let w = (ATLAS_STRIDE * (GLYPHS.len() as i32 + 1)) as f32;
    let g = glyph.unwrap_or(SOLID).min(SOLID) as i32;
    let x = (g * ATLAS_STRIDE) as f32;
    (x / w, 0.0, GLYPH_W as f32 / w, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rain(showing: bool, p: f32) -> Rain {
        Rain {
            showing,
            p,
            seed: 7,
            elapsed_ms: 0,
        }
    }

    fn area(rects: &[Rect]) -> i64 {
        rects.iter().map(|r| i64::from(r.w) * i64::from(r.h)).sum()
    }

    const GREEN: [(f32, f32, f32); 1] = [(0.0, 1.0, 0.0)];

    #[test]
    fn opening_starts_with_nothing_and_ends_with_the_whole_window() {
        let (w, h) = (800, 500);
        assert!(rain(true, 0.0).visible(w, h).is_empty());
        assert!(rain(true, 0.0).quads(w, h, &GREEN).is_empty());
        assert_eq!(area(&rain(true, 1.0).visible(w, h)), i64::from(w * h));
        assert!(
            rain(true, 1.0).quads(w, h, &GREEN).is_empty(),
            "no rain left"
        );
    }

    #[test]
    fn closing_is_the_other_way_round() {
        let (w, h) = (800, 500);
        assert_eq!(area(&rain(false, 0.0).visible(w, h)), i64::from(w * h));
        assert!(rain(false, 0.0).quads(w, h, &GREEN).is_empty());
        assert!(rain(false, 1.0).visible(w, h).is_empty());
        assert!(rain(false, 1.0).quads(w, h, &GREEN).is_empty());
    }

    #[test]
    fn mid_way_part_shows_and_glyphs_fall() {
        let (w, h) = (800, 500);
        for showing in [true, false] {
            let r = rain(showing, 0.5);
            let shown = area(&r.visible(w, h));
            assert!(shown > 0 && shown < i64::from(w * h), "{showing}: {shown}");
            assert!(r.quads(w, h, &GREEN).iter().any(|q| q.glyph.is_some()));
        }
    }

    #[test]
    fn opening_shows_the_top_first_and_closing_keeps_the_bottom_last() {
        let (w, h) = (800, 500);
        for r in rain(true, 0.5).visible(w, h) {
            assert_eq!(r.y, 0, "opening: {r:?}");
        }
        for r in rain(false, 0.5).visible(w, h) {
            assert_eq!(r.y + r.h, h, "closing: {r:?}");
        }
    }

    #[test]
    fn what_shows_only_grows_as_it_opens() {
        let (w, h) = (640, 480);
        let mut last = 0;
        for step in 0..=40 {
            let shown = area(&rain(true, step as f32 / 40.0).visible(w, h));
            assert!(shown >= last, "step {step}: {shown} < {last}");
            last = shown;
        }
    }

    #[test]
    fn everything_stays_inside_the_window() {
        let (w, h) = (643, 487);
        for step in 0..=20 {
            let r = rain(step % 2 == 0, step as f32 / 20.0);
            let boxes = r.visible(w, h).into_iter();
            for b in boxes.chain(r.quads(w, h, &GREEN).into_iter().map(|q| q.rect)) {
                assert!(
                    b.x >= 0 && b.y >= 0 && b.x + b.w <= w && b.y + b.h <= h,
                    "{b:?}"
                );
            }
        }
    }

    #[test]
    fn columns_fall_differently_but_the_same_rain_falls_the_same() {
        let a = rain(true, 0.4).visible(800, 500);
        assert_eq!(a, rain(true, 0.4).visible(800, 500));
        let heights: std::collections::HashSet<i32> = a.iter().map(|r| r.h).collect();
        assert!(
            heights.len() > 3,
            "the columns should be staggered: {heights:?}"
        );
        let other = Rain {
            seed: 8,
            ..rain(true, 0.4)
        };
        assert_ne!(a, other.visible(800, 500));
    }

    #[test]
    fn each_column_takes_one_of_the_colours() {
        let colors = [(1.0, 0.0, 0.0), (0.0, 0.0, 1.0)];
        let quads = rain(true, 0.5).quads(800, 500, &colors);
        let tints: std::collections::HashSet<[u32; 3]> = quads
            .iter()
            .filter(|q| q.glyph.is_none())
            .map(|q| [q.color[0], q.color[1], q.color[2]].map(|v| (v > 0.0) as u32))
            .collect();
        assert_eq!(tints.len(), 2, "both colours used: {tints:?}");
    }

    #[test]
    fn a_tiny_window_is_one_cell_and_still_works() {
        let r = rain(true, 1.0);
        assert_eq!(area(&r.visible(5, 5)), 25);
        assert!(r.quads(5, 5, &GREEN).is_empty());
    }

    #[test]
    fn the_atlas_holds_every_glyph_and_a_solid_cell() {
        let (w, h, pixels) = atlas();
        assert_eq!(pixels.len(), (w * h * 4) as usize);
        let (x, y, bw, bh) = atlas_box(None);
        let px = ((x * w as f32) as i32 + 2) * 4 + 3 * w * 4;
        assert_eq!(pixels[px as usize + 3], 255, "the solid cell is filled");
        assert_eq!((y, bh), (0.0, 1.0));
        assert!((bw * w as f32 - GLYPH_W as f32).abs() < 1e-4);
        // The gap after each glyph stays clear.
        for g in 0..GLYPHS.len() as i32 {
            let gap = (g * ATLAS_STRIDE + GLYPH_W) * 4 + 3;
            assert_eq!(pixels[gap as usize], 0, "gap after glyph {g}");
        }
    }

    #[test]
    fn the_curves_run_from_0_to_1() {
        for f in [ease_out_quad, ease_in_out_quad] {
            assert_eq!(f(0.0), 0.0);
            assert_eq!(f(1.0), 1.0);
            assert!(f(0.25) < f(0.5) && f(0.5) < f(0.75));
        }
        assert!(ease_out_quad(0.5) > 0.5, "opening is quick at first");
        assert!((ease_in_out_quad(0.5) - 0.5).abs() < 1e-9);
    }
}
