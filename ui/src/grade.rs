//! Colour grading as one 3D table. The preview and the export read the same
//! numbers, so a finished video looks like the page did.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Steps for each of red, green and blue.
pub const GRID: usize = 33;

/// Everything runs from -100 to 100 and does nothing at zero.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Grade {
    pub exposure: f32,
    pub contrast: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub warmth: f32,
    pub tint: f32,
    pub vibrance: f32,
    pub saturation: f32,
    /// Shadows, midtones and highlights: a push towards a colour inside a
    /// round wheel, then brightness.
    pub wheels: [[f32; 3]; 3],
    /// A .cube file and how much of it to use, in percent.
    pub file: Option<PathBuf>,
    pub amount: f32,
}
pub const WHEELS: [&str; 3] = ["Shadows", "Midtones", "Highlights"];
pub type Field = fn(&mut Grade) -> &mut f32;
pub const SLIDERS: [(&str, Field); 8] = [
    ("Exposure", |g| &mut g.exposure),
    ("Contrast", |g| &mut g.contrast),
    ("Highlights", |g| &mut g.highlights),
    ("Shadows", |g| &mut g.shadows),
    ("Warmth", |g| &mut g.warmth),
    ("Tint", |g| &mut g.tint),
    ("Vibrance", |g| &mut g.vibrance),
    ("Saturation", |g| &mut g.saturation),
];
pub const STYLES: [&str; 8] = [
    "Original", "Vivid", "Clear", "Cinema", "Warm", "Night", "Faded", "Mono",
];
pub fn style(name: &str) -> Grade {
    let base = Grade {
        amount: 100.,
        ..Grade::default()
    };
    match name {
        "Vivid" => Grade {
            contrast: 18.,
            vibrance: 45.,
            saturation: 8.,
            shadows: 8.,
            ..base
        },
        // Lifts dark corners, for games where seeing comes first.
        "Clear" => Grade {
            exposure: 8.,
            shadows: 55.,
            highlights: -25.,
            contrast: 10.,
            vibrance: 18.,
            ..base
        },
        // Teal shadows and warm light.
        "Cinema" => Grade {
            contrast: 24.,
            saturation: -8.,
            highlights: -12.,
            wheels: [[-0.32, -0.14, -4.], [0., 0., 0.], [0.26, 0.12, 0.]],
            ..base
        },
        "Warm" => Grade {
            warmth: 32.,
            contrast: 10.,
            vibrance: 14.,
            highlights: -8.,
            ..base
        },
        "Night" => Grade {
            exposure: -10.,
            contrast: 22.,
            warmth: -24.,
            saturation: -14.,
            wheels: [[-0.1, -0.24, 0.], [0., 0., 0.], [0., 0., 6.]],
            ..base
        },
        "Faded" => Grade {
            contrast: -22.,
            saturation: -22.,
            warmth: 8.,
            wheels: [[0.05, -0.1, 26.], [0., 0., 0.], [0.06, 0.05, -10.]],
            ..base
        },
        "Mono" => Grade {
            saturation: -100.,
            contrast: 26.,
            ..base
        },
        _ => base,
    }
}
fn luma([r, g, b]: [f32; 3]) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}
/// The colour a place on a wheel stands for, with no change in brightness.
/// Red is at the right and yellow a little above it, like a vectorscope.
pub fn push(x: f32, y: f32) -> [f32; 3] {
    let size = x.hypot(y).min(1.);
    if size < 0.001 {
        return [0.; 3];
    }
    let angle = y.atan2(x);
    let third = std::f32::consts::TAU / 3.;
    let rgb = [0., third, -third].map(|t| (angle - t).cos() * size);
    let l = luma(rgb);
    rgb.map(|v| v - l)
}

