//! Character boxes: a row of small printed squares, one letter in each (an
//! IBAN, a postcode, a date), found on the page photo itself.
//!
//! Neither the model nor the text reader says where each square is, so they
//! are looked for in the pixels around a field's answer area: dark vertical
//! strokes about as tall as each other, pairs of them joined by a dark top and
//! bottom edge, at least `MIN_CELLS` alike in a row. A letter written before
//! the boxes ("CH" before an IBAN's) is read from the text reader's words, so
//! it is not written a second time.

use crate::api0::{Area, Field};
use crate::layout::Line;
use crate::photo::Page;
use image::GrayImage;

/// Fewer squares than this in a row are not taken for a comb.
const MIN_CELLS: usize = 4;

/// A field's character boxes, left to right, and what is printed before them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Comb {
    pub cells: Vec<Area>,
    /// Letters or digits printed just before the first box ("CH"), folded to
    /// upper case; "" when there are none, or no text was read.
    pub printed: String,
}

/// For each field, its character boxes if its answer area holds some.
pub fn combs(fields: &[Field], page: &Page) -> Vec<Option<Comb>> {
    let Ok(img) = image::load_from_memory(&page.jpeg) else {
        return vec![None; fields.len()];
    };
    let img = img.to_luma8();
    let mut out: Vec<Option<Comb>> = fields
        .iter()
        .map(|f| {
            if !f.choices.is_empty() {
                return None;
            }
            let cells = find(&img, f.area?);
            (!cells.is_empty()).then(|| Comb { printed: printed_before(&page.lines, &cells), cells })
        })
        .collect();
    // The band searched reaches the rows above and below: a row of boxes is
    // only the comb of the field it lines up with best.
    let middle = |a: &Area| a.y + a.h / 2.0;
    for i in 0..out.len() {
        let Some(first) = out[i].as_ref().and_then(|c| c.cells.first().copied()) else { continue };
        let off = |j: usize| fields[j].area.map_or(f32::MAX, |a| (middle(&a) - middle(&first)).abs());
        let best = (0..out.len())
            .filter(|&j| out[j].as_ref().and_then(|c| c.cells.first()) == Some(&first))
            .min_by(|&a, &b| off(a).total_cmp(&off(b)));
        if best != Some(i) {
            out[i] = None;
        }
    }
    out
}

/// The answer as one character per box: whitespace dropped, and what is
/// already printed before the boxes left off when the answer starts with it.
/// `None` when it does not fit, so it is written as plain text instead.
pub fn spread(comb: &Comb, answer: &str, read_text: bool) -> Option<Vec<String>> {
    let mut chars: Vec<char> = answer.chars().filter(|c| !c.is_whitespace()).collect();
    let printed: Vec<char> = comb.printed.chars().collect();
    let starts = !printed.is_empty()
        && chars.len() >= printed.len()
        && chars.iter().zip(&printed).all(|(a, p)| a.to_uppercase().eq(p.to_uppercase()));
    if starts {
        chars.drain(..printed.len());
    } else if !read_text && chars.len() > comb.cells.len() {
        // No text reader here, so what is printed before the boxes is
        // unknown: up to three leading letters too many are taken for it
        // (a country code before an IBAN's boxes).
        let extra = chars.len() - comb.cells.len();
        if extra <= 3 && chars[..extra].iter().all(|c| c.is_alphabetic()) {
            chars.drain(..extra);
        }
    }
    (!chars.is_empty() && chars.len() <= comb.cells.len()).then(|| chars.iter().map(|c| c.to_string()).collect())
}

/// The letters printed right before the first box, on its row.
fn printed_before(lines: &[Line], cells: &[Area]) -> String {
    let Some(first) = cells.first() else { return String::new() };
    let (top, bottom) = (first.y, first.y + first.h);
    lines
        .iter()
        .flat_map(|l| &l.words)
        .filter(|w| w.area.x < first.x && w.area.y < bottom && w.area.y + w.area.h > top)
        .filter(|w| first.x - (w.area.x + w.area.w) < 0.05)
        .max_by(|a, b| a.area.x.total_cmp(&b.area.x))
        .map(|w| w.text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_uppercase).collect::<String>())
        .filter(|t| (1..=4).contains(&t.chars().count()))
        .unwrap_or_default()
}

