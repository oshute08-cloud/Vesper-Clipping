//! Words and pictures over a finished video. The preview and the export draw
//! them with the same code, so both look alike.
use ab_glyph::{Font, FontVec, PxScale, ScaleFont};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const MOST: usize = 24;
/// Names shown to the user and their files, which Windows always has.
pub const FONTS: [(&str, &str); 6] = [
    ("Clean", "seguisb.ttf"),
    ("Heavy", "ariblk.ttf"),
    ("Impact", "impact.ttf"),
    ("Comic", "comicbd.ttf"),
    ("Code", "consolab.ttf"),
    ("Script", "segoescb.ttf"),
];
pub const COLORS: [[u8; 3]; 8] = [
    [255, 255, 255],
    [255, 224, 64],
    [255, 84, 72],
    [255, 122, 200],
    [92, 214, 255],
    [104, 236, 132],
    [255, 156, 56],
    [16, 16, 18],
];
pub const STYLES: [&str; 4] = ["Outline", "Box", "Shadow", "Plain"];
pub const MOTIONS: [&str; 4] = ["Cut", "Fade", "Rise", "Pop"];
/// Seconds of movement at each end.
pub const MOVE: f64 = 0.25;
/// How far a rising layer travels, as a part of the frame's height.
pub const RISE: f64 = 0.05;
/// A popping layer springs to its size in this time. The curve is also written
/// as a filter in work/look.rs.
pub const POP: f64 = 0.45;
pub const SPRING: (f64, f64) = (14., 20.);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layer {
    pub text: String,
    /// A picture instead of words.
    pub file: Option<PathBuf>,
    pub font: usize,
    pub color: usize,
    pub style: usize,
    /// Letter size in percent of the shorter side, or a picture's width in
    /// percent of the frame's.
    pub size: f32,
    /// The middle, in percent of the frame.
    pub x: f32,
    pub y: f32,
    /// Shown over these source frames.
    pub from: i64,
    pub to: i64,
    pub motion: usize,
    pub opacity: u32,
}
impl Default for Layer {
    fn default() -> Self {
        Self {
            text: String::new(),
            file: None,
            font: 0,
            color: 0,
            style: 0,
            size: 5.2,
            x: 50.,
            y: 86.,
            from: 0,
            to: i64::MAX,
            motion: 0,
            opacity: 100,
        }
    }
}
/// Straight RGBA pixels.
pub struct Drawing {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
}
impl Layer {
    pub fn fits(&self) -> bool {
        self.text.chars().count() <= 200
            && self.file.as_ref().is_none_or(|f| f.is_absolute())
            && self.font < FONTS.len()
            && self.color < COLORS.len()
            && self.style < STYLES.len()
            && self.motion < MOTIONS.len()
            && (1.0..=100.).contains(&self.size)
            && (0.0..=100.).contains(&self.x)
            && (0.0..=100.).contains(&self.y)
            && 0 <= self.from
            && self.from < self.to
            && self.opacity <= 100
    }
    pub fn name(&self) -> String {
        match &self.file {
            Some(file) => file
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into(),
            None => self.text.split_whitespace().collect::<Vec<_>>().join(" "),
        }
    }
    /// What decides its pixels, for keeping a finished drawing.
    pub fn face(&self) -> Self {
        Self {
            x: 0.,
            y: 0.,
            from: 0,
            to: 1,
            motion: 0,
            opacity: 0,
            ..self.clone()
        }
    }
    /// How visible it is, how far below its place in frame heights and how
    /// large, some seconds after it came in and before it goes.
    pub fn pose(&self, since: f64, left: f64) -> (f32, f32, f32) {
        if self.motion == 0 {
            return (1., 0., 1.);
        }
        let part = |t: f64| (t / MOVE).clamp(0., 1.);
        let below = if self.motion == 2 {
            (1. - part(since)).powi(3) * RISE
        } else {
            0.
        };
        if self.motion == 3 {
            let t = since.clamp(0., POP);
            let size = 1. - (-SPRING.0 * t).exp() * (SPRING.1 * t).cos();
            return (part(left) as f32, 0., size.max(0.02) as f32);
        }
        (part(since).min(part(left)) as f32, below as f32, 1.)
    }
    /// Draw it for a frame of this size. None when there is nothing to see.
    pub fn draw(&self, width: f32, height: f32) -> Option<Drawing> {
        match &self.file {
            Some(file) => self.picture(file, width, height),
            None => self.words(width, height),
        }
    }
    fn picture(&self, file: &std::path::Path, width: f32, height: f32) -> Option<Drawing> {
        let mut reader = image::ImageReader::open(file)
            .ok()?
            .with_guessed_format()
            .ok()?;
        let mut limits = image::Limits::default();
        limits.max_alloc = Some(256 << 20);
        limits.max_image_width = Some(16384);
        limits.max_image_height = Some(16384);
        reader.limits(limits);
        let picture = reader.decode().ok()?;
        let (w, h) = (picture.width() as f32, picture.height() as f32);
        let scale = (width * self.size / 100. / w).min(height / h);
        let size = [w, h].map(|v| ((v * scale).round() as u32).max(2));
        let filter = image::imageops::FilterType::CatmullRom;
        let small = picture.resize_exact(size[0], size[1], filter).into_rgba8();
        Some(Drawing {
            width: size[0] as usize,
            height: size[1] as usize,
            pixels: small.into_raw(),
        })
    }
    fn words(&self, width: f32, height: f32) -> Option<Drawing> {
        let folder = std::env::var_os("WINDIR").map_or("C:/Windows".into(), PathBuf::from);
        let load = |name: &str| {
            FontVec::try_from_vec(std::fs::read(folder.join("Fonts").join(name)).ok()?).ok()
        };
        // The second font has symbols which the chosen one may lack.
        let fonts: Vec<FontVec> = [FONTS[self.font].1, "seguisym.ttf"]
            .into_iter()
            .filter_map(load)
            .collect();
        let main = fonts.first()?;
        let size = self.size / 100. * width.min(height);
        let scale = |font: &FontVec| {
            // Letters of this many pixels, whatever the font's own units.
            let units = font.units_per_em().unwrap_or(1000.);
            PxScale::from(size * font.height_unscaled() / units)
        };
        let pick = |c: char| {
            let font = fonts.iter().find(|f| f.glyph_id(c).0 != 0)?;
            Some((font, font.glyph_id(c)))
        };
        let measure = |text: &str| -> f32 {
            text.chars()
                .filter_map(pick)
                .map(|(font, id)| font.as_scaled(scale(font)).h_advance(id))
                .sum()
        };
        let lines = wrapped(self.text.trim(), width * 0.86, measure);
        let widest = lines.iter().map(|l| measure(l)).fold(0., f32::max);
        if widest <= 0. {
            return None;
        }
        let shape = main.as_scaled(scale(main));
        let line = shape.height() * 1.02;
        let edge = (size * 0.07).max(1.);
        let pad = match self.style {
            1 => size * 0.34,
            2 => size * 0.2,
            _ => edge,
        }
        .ceil()
            + 1.;
        let w = (widest + pad * 2.).ceil() as usize;
        let h = (line * lines.len() as f32 + pad * 2.).ceil() as usize;
        let mut ink = vec![0_f32; w * h];
        for (i, text) in lines.iter().enumerate() {
            let mut x = (w as f32 - measure(text)) * 0.5;
            let base = pad + line * i as f32 + shape.ascent();
            let mut last = None;
            for (font, id) in text.chars().filter_map(pick) {
                let sized = font.as_scaled(scale(font));
                if let Some(last) = last.filter(|_| std::ptr::eq(font, main)) {
                    x += sized.kern(last, id);
                }
                last = Some(id);
                let glyph = id.with_scale_and_position(scale(font), ab_glyph::point(x, base));
                x += sized.h_advance(id);
                let Some(outline) = font.outline_glyph(glyph) else {
                    continue;
                };
                let place = outline.px_bounds().min;
                outline.draw(|gx, gy, cover| {
                    let (px, py) = (place.x as i32 + gx as i32, place.y as i32 + gy as i32);
                    if (0..w as i32).contains(&px) && (0..h as i32).contains(&py) {
                        let at = &mut ink[py as usize * w + px as usize];
                        *at = at.max(cover.min(1.));
                    }
                });
            }
        }
        let under = match self.style {
            0 => grown(&ink, w, h, edge),
            1 => rounded(w, h, size * 0.3, 0.72),
            2 => shadow(&ink, w, h, size),
            _ => vec![0.; w * h],
        };
        let color = COLORS[self.color].map(f32::from);
        // Black letters need a light edge.
        let back = if self.color == 7 && self.style < 2 {
            250.
        } else {
            0.
        };
        let pixels = ink.iter().zip(&under).flat_map(|(&top, &low)| {
            let alpha = top + low * (1. - top);
            let mix = |c: f32| {
                if alpha > 0. {
                    ((c * top + back * low * (1. - top)) / alpha).round() as u8
                } else {
                    0
                }
            };
            [
                mix(color[0]),
                mix(color[1]),
                mix(color[2]),
                (alpha * 255.).round() as u8,
            ]
        });
        Some(Drawing {
            width: w,
            height: h,
            pixels: pixels.collect(),
        })
    }
}
/// Break words into lines which fit. A new line in the text stays one.
fn wrapped(text: &str, room: f32, measure: impl Fn(&str) -> f32) -> Vec<String> {
    let mut lines: Vec<String> = vec![];
    for part in text.lines() {
        let mut line = String::new();
        for word in part.split_whitespace() {
            let longer = if line.is_empty() {
                word.to_owned()
            } else {
                format!("{line} {word}")
            };
            if !line.is_empty() && measure(&longer) > room {
                lines.push(std::mem::replace(&mut line, word.to_owned()));
            } else {
                line = longer;
            }
        }
        lines.push(line);
    }
    lines
}
/// The letters made thicker by a radius.
fn grown(ink: &[f32], w: usize, h: usize, radius: f32) -> Vec<f32> {
    let mut offsets = vec![(0, 0)];
    for (ring, count) in [(1., 24), (0.5, 12)] {
        for i in 0..count {
            let turn = i as f32 / count as f32 * std::f32::consts::TAU;
            let at = (
                (turn.cos() * radius * ring).round() as isize,
                (turn.sin() * radius * ring).round() as isize,
            );
            if !offsets.contains(&at) {
                offsets.push(at);
            }
        }
    }
    let mut out = vec![0_f32; ink.len()];
    for (dx, dy) in offsets {
        for y in 0..h as isize {
            let from = y - dy;
            if !(0..h as isize).contains(&from) {
                continue;
            }
            let start = dx.max(0) as usize;
            let end = (w as isize + dx.min(0)) as usize;
            let to = &mut out[y as usize * w + start..y as usize * w + end];
            let source = (from * w as isize + start as isize - dx) as usize;
            for (a, b) in to.iter_mut().zip(&ink[source..]) {
                *a = a.max(*b);
            }
        }
    }
    out.iter_mut().for_each(|v| *v *= 0.85);
    out
}
/// A soft copy slightly below the letters.
fn shadow(ink: &[f32], w: usize, h: usize, size: f32) -> Vec<f32> {
    let (drop, radius) = ((size * 0.05) as usize, (size * 0.05).max(1.) as usize);
    let mut now = vec![0.; ink.len()];
    now[drop * w..].copy_from_slice(&ink[..(h - drop) * w]);
    // Three box blurs come close to a soft round one.
    for _ in 0..3 {
        now = boxed(&now, w, h, radius, 1, w);
        now = boxed(&now, h, w, radius, w, 1);
    }
    now.iter_mut().for_each(|v| *v = (*v * 1.5).min(0.85));
    now
}
/// Average along rows of `n` values, `step` apart.
fn boxed(from: &[f32], n: usize, rows: usize, radius: usize, step: usize, next: usize) -> Vec<f32> {
    let mut out = vec![0.; from.len()];
    let part = 1. / (radius * 2 + 1) as f32;
    for row in 0..rows {
        let at = |i: usize| from[row * next + i * step];
        let mut sum: f32 = (0..radius.min(n)).map(at).sum();
        for i in 0..n {
            if i + radius < n {
                sum += at(i + radius);
            }
            if i > radius {
                sum -= at(i - radius - 1);
            }
            out[row * next + i * step] = sum * part;
        }
    }
    out
}
fn rounded(w: usize, h: usize, radius: f32, alpha: f32) -> Vec<f32> {
    let (cx, cy) = (w as f32 * 0.5, h as f32 * 0.5);
    let radius = radius.min(cx).min(cy);
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let dx = ((x as f32 + 0.5 - cx).abs() - (cx - radius)).max(0.);
            let dy = ((y as f32 + 0.5 - cy).abs() - (cy - radius)).max(0.);
            out.push((radius - dx.hypot(dy) + 0.5).clamp(0., 1.) * alpha);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lines_break_between_words() {
        let measure = |s: &str| s.chars().count() as f32;
        assert_eq!(wrapped("one two three", 7., measure), ["one two", "three"]);
        assert_eq!(wrapped("extraordinary", 5., measure), ["extraordinary"]);
        assert_eq!(wrapped("a\nb c", 9., measure), ["a", "b c"]);
    }
    #[test]
    fn every_font_and_style_draws() {
        for font in 0..FONTS.len() {
            for style in 0..STYLES.len() {
                let layer = Layer {
                    text: "Clutch 1v4!".into(),
                    font,
                    style,
                    color: 1,
                    ..Layer::default()
                };
                let made = layer.draw(1080., 1920.).unwrap();
                assert_eq!(made.pixels.len(), made.width * made.height * 4);
                assert!(made.width < 1080 && (50..220).contains(&made.height));
                let solid = made.pixels.as_chunks::<4>().0.iter();
                let full = solid.filter(|p| p[3] > 250 && p[0] > 240).count();
                assert!(full > 1500, "{font} {style} {full}");
            }
        }
        assert!(Layer::default().draw(1080., 1920.).is_none());
    }
    #[test]
    fn layers_come_in_and_go() {
        let mut layer = Layer {
            motion: 2,
            ..Layer::default()
        };
        assert_eq!(layer.pose(0., 5.), (0., RISE as f32, 1.));
        assert_eq!(layer.pose(1., 5.), (1., 0., 1.));
        assert_eq!(layer.pose(1., 0.), (0., 0., 1.));
        layer.motion = 0;
        assert_eq!(layer.pose(0., 0.), (1., 0., 1.));
        // A pop starts small, goes past its size and settles.
        layer.motion = 3;
        let sizes: Vec<_> = (0..60)
            .map(|i| layer.pose(f64::from(i) / 60., 5.).2)
            .collect();
        let most = sizes.iter().fold(0_f32, |m, s| m.max(*s));
        assert!(sizes[0] < 0.03 && (1.05..1.25).contains(&most) && (sizes[59] - 1.).abs() < 0.01);
        assert!(layer.fits());
    }
}