/// Loaded .cube tables, by path.
#[derive(Clone)]
pub struct Cube {
    size: usize,
    low: [f32; 3],
    high: [f32; 3],
    values: Vec<[f32; 3]>,
}
impl Cube {
    pub fn load(path: &Path) -> Option<Self> {
        if path.metadata().ok()?.len() > 64 << 20 {
            return None;
        }
        Self::parse(&std::fs::read_to_string(path).ok()?)
    }
    fn parse(text: &str) -> Option<Self> {
        let (mut size, mut low, mut high) = (0, [0.; 3], [1.; 3]);
        let mut values = vec![];
        for line in text.lines().map(str::trim) {
            let mut words = line.split_whitespace();
            let first = words.next().unwrap_or("#");
            let three = |mut words: std::str::SplitWhitespace| -> Option<[f32; 3]> {
                let mut next = || words.next()?.parse::<f32>().ok().filter(|v| v.is_finite());
                Some([next()?, next()?, next()?])
            };
            match first {
                "LUT_3D_SIZE" => size = words.next()?.parse().ok()?,
                "DOMAIN_MIN" => low = three(words)?,
                "DOMAIN_MAX" => high = three(words)?,
                "LUT_1D_SIZE" => return None,
                _ if first.starts_with(|c: char| c.is_ascii_digit() || "-+.".contains(c)) => {
                    values.push(three(line.split_whitespace())?);
                }
                _ => {}
            }
        }
        let fits = (2..=129).contains(&size)
            && values.len() == size * size * size
            && (0..3).all(|i| high[i] > low[i]);
        fits.then_some(Self {
            size,
            low,
            high,
            values,
        })
    }
    fn sample(&self, c: [f32; 3]) -> [f32; 3] {
        let last = (self.size - 1) as f32;
        let at: [f32; 3] = std::array::from_fn(|i| {
            ((c[i] - self.low[i]) / (self.high[i] - self.low[i])).clamp(0., 1.) * last
        });
        let mut out = [0.; 3];
        for corner in 0..8 {
            let (mut index, mut weight, mut stride) = (0, 1., 1);
            for (i, &v) in at.iter().enumerate() {
                let base = (v as usize).min(self.size - 2);
                let part = v - base as f32;
                let up = corner >> i & 1;
                index += (base + up) * stride;
                weight *= if up == 1 { part } else { 1. - part };
                stride *= self.size;
            }
            for (o, v) in out.iter_mut().zip(self.values[index]) {
                *o += v * weight;
            }
        }
        out
    }
}

impl Grade {
    pub fn fits(&self) -> bool {
        let mut copy = self.clone();
        SLIDERS.iter().all(|(_, f)| f(&mut copy).abs() <= 100.)
            && self
                .wheels
                .iter()
                .all(|w| w[0].hypot(w[1]) <= 1.001 && w[2].abs() <= 100.)
            && (0.0..=100.).contains(&self.amount)
    }
    /// Whether it leaves every colour alone.
    pub fn plain(&self) -> bool {
        let mut copy = self.clone();
        SLIDERS.iter().all(|(_, f)| *f(&mut copy) == 0.)
            && self.wheels == [[0.; 3]; 3]
            && (self.file.is_none() || self.amount == 0.)
    }
    pub fn apply(&self, c: [f32; 3], cube: Option<&Cube>) -> [f32; 3] {
        let p = |v: f32| v / 100.;
        // Exposure and white balance act on light, not on code values.
        let gain = (p(self.exposure) * 1.6).exp2();
        let (w, t) = (p(self.warmth) * 0.28, p(self.tint) * 0.16);
        let mut balance = [(w + t * 0.5).exp(), (-t).exp(), (-w + t * 0.5).exp()];
        let l = luma(balance);
        balance = balance.map(|v| v / l);
        let mut c: [f32; 3] =
            std::array::from_fn(|i| (c[i].max(0.).powf(2.2) * gain * balance[i]).powf(1. / 2.2));
        // Roll bright parts off instead of cutting them.
        let most = (gain * balance.iter().fold(0_f32, |a, b| a.max(*b))).powf(1. / 2.2);
        if most > 1.001 {
            let knee = 0.72;
            c = c.map(|v| {
                if v <= knee {
                    return v;
                }
                // Starts with the same slope and ends at one.
                let (x, room) = ((v - knee) / (most - knee), 1. - knee);
                let k = (most - knee) / room;
                knee + room * (x * k) / (1. + x * (k - 1.))
            });
        }
        let l = luma(c).clamp(0., 1.);
        let dark = l * (1. - l) * (1. - l) * 4.;
        let bright = l * l * (1. - l) * 4.;
        let lift =
            1. + (p(self.shadows) * dark * 0.42 + p(self.highlights) * bright * 0.42) / l.max(0.02);
        c = c.map(|v| v * lift);
        let contrast = p(self.contrast);
        c = c.map(|v| {
            let v = v.clamp(0., 1.);
            if contrast >= 0. {
                // An S around the level where games keep their midtones.
                let curve = if v < 0.42 {
                    0.42 * (v / 0.42).powf(1.9)
                } else {
                    1. - 0.58 * ((1. - v) / 0.58).powf(1.9)
                };
                v + (curve - v) * contrast
            } else {
                v + (0.42 - v) * -contrast * 0.6
            }
        });
        for (i, wheel) in self.wheels.iter().enumerate() {
            if *wheel == [0.; 3] {
                continue;
            }
            let color = push(wheel[0], wheel[1]);
            let level = p(wheel[2]);
            c = std::array::from_fn(|k| {
                let v = c[k].clamp(0., 1.);
                let by = color[k] * 0.32 + level * 0.3;
                match i {
                    0 => v + by * (1. - v) * (1. - v),
                    1 => v.powf((-by * 1.6).exp()),
                    _ => v * (1. + by * v),
                }
            });
        }
        let l = luma(c);
        let spread =
            c.iter().fold(0_f32, |a, b| a.max(*b)) - c.iter().fold(1_f32, |a, b| a.min(*b));
        let rich =
            (1. + p(self.saturation) + p(self.vibrance) * (1. - spread.clamp(0., 1.))).max(0.);
        c = c.map(|v| (l + (v - l) * rich).clamp(0., 1.));
        if let Some(cube) = cube {
            let to = cube.sample(c);
            let share = p(self.amount);
            c = std::array::from_fn(|i| (c[i] + (to[i] - c[i]) * share).clamp(0., 1.));
        }
        c
    }
    /// The whole table with red changing fastest.
    pub fn table(&self, cube: Option<&Cube>) -> Vec<[f32; 3]> {
        let at = |i: usize| i as f32 / (GRID - 1) as f32;
        let mut out = Vec::with_capacity(GRID * GRID * GRID);
        for b in 0..GRID {
            for g in 0..GRID {
                for r in 0..GRID {
                    out.push(self.apply([at(r), at(g), at(b)], cube));
                }
            }
        }
        out
    }
}