/// A vertical stroke: its middle column and its dark run's top and bottom.
#[derive(Clone, Copy, Debug)]
struct Stroke {
    x0: u32,
    x1: u32,
    top: u32,
    bottom: u32,
}

impl Stroke {
    fn mid(&self) -> f32 {
        (self.x0 + self.x1) as f32 / 2.0
    }
    fn height(&self) -> f32 {
        (self.bottom - self.top) as f32
    }
}

/// The character boxes in and around `area`, left to right; empty when there
/// is no row of them.
fn find(img: &GrayImage, area: Area) -> Vec<Area> {
    let (w, h) = (img.width() as f32, img.height() as f32);
    if w < 10.0 || h < 10.0 {
        return Vec::new();
    }
    // Boxes are drawn taller than the text beside them: search a band twice
    // the answer's height above and below its middle.
    let mid = (area.y + area.h / 2.0) * h;
    let half = (area.h * 2.0).max(0.025) * h;
    let x0 = ((area.x - 0.02).max(0.0) * w) as u32;
    let x1 = ((area.x + area.w + 0.02).min(1.0) * w) as u32;
    let y0 = (mid - half).max(0.0) as u32;
    let y1 = ((mid + half) as u32).min(img.height());
    if x1 <= x0 + 4 || y1 <= y0 + 4 {
        return Vec::new();
    }
    let dark = threshold(img, x0, x1, y0, y1);
    let is_dark = |x: u32, y: u32| img.get_pixel(x, y)[0] < dark;
    let min_run = ((area.h * h * 0.5) as u32).max(6);

    // Columns with a long dark run, merged into strokes. A thin line in a
    // photo is often split across two columns, so each is read with the next.
    let mut strokes: Vec<Stroke> = Vec::new();
    for x in x0..x1 {
        let Some((top, bottom)) = longest_run(y0, y1, |y| is_dark(x, y) || is_dark((x + 1).min(x1 - 1), y)) else { continue };
        if bottom - top < min_run {
            continue;
        }
        match strokes.last_mut() {
            // Columns side by side are one stroke, even when one of them is
            // only a sliver of the line.
            Some(s) if x <= s.x1 + 2 => {
                s.x1 = x;
                s.top = s.top.min(top);
                s.bottom = s.bottom.max(bottom);
            }
            _ => strokes.push(Stroke { x0: x, x1: x, top, bottom }),
        }
    }

    // Neighbouring strokes joined by a top and a bottom edge, empty inside.
    let mut cells: Vec<(Stroke, Stroke)> = Vec::new();
    for pair in strokes.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let ht = (a.height() + b.height()) / 2.0;
        let gap = b.mid() - a.mid();
        let level = (a.top.abs_diff(b.top) as f32) < ht * 0.25 && (a.bottom.abs_diff(b.bottom) as f32) < ht * 0.25;
        if !level || gap < ht * 0.5 || gap > ht * 1.6 || b.x0 <= a.x1 + 2 {
            continue;
        }
        let (ix0, ix1) = (a.x1 + 1, b.x0);
        let top = a.top.min(b.top);
        let bottom = a.bottom.max(b.bottom);
        let edge = |y: u32| (y.saturating_sub(2)..=(y + 2).min(img.height() - 1)).any(|yy| covered(ix0, ix1, |x| is_dark(x, yy)) >= 0.7);
        let inside = (top + 3..bottom.saturating_sub(3)).map(|y| covered(ix0 + 1, ix1.saturating_sub(1), |x| is_dark(x, y))).fold(0.0, f32::max);
            if edge(top) && edge(bottom) && inside < 0.5 {
            cells.push((a, b));
        }
    }

    // Only the boxes alike in size and level with most of the others.
    if cells.len() < MIN_CELLS {
        return Vec::new();
    }
    let mut heights: Vec<f32> = cells.iter().map(|(a, b)| (a.height() + b.height()) / 2.0).collect();
    heights.sort_by(f32::total_cmp);
    let typical = heights[heights.len() / 2];
    let mut tops: Vec<u32> = cells.iter().map(|(a, b)| a.top.min(b.top)).collect();
    tops.sort_unstable();
    let level = tops[tops.len() / 2] as f32;
    let alike: Vec<Area> = cells
        .iter()
        .filter(|(a, b)| {
            let ht = (a.height() + b.height()) / 2.0;
            (ht - typical).abs() < typical * 0.25 && (a.top.min(b.top) as f32 - level).abs() < typical * 0.3
        })
        .map(|(a, b)| {
            let top = a.top.min(b.top) as f32;
            let bottom = a.bottom.max(b.bottom) as f32;
            Area { x: a.mid() / w, y: top / h, w: (b.mid() - a.mid()) / w, h: (bottom - top) / h }
        })
        .collect();
    if alike.len() < MIN_CELLS { Vec::new() } else { alike }
}

/// Darker than this is ink: well under the paper's usual brightness here.
fn threshold(img: &GrayImage, x0: u32, x1: u32, y0: u32, y1: u32) -> u8 {
    let mut values: Vec<u8> = (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))).map(|(x, y)| img.get_pixel(x, y)[0]).collect();
    values.sort_unstable();
    // Most of the band is paper: its brightness is the upper median.
    let paper = values[values.len() * 3 / 4] as f32;
    (paper * 0.65).min(160.0) as u8
}

/// The longest run of `dark` rows in `y0..y1`, breaks of up to three pixels
/// allowed (a faint line in a photo is not dark all along).
fn longest_run(y0: u32, y1: u32, dark: impl Fn(u32) -> bool) -> Option<(u32, u32)> {
    let mut best: Option<(u32, u32)> = None;
    let mut start: Option<u32> = None;
    let mut last_dark = 0;
    for y in y0..y1 {
        if dark(y) {
            if start.is_none() || y > last_dark + 4 {
                start = Some(y);
            }
            last_dark = y;
            let s = start.unwrap_or(y);
            if best.is_none_or(|(a, b)| y - s > b - a) {
                best = Some((s, y));
            }
        }
    }
    best
}

/// The share of `x0..x1` that is dark.
fn covered(x0: u32, x1: u32, dark: impl Fn(u32) -> bool) -> f32 {
    if x1 <= x0 {
        return 0.0;
    }
    (x0..x1).filter(|&x| dark(x)).count() as f32 / (x1 - x0) as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::Word;
    use image::Luma;

    const INK: Luma<u8> = Luma([60]);

    fn rect(img: &mut GrayImage, x: u32, y: u32, w: u32, h: u32) {
        for dx in 0..=w {
            for t in 0..2 {
                img.put_pixel(x + dx, y + t, INK);
                img.put_pixel(x + dx, y + h - t, INK);
            }
        }
        for dy in 0..=h {
            for t in 0..2 {
                img.put_pixel(x + t, y + dy, INK);
                img.put_pixel(x + w - t, y + dy, INK);
            }
        }
    }

    /// The IBAN row of a Swiss form: "CH", then boxes in groups of
    /// 2, 4, 4, 4, 4 and 1, touching within a group.
    fn iban_page() -> (GrayImage, Vec<Area>) {
        let mut img = GrayImage::from_pixel(1000, 400, Luma([225]));
        // "CH" as two letters' worth of strokes, no top or bottom edge.
        for x in [300, 318, 330, 348] {
            for y in 205..235 {
                img.put_pixel(x, y, INK);
                img.put_pixel(x + 1, y, INK);
            }
        }
        for y in 205..235 {
            for x in 330..348 {
                if y == 220 {
                    img.put_pixel(x, y, INK);
                }
            }
        }
        let mut x = 360;
        let mut drawn = Vec::new();
        for group in [2, 4, 4, 4, 4, 1] {
            for _ in 0..group {
                rect(&mut img, x, 200, 26, 34);
                drawn.push(Area { x: x as f32 / 1000.0, ..Default::default() });
                x += 26;
            }
            x += 14;
        }
        (img, drawn)
    }

    #[test]
    fn finds_every_box_of_an_iban_row_and_not_the_letters_before_it() {
        let (img, drawn) = iban_page();
        let area = Area { x: 0.29, y: 0.54, w: 0.65, h: 0.04 };
        let cells = find(&img, area);
        assert_eq!(cells.len(), 19);
        for (c, d) in cells.iter().zip(&drawn) {
            assert!((c.x - d.x).abs() < 0.003, "{c:?} vs {d:?}");
        }
        assert!(cells.windows(2).all(|p| p[0].x < p[1].x));
    }

    #[test]
    fn plain_text_and_a_drawn_line_are_no_comb() {
        let mut img = GrayImage::from_pixel(1000, 400, Luma([225]));
        for x in 300..900 {
            img.put_pixel(x, 230, INK);
        }
        for x in (300..600).step_by(9) {
            for y in 205..228 {
                img.put_pixel(x, y, INK);
            }
        }
        assert!(find(&img, Area { x: 0.29, y: 0.54, w: 0.65, h: 0.04 }).is_empty());
    }

    #[test]
    fn a_row_of_boxes_belongs_to_the_field_level_with_it() {
        let (img, _) = iban_page();
        let mut jpeg = Vec::new();
        image::DynamicImage::ImageLuma8(img).to_rgb8().write_to(&mut std::io::Cursor::new(&mut jpeg), image::ImageFormat::Png).unwrap();
        let page = Page { jpeg, width: 1000, height: 400, lines: Vec::new(), text_problem: None };
        let field = |y: f32| Field { label: "x".into(), area: Some(Area { x: 0.29, y, w: 0.65, h: 0.04 }), ..Default::default() };
        // The postcode's line just above the IBAN's: its band reaches the boxes.
        let out = combs(&[field(0.47), field(0.54)], &page);
        assert!(out[0].is_none(), "not the postcode's");
        assert_eq!(out[1].as_ref().map(|c| c.cells.len()), Some(19));
    }

    fn comb(n: usize, printed: &str) -> Comb {
        Comb { cells: vec![Area::default(); n], printed: printed.into() }
    }

    #[test]
    fn the_printed_country_code_is_not_written_again() {
        let c = comb(19, "CH");
        let out = spread(&c, "CH93 0076 2011 6238 5295 7", true).unwrap();
        assert_eq!(out.len(), 19);
        assert_eq!(out[..2], ["9".to_string(), "3".to_string()]);
        // Typed without the code, it fills the boxes as it is.
        assert_eq!(spread(&c, "9300762011623852957", true).unwrap().len(), 19);
        // Too long for the boxes: written as text instead.
        assert_eq!(spread(&c, "CH93 0076 2011 6238 5295 7777", true), None);
    }

    #[test]
    fn without_a_text_reader_leading_letters_too_many_are_taken_as_printed() {
        let out = spread(&comb(19, ""), "ch9300762011623852957", false).unwrap();
        assert_eq!(out[0], "9");
        assert_eq!(spread(&comb(19, ""), "ch9300762011623852957", true), None, "the reader saw nothing printed");
    }

    #[test]
    fn the_word_just_before_the_first_box_is_what_is_printed() {
        let word = |text: &str, x: f32, w: f32| Word { text: text.into(), area: Area { x, y: 0.51, w, h: 0.02 } };
        let lines = vec![Line { words: vec![word("IBAN**", 0.2, 0.08), word("CH", 0.33, 0.03)] }];
        let cells = vec![Area { x: 0.365, y: 0.5, w: 0.026, h: 0.04 }];
        assert_eq!(printed_before(&lines, &cells), "CH");
        assert_eq!(printed_before(&[], &cells), "");
    }
}