/// The table on the graphics card, made again only after a change.
#[derive(Default)]
pub struct Shown {
    grade: Grade,
    cube: Option<(PathBuf, Option<Cube>)>,
    /// Counts changes, so the picture knows when to draw again.
    pub version: u64,
    pub table: Option<Vec<[f32; 3]>>,
}
impl Shown {
    pub fn set(&mut self, grade: &Grade) {
        if *grade == self.grade {
            return;
        }
        self.grade = grade.clone();
        self.version += 1;
        if let Some(path) = &grade.file
            && self.cube.as_ref().is_none_or(|(p, _)| p != path)
        {
            self.cube = Some((path.clone(), Cube::load(path)));
        }
        let cube = grade
            .file
            .as_ref()
            .and_then(|_| self.cube.as_ref()?.1.as_ref());
        self.table = (!grade.plain()).then(|| grade.table(cube));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn near(a: [f32; 3], b: [f32; 3], by: f32) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() <= by)
    }
    /// Difference of two colours as people see it (CIEDE2000). One is about
    /// the least that can be told apart side by side.
    fn seen(a: [f32; 3], b: [f32; 3]) -> f64 {
        let lab = |c: [f32; 3]| {
            let c = c.map(|v| f64::from(v.clamp(0., 1.)).powf(2.2));
            let xyz = [
                (0.4124 * c[0] + 0.3576 * c[1] + 0.1805 * c[2]) / 0.95047,
                0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2],
                (0.0193 * c[0] + 0.1192 * c[1] + 0.9505 * c[2]) / 1.08883,
            ];
            let f = xyz.map(|t| match t > 0.008856 {
                true => t.cbrt(),
                false => 7.787 * t + 16. / 116.,
            });
            [
                116. * f[1] - 16.,
                500. * (f[0] - f[1]),
                200. * (f[1] - f[2]),
            ]
        };
        let ([l1, a1, b1], [l2, a2, b2]) = (lab(a), lab(b));
        let mean = (a1.hypot(b1) + a2.hypot(b2)) / 2.;
        let g = 0.5 * (1. - (mean.powi(7) / (mean.powi(7) + 25_f64.powi(7))).sqrt());
        let (a1, a2) = (a1 * (1. + g), a2 * (1. + g));
        let (c1, c2) = (a1.hypot(b1), a2.hypot(b2));
        let hue = |a: f64, b: f64| b.atan2(a).to_degrees().rem_euclid(360.);
        let (h1, h2) = (hue(a1, b1), hue(a2, b2));
        let mut turn = h2 - h1;
        if turn.abs() > 180. {
            turn -= 360. * turn.signum();
        }
        if c1 * c2 == 0. {
            turn = 0.;
        }
        let (dl, dc) = (l2 - l1, c2 - c1);
        let dh = 2. * (c1 * c2).sqrt() * (turn / 2.).to_radians().sin();
        let (l, c) = ((l1 + l2) / 2., (c1 + c2) / 2.);
        let h = match (h1 - h2).abs() > 180. {
            true => (h1 + h2 + 360.) / 2.,
            false => (h1 + h2) / 2.,
        };
        let cos = |d: f64| d.to_radians().cos();
        let t = 1. - 0.17 * cos(h - 30.) + 0.24 * cos(2. * h) + 0.32 * cos(3. * h + 6.)
            - 0.2 * cos(4. * h - 63.);
        let sl = 1. + 0.015 * (l - 50.).powi(2) / (20. + (l - 50.).powi(2)).sqrt();
        let (sc, sh) = (1. + 0.045 * c, 1. + 0.015 * c * t);
        let rt = -2.
            * (c.powi(7) / (c.powi(7) + 25_f64.powi(7))).sqrt()
            * (60. * (-((h - 275.) / 25.).powi(2)).exp())
                .to_radians()
                .sin();
        let (l, c, h) = (dl / sl, dc / sc, dh / sh);
        (l * l + c * c + h * h + rt * c * h).max(0.).sqrt()
    }
    #[test]
    fn the_table_is_as_good_as_the_real_thing() {
        assert!(seen([0.5; 3], [0.5; 3]) == 0. && seen([1.; 3], [0.; 3]) > 99.);
        let mut all: Vec<(String, Grade)> =
            STYLES.iter().map(|n| ((*n).into(), style(n))).collect();
        for (name, f) in SLIDERS {
            for value in [-60., 60.] {
                let mut g = Grade::default();
                *f(&mut g) = value;
                all.push((format!("{name} {value}"), g));
            }
        }
        for (name, g) in &all {
            let table = g.table(None);
            let cube = Cube {
                size: GRID,
                low: [0.; 3],
                high: [1.; 3],
                values: table,
            };
            let (mut sum, mut most, mut count, mut dice) = (0., 0_f64, 0., 1_u32);
            let mut worst = [0.; 3];
            for _ in 0..4000 {
                let c = [0; 3].map(|_| {
                    dice = dice.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (dice >> 16) as f32 / 65535.
                });
                let d = seen(cube.sample(c), g.apply(c, None));
                if d > most {
                    (most, worst) = (d, c);
                }
                sum += d;
                count += 1.;
            }
            assert!(
                sum / count < 0.1 && most < 1.6,
                "{name}: {most} at {worst:?}"
            );
        }
    }
    #[test]
    fn a_plain_grade_changes_nothing() {
        let g = style("Original");
        assert!(g.plain() && g.fits());
        for c in [[0.; 3], [1.; 3], [0.2, 0.5, 0.9]] {
            assert!(near(g.apply(c, None), c, 1e-4));
        }
    }
    #[test]
    fn every_style_is_valid_and_keeps_order() {
        for name in STYLES {
            let g = style(name);
            assert!(g.fits(), "{name}");
            let mut last = -1.;
            // Brighter greys never come out darker, which would show as bands.
            for i in 0..=64 {
                let l = luma(g.apply([i as f32 / 64.; 3], None));
                assert!(
                    l >= last - 1e-4 && (0.0..=1.0001).contains(&l),
                    "{name} {i}"
                );
                last = l;
            }
        }
    }
    #[test]
    fn extreme_settings_stay_in_range() {
        for sign in [-100., 100.] {
            let mut g = Grade::default();
            for (_, f) in SLIDERS {
                *f(&mut g) = sign;
            }
            g.wheels = [[0.7, 0.7, sign], [-0.7, 0.7, sign], [1., 0., sign]];
            assert!(
                g.table(None)
                    .iter()
                    .flatten()
                    .all(|v| (0.0..=1.).contains(v))
            );
        }
    }
    #[test]
    fn controls_do_what_they_say() {
        let grey = [0.4; 3];
        let warm = Grade {
            warmth: 50.,
            ..Default::default()
        }
        .apply(grey, None);
        assert!(warm[0] > warm[2] + 0.05);
        let red = Grade {
            wheels: [[0.; 3], [0.6, 0., 0.], [0.; 3]],
            ..Default::default()
        };
        let c = red.apply(grey, None);
        assert!(c[0] > c[1] + 0.03 && c[0] > c[2] + 0.03);
        let mono = style("Mono").apply([0.8, 0.3, 0.1], None);
        assert!((mono[0] - mono[2]).abs() < 1e-3);
        let up = Grade {
            shadows: 60.,
            ..Default::default()
        };
        assert!(up.apply([0.15; 3], None)[0] > 0.17);
        assert!(near(up.apply([0.95; 3], None), [0.95; 3], 0.02));
    }
    #[test]
    fn cube_files_load_and_mix() {
        // Red fastest. This one swaps red and blue.
        let mut text = String::from("TITLE \"x\"\n# note\nLUT_3D_SIZE 2\n");
        for b in 0..2 {
            for g in 0..2 {
                for r in 0..2 {
                    text += &format!("{b} {g} {r}\n");
                }
            }
        }
        let cube = Cube::parse(&text).unwrap();
        assert!(near(cube.sample([0.1, 0.5, 0.8]), [0.8, 0.5, 0.1], 1e-5));
        let g = Grade {
            file: Some("x.cube".into()),
            amount: 50.,
            ..Default::default()
        };
        assert!(near(g.apply([0., 0.5, 1.], Some(&cube)), [0.5; 3], 1e-3));
        assert!(Cube::parse("LUT_3D_SIZE 2\n0 0 0\n").is_none());
        assert!(Cube::parse("LUT_3D_SIZE 99999999\n").is_none());
    }
}
