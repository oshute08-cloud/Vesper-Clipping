//! What was pressed while a clip was recorded, and the picture of it. The clip
//! itself stays clean: this lies in a small file beside the settings. Studio
//! draws it over the clip, and only an export makes it part of the picture.
use super::layers;
use ab_glyph::{Font, FontVec, PxScale, ScaleFont};
use serde::{Deserialize, Serialize};
use std::{
    io,
    path::{Path, PathBuf},
};

/// Which device was in use.
pub const NOTHING: u8 = 0;
pub const KEYS: u8 = 1;
pub const PAD: u8 = 2;

/// Everything held from this moment on. In a file: milliseconds, device, one
/// bit for each key or button, then triggers (0 to 100) and sticks (-100 to
/// 100): left trigger, right trigger, left x and y, right x and y.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(from = "Row", into = "Row")]
pub struct Step {
    pub at: i64,
    pub who: u8,
    pub held: u32,
    pub axes: [i8; 6],
}
type Row = (i64, u8, u32, [i8; 6]);
impl From<Row> for Step {
    fn from((at, who, held, axes): Row) -> Self {
        Self {
            at,
            who,
            held,
            axes,
        }
    }
}
impl From<Step> for Row {
    fn from(s: Step) -> Self {
        (s.at, s.who, s.held, s.axes)
    }
}

/// The inputs of one clip, in order.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Track {
    /// The clip they belong to.
    pub clip: PathBuf,
    pub steps: Vec<Step>,
}
/// How everything looks at one moment.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pose {
    /// How visible each device is.
    pub keys: f32,
    pub pad: f32,
    /// How bright each key and each button is.
    lit: [f32; 32],
    pressed: [f32; 32],
    axes: [f32; 6],
}
/// Seconds in which a key goes dark, and in which one device replaces another.
const GLOW: f64 = 0.12;
const CHANGE: f64 = 0.18;

/// The folder with every clip's inputs, beside the Library's notes.
pub fn folder(notes: &Path) -> PathBuf {
    notes.with_file_name("inputs")
}
/// The file for a clip. Clips have unique names, also in different folders.
pub fn file(notes: &Path, clip: &Path) -> Option<PathBuf> {
    let name = clip.file_name()?.to_string_lossy();
    Some(folder(notes).join(format!("{name}.json")))
}
impl Track {
    pub fn open(file: &Path) -> Option<Self> {
        // An hour with a controller is about 8 MB.
        if std::fs::metadata(file).ok()?.len() > 64 << 20 {
            return None;
        }
        let read: Self = super::library::read(file)?;
        let ordered = read.steps.windows(2).all(|w| w[0].at <= w[1].at);
        (ordered && read.used()).then_some(read)
    }
    /// Keep it, unless nothing was pressed.
    pub fn store(&self, file: &Path) -> io::Result<()> {
        if self.used() {
            super::library::store(file, self)?;
        }
        Ok(())
    }
    fn used(&self) -> bool {
        (self.steps.iter()).any(|s| s.who != NOTHING && (s.held != 0 || s.axes != [0; 6]))
    }
    /// Add what lies between two times of another one, `from` and `to`, after
    /// `start`. All in milliseconds.
    pub fn append(&mut self, other: &Self, [from, to]: [i64; 2], start: i64) {
        let first = other.steps.partition_point(|s| s.at <= from);
        let before = first.checked_sub(1).map(|i| other.steps[i]);
        self.steps.push(Step {
            at: start,
            ..before.unwrap_or_default()
        });
        let rest = other.steps[first..].iter().take_while(|s| s.at < to);
        self.steps.extend(rest.map(|s| Step {
            at: s.at - from + start,
            ..*s
        }));
    }
    /// Join the inputs of what now follows each other: each clip, and its
    /// first and last second there.
    pub fn joined(notes: &Path, target: &Path, clips: &[(PathBuf, [f64; 2])]) -> io::Result<()> {
        let mut all = Self {
            clip: target.into(),
            steps: vec![],
        };
        let mut start = 0.;
        for (clip, [from, to]) in clips {
            let own = file(notes, clip).and_then(|f| Self::open(&f));
            let range = [from, to].map(|s| (s * 1000.).round() as i64);
            all.append(&own.unwrap_or_default(), range, (start * 1000.) as i64);
            start += to - from;
        }
        let file = file(notes, target).ok_or(io::ErrorKind::InvalidInput)?;
        all.store(&file)
    }
    /// What to show this many seconds into the clip. It only depends on the
    /// time, so jumping around and exporting give the same pictures.
    pub fn pose(&self, seconds: f64) -> Pose {
        let mut pose = Pose::default();
        let now = (seconds * 1000.).round() as i64;
        let Some(last) = self.steps.partition_point(|s| s.at <= now).checked_sub(1) else {
            return pose;
        };
        let step = self.steps[last];
        let mut show = |who: u8, part: f32| match who {
            KEYS => pose.keys = part,
            PAD => pose.pad = part,
            _ => {}
        };
        // The device changed not long ago. The older one is still going.
        let ago = |at: i64| (now - at) as f64 / 1000.;
        let recent = self.steps[..=last].windows(2).rev();
        let change = (recent.take_while(|w| ago(w[1].at) < CHANGE)).find(|w| w[0].who != w[1].who);
        let part = change.map_or(1., |w| super::edit::ease(ago(w[1].at) / CHANGE) as f32);
        if let Some(w) = change {
            show(w[0].who, 1. - part);
        }
        show(step.who, part);
        // Each release leaves a glow for a moment.
        let releases = self.steps[..=last].windows(2).rev();
        for w in releases.take_while(|w| ago(w[1].at) < GLOW) {
            let left = (1. - ago(w[1].at) / GLOW) as f32;
            for bit in 0..32 {
                if w[0].held >> bit & 1 == 1 {
                    let row = pose.row(w[0].who);
                    row[bit] = row[bit].max(left);
                }
            }
        }
        for bit in 0..32 {
            if step.held >> bit & 1 == 1 {
                pose.row(step.who)[bit] = 1.;
            }
        }
        if step.who == PAD {
            pose.axes = step.axes.map(|v| f32::from(v) / 100.);
        }
        pose
    }
}
impl Pose {
    fn row(&mut self, who: u8) -> &mut [f32; 32] {
        if who == PAD {
            &mut self.pressed
        } else {
            &mut self.lit
        }
    }
    #[cfg(test)]
    pub fn hidden(&self) -> bool {
        self.keys <= 0. && self.pad <= 0.
    }
}

/// Something with a place and a size on the video that can be dragged there.
pub trait Floating {
    /// The middle in percent of the frame, and the width in percent of the
    /// frame's longer side.
    fn spot(&mut self) -> [&mut f32; 3];
    fn where_to(&self) -> [f32; 3];
    /// Width divided by height.
    fn ratio(&self) -> f32;
    /// Left, top, width and height in a frame of this size. All of it stays
    /// inside, also when the frame gets another shape.
    fn lies(&self, width: f32, height: f32) -> [f32; 4] {
        let [x, y, size] = self.where_to();
        let ratio = self.ratio();
        let w = (width.max(height) * size / 100.)
            .min(width * 0.96)
            .min(height * 0.96 * ratio);
        let h = w / ratio;
        let at = |middle: f32, room: f32, own: f32| {
            (room * middle / 100. - own / 2.).clamp(0., (room - own).max(0.))
        };
        [at(x, width, w), at(y, height, h), w, h]
    }
    /// Take the place that `lies` gives, so a drag never starts outside.
    fn settle(&mut self, width: f32, height: f32) {
        let [x, y, w, h] = self.lies(width, height);
        let [own_x, own_y, _] = self.spot();
        *own_x = (x + w / 2.) / width * 100.;
        *own_y = (y + h / 2.) / height * 100.;
    }
}
/// Where it lies in a finished video, and how large it is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Place {
    /// The clip's inputs.
    pub file: PathBuf,
    /// The middle, in percent of the frame.
    pub x: f32,
    pub y: f32,
    /// Width in percent of the frame's longer side.
    pub size: f32,
    pub opacity: u32,
}
impl Default for Place {
    fn default() -> Self {
        Self {
            file: PathBuf::new(),
            x: 15.,
            y: 84.,
            size: 25.,
            opacity: 100,
        }
    }
}
pub const SIZES: std::ops::RangeInclusive<f32> = 10.0..=60.;
impl Place {
    pub fn fits(&self) -> bool {
        self.file.is_absolute()
            && (0.0..=100.).contains(&self.x)
            && (0.0..=100.).contains(&self.y)
            && SIZES.contains(&self.size)
            && self.opacity <= 100
    }
}
impl Floating for Place {
    fn spot(&mut self) -> [&mut f32; 3] {
        [&mut self.x, &mut self.y, &mut self.size]
    }
    fn where_to(&self) -> [f32; 3] {
        [self.x, self.y, self.size]
    }
    fn ratio(&self) -> f32 {
        WIDE / TALL
    }
}

/// The picture's size in key widths.
const WIDE: f32 = 9.9;
const TALL: f32 = 5.2;
/// Scan code, name, place and width of each key on the left half of a
/// keyboard. The names of letters come from the layout in use.
type Key = (u32, &'static str, f32, f32, f32);
pub const BOARD: [Key; 26] = [
    (0x01, "Esc", 0., 0., 1.),
    (0x02, "1", 1., 0., 1.),
    (0x03, "2", 2., 0., 1.),
    (0x04, "3", 3., 0., 1.),
    (0x05, "4", 4., 0., 1.),
    (0x06, "5", 5., 0., 1.),
    (0x0f, "Tab", 0., 1., 1.5),
    (0x10, "", 1.5, 1., 1.),
    (0x11, "", 2.5, 1., 1.),
    (0x12, "", 3.5, 1., 1.),
    (0x13, "", 4.5, 1., 1.),
    (0x14, "", 5.5, 1., 1.),
    (0x3a, "Caps", 0., 2., 1.75),
    (0x1e, "", 1.75, 2., 1.),
    (0x1f, "", 2.75, 2., 1.),
    (0x20, "", 3.75, 2., 1.),
    (0x21, "", 4.75, 2., 1.),
    (0x22, "", 5.75, 2., 1.),
    (0x2a, "Shift", 0., 3., 2.25),
    (0x2c, "", 2.25, 3., 1.),
    (0x2d, "", 3.25, 3., 1.),
    (0x2e, "", 4.25, 3., 1.),
    (0x2f, "", 5.25, 3., 1.),
    (0x1d, "Ctrl", 0., 4., 1.5),
    (0x38, "Alt", 1.5, 4., 1.25),
    (0x39, "Space", 2.75, 4., 3.5),
];
/// Left, right and middle, then the two at the side.
pub const MOUSE: usize = BOARD.len();

/// Windows' own number for a key in the layout in use.
pub fn code(scan: u32) -> u32 {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MAPVK_VSC_TO_VK_EX, MapVirtualKeyW};
    unsafe { MapVirtualKeyW(scan, MAPVK_VSC_TO_VK_EX) }
}
fn label((scan, name, ..): &Key) -> String {
    match u8::try_from(code(*scan)) {
        Ok(c) if name.is_empty() && c.is_ascii_alphanumeric() => (c as char).to_string(),
        _ => (*name).into(),
    }
}

type Rgba = [f32; 4];
/// Colours already scaled by alpha, from zero to one.
struct Canvas {
    w: usize,
    h: usize,
    pixels: Vec<Rgba>,
}
/// Pixels: left, top, right, bottom.
type Area = [usize; 4];
/// The distance from the edge of a rounded box, negative inside.
fn boxed(p: [f32; 2], middle: [f32; 2], half: [f32; 2], radius: f32) -> f32 {
    let q = [0, 1].map(|i| (p[i] - middle[i]).abs() - half[i] + radius);
    q[0].max(0.).hypot(q[1].max(0.)) + q[0].max(q[1]).min(0.) - radius
}
fn round(p: [f32; 2], middle: [f32; 2], radius: f32) -> f32 {
    (p[0] - middle[0]).hypot(p[1] - middle[1]) - radius
}
impl Canvas {
    fn new(w: usize, h: usize) -> Self {
        Self {
            w,
            h,
            pixels: vec![[0.; 4]; w * h],
        }
    }
    fn put(&mut self, i: usize, color: [f32; 3], alpha: f32) {
        let under = self.pixels[i];
        let mix = |c: usize| color[c] * alpha + under[c] * (1. - alpha);
        self.pixels[i] = [mix(0), mix(1), mix(2), alpha + under[3] * (1. - alpha)];
    }
    /// Fill a shape and draw its bright rim. Lengths are in key widths.
    fn shape(
        &mut self,
        unit: f32,
        [x0, y0, x1, y1]: [f32; 4],
        ink: Ink,
        distance: impl Fn([f32; 2]) -> f32,
    ) {
        let edge = |v: f32, most: usize| ((v * unit).max(0.) as usize).min(most);
        let area = [
            edge(x0 - 0.1, self.w),
            edge(y0 - 0.1, self.h),
            edge(x1 + 0.1, self.w) + 1,
            edge(y1 + 0.1, self.h) + 1,
        ];
        let line = (0.035 * unit).max(1.);
        for y in area[1]..area[3].min(self.h) {
            for x in area[0]..area[2].min(self.w) {
                let at = [x, y].map(|v| (v as f32 + 0.5) / unit);
                let d = distance(at) * unit;
                let inside = (0.5 - d).clamp(0., 1.);
                if inside <= 0. {
                    continue;
                }
                let i = y * self.w + x;
                self.put(i, ink.fill, ink.alpha * inside);
                // Light falls from above.
                let down = (at[1] - y0) / (y1 - y0).max(0.01);
                let rim = (d + line + 0.5).clamp(0., 1.) * inside;
                self.put(i, [1.; 3], rim * ink.rim * (1. - 0.6 * down.clamp(0., 1.)));
            }
        }
    }
    fn words(
        &mut self,
        font: &FontVec,
        unit: f32,
        text: &str,
        at: [f32; 2],
        size: f32,
        dark: bool,
    ) {
        let units = font.units_per_em().unwrap_or(1000.);
        let scale = PxScale::from(size * unit * font.height_unscaled() / units);
        let shape = font.as_scaled(scale);
        let wide: f32 = text
            .chars()
            .map(|c| shape.h_advance(font.glyph_id(c)))
            .sum();
        // Capitals stand in the middle, whatever hangs below the line.
        let tall = (font.outline_glyph(font.glyph_id('H').with_scale(scale)))
            .map_or(0., |g| g.px_bounds().height());
        let mut x = at[0] * unit - wide / 2.;
        let base = at[1] * unit + tall / 2.;
        let color = if dark { [0.05; 3] } else { [1.; 3] };
        for c in text.chars() {
            let id = font.glyph_id(c);
            let glyph = id.with_scale_and_position(scale, ab_glyph::point(x, base));
            x += shape.h_advance(id);
            let Some(outline) = font.outline_glyph(glyph) else {
                continue;
            };
            let place = outline.px_bounds().min;
            outline.draw(|gx, gy, cover| {
                let (px, py) = (place.x as i32 + gx as i32, place.y as i32 + gy as i32);
                if (0..self.w as i32).contains(&px) && (0..self.h as i32).contains(&py) {
                    self.put(
                        py as usize * self.w + px as usize,
                        color,
                        cover.min(1.) * 0.94,
                    );
                }
            });
        }
    }
}
#[derive(Clone, Copy)]
struct Ink {
    fill: [f32; 3],
    alpha: f32,
    rim: f32,
}
const DARK: Ink = Ink {
    fill: [0.055, 0.06, 0.075],
    alpha: 0.66,
    rim: 0.42,
};
const LIGHT: Ink = Ink {
    fill: [0.97; 3],
    alpha: 0.96,
    rim: 1.,
};
/// One device: how it looks with nothing and with everything pressed.
struct Sheet {
    idle: Canvas,
    lit: Canvas,
    /// Where each bit lies.
    spots: Vec<(usize, Area)>,
}
const STICKS: [[f32; 2]; 2] = [[2.95, 2.2], [5.95, 3.4]];
const WELL: f32 = 0.64;
/// XInput's bits: A, B, X, Y, with the colours players know.
const FACES: [(usize, &str, [f32; 2], [f32; 3]); 4] = [
    (12, "A", [6.95, 2.78], [0.45, 0.85, 0.35]),
    (13, "B", [7.53, 2.2], [0.95, 0.36, 0.33]),
    (14, "X", [6.37, 2.2], [0.35, 0.62, 0.98]),
    (15, "Y", [6.95, 1.62], [0.98, 0.8, 0.28]),
];
/// Up, down, left, right.
const CROSS: [f32; 2] = [3.95, 3.4];

/// Draws the overlay at one size. Finished keys are kept, so a picture only
/// costs a copy and the keys that are lit.
pub struct Board {
    pub width: usize,
    pub height: usize,
    unit: f32,
    keys: Sheet,
    pad: Sheet,
    page: Vec<Rgba>,
}
impl Board {
    pub fn new(width: usize) -> Option<Self> {
        let width = width.clamp(64, 4096);
        let unit = width as f32 / WIDE;
        let height = (TALL * unit).round() as usize;
        let folder = std::env::var_os("WINDIR").map_or("C:/Windows".into(), PathBuf::from);
        let data = std::fs::read(folder.join("Fonts").join(layers::FONTS[0].1)).ok()?;
        let font = FontVec::try_from_vec(data).ok()?;
        let sheet = |draw: &dyn Fn(&mut Canvas, bool) -> Spots| {
            let [mut idle, mut lit] = [0, 1].map(|_| Canvas::new(width, height));
            let spots = draw(&mut idle, false);
            draw(&mut lit, true);
            let area = |[a, b, c, d]: [f32; 4]| {
                let near = |v: f32, most: usize| ((v * unit).max(0.) as usize).min(most);
                [
                    near(a, width),
                    near(b, height),
                    near(c, width),
                    near(d, height),
                ]
            };
            Sheet {
                idle,
                lit,
                spots: spots.into_iter().map(|(b, r)| (b, area(r))).collect(),
            }
        };
        Some(Self {
            width,
            height,
            unit,
            keys: sheet(&|c, lit| keyboard(c, unit, &font, lit)),
            pad: sheet(&|c, lit| controller(c, unit, &font, lit)),
            page: vec![[0.; 4]; width * height],
        })
    }
    /// RGBA with colours scaled by alpha.
    pub fn draw(&mut self, pose: &Pose, opacity: f32) -> Vec<u8> {
        self.compose(pose);
        let bytes = |p: &Rgba| p.map(|v| (v * opacity * 255.).round() as u8);
        self.page.iter().flat_map(bytes).collect()
    }
    /// The same with plain colours, as FFmpeg wants them.
    pub fn plain(&mut self, pose: &Pose, opacity: f32, out: &mut Vec<u8>) {
        self.compose(pose);
        out.clear();
        for p in &self.page {
            let part = if p[3] > 0. { 255. / p[3] } else { 0. };
            out.extend([p[0], p[1], p[2]].map(|v| (v * part).round() as u8));
            out.push((p[3] * opacity * 255.).round() as u8);
        }
    }
    fn compose(&mut self, pose: &Pose) {
        self.page.fill([0.; 4]);
        for (sheet, part, lit) in [
            (&self.keys, pose.keys, &pose.lit),
            (&self.pad, pose.pad, &pose.pressed),
        ] {
            if part <= 0. {
                continue;
            }
            for (out, p) in self.page.iter_mut().zip(&sheet.idle.pixels) {
                *out = [0, 1, 2, 3].map(|c| out[c] + p[c] * part);
            }
            let mut blend = |[x0, y0, x1, y1]: Area, level: f32| {
                for y in y0..y1 {
                    for i in y * self.width + x0..y * self.width + x1 {
                        let (a, b) = (sheet.idle.pixels[i], sheet.lit.pixels[i]);
                        let out = &mut self.page[i];
                        *out = [0, 1, 2, 3].map(|c| out[c] + (b[c] - a[c]) * level * part);
                    }
                }
            };
            for (bit, area) in &sheet.spots {
                match *bit {
                    // Triggers fill up from below.
                    trigger @ 32.. => {
                        let [x0, y0, x1, y1] = *area;
                        let part = pose.axes[trigger - 32].clamp(0., 1.);
                        let top = y1 - ((y1 - y0) as f32 * part).round() as usize;
                        blend([x0, top, x1, y1], 1.);
                    }
                    bit if lit[bit] > 0. => blend(*area, lit[bit]),
                    _ => {}
                }
            }
        }
        if pose.pad > 0. {
            for (i, at) in STICKS.into_iter().enumerate() {
                let [x, y] = [pose.axes[2 + i * 2], pose.axes[3 + i * 2]];
                // Bits 6 and 7 press the sticks in.
                self.cap(
                    [at[0] + x * 0.26, at[1] - y * 0.26],
                    pose.pressed[6 + i],
                    pose.pad,
                );
            }
        }
    }
    /// The movable top of a stick.
    fn cap(&mut self, middle: [f32; 2], level: f32, part: f32) {
        const SIZE: f32 = 0.42;
        let at = |v: f32| ((v * self.unit).max(0.)) as usize;
        for y in at(middle[1] - SIZE - 0.05)..(at(middle[1] + SIZE + 0.05) + 1).min(self.height) {
            for x in at(middle[0] - SIZE - 0.05)..(at(middle[0] + SIZE + 0.05) + 1).min(self.width)
            {
                let p = [x, y].map(|v| (v as f32 + 0.5) / self.unit);
                let d = round(p, middle, SIZE) * self.unit;
                let inside = (0.5 - d).clamp(0., 1.) * part;
                if inside <= 0. {
                    continue;
                }
                let rim = (d + 0.05 * self.unit + 0.5).clamp(0., 1.);
                let base = 0.62 + 0.35 * level;
                let light = (base + (1. - base) * rim) * inside;
                let out = &mut self.page[y * self.width + x];
                *out = [light, light, light, inside]
                    .iter()
                    .zip(*out)
                    .map(|(new, old)| new + old * (1. - inside))
                    .collect::<Vec<_>>()
                    .try_into()
                    .unwrap();
            }
        }
    }
}

/// Bits, and where their light goes, in key widths.
type Spots = Vec<(usize, [f32; 4])>;
fn keyboard(c: &mut Canvas, unit: f32, font: &FontVec, lit: bool) -> Spots {
    const GAP: f32 = 0.045;
    let ink = if lit { LIGHT } else { DARK };
    let mut spots = vec![];
    for (bit, key) in BOARD.iter().enumerate() {
        let (_, _, x, y, w) = *key;
        let r = [x + GAP, y + 0.1 + GAP, x + w - GAP, y + 1.1 - GAP];
        let (middle, half) = halves(r);
        c.shape(unit, r, ink, |p| boxed(p, middle, half, 0.18));
        let name = label(key);
        let size = if name.len() > 1 { 0.31 } else { 0.43 };
        c.words(font, unit, &name, middle, size, lit);
        spots.push((bit, [x, y + 0.1, x + w, y + 1.1]));
    }
    // The mouse. Its two buttons are the upper half, cut by the wheel's gap.
    let (left, right, top, bottom) = (7.35, 9.65, 0.65, 4.55);
    let (middle, half) = halves([left, top, right, bottom]);
    let body = |p| boxed(p, middle, half, 1.12);
    let (split, gap) = (2.35, 0.05);
    let wheel = [middle[0] - 0.17, 1.1, middle[0] + 0.17, 1.95];
    // Nothing changes on the lower part, so it looks the same when lit.
    c.shape(unit, [left, split, right, bottom], DARK, |p| {
        body(p).max(split + gap - p[1])
    });
    for (bit, side) in [(0, -1.), (1, 1.)] {
        c.shape(unit, [left, top, right, split], ink, |p| {
            body(p)
                .max(p[1] - split)
                .max(gap - (p[0] - middle[0]) * side)
        });
        let edge = if side < 0. { left } else { middle[0] };
        // All around the wheel, which has a light of its own.
        let (x0, x1) = (edge.max(wheel[0]), (edge + 1.15).min(wheel[2]));
        let beside = if side < 0. {
            [edge, top, x0, split]
        } else {
            [x1, top, edge + 1.15, split]
        };
        for r in [beside, [x0, top, x1, wheel[1]], [x0, wheel[3], x1, split]] {
            spots.push((MOUSE + bit, r));
        }
    }
    let (at, size) = halves(wheel);
    let solid = Ink {
        alpha: 0.95,
        rim: 0.7,
        ..ink
    };
    c.shape(unit, wheel, solid, |p| boxed(p, at, size, 0.17));
    spots.push((MOUSE + 2, wheel));
    for (bit, y) in [(4, 2.55), (3, 3.2)] {
        let r = [left + 0.16, y, left + 0.42, y + 0.55];
        let (at, size) = halves(r);
        c.shape(unit, r, solid, |p| boxed(p, at, size, 0.12));
        spots.push((MOUSE + bit, r));
    }
    spots
}
fn halves([x0, y0, x1, y1]: [f32; 4]) -> ([f32; 2], [f32; 2]) {
    (
        [(x0 + x1) / 2., (y0 + y1) / 2.],
        [(x1 - x0) / 2., (y1 - y0) / 2.],
    )
}

fn controller(c: &mut Canvas, unit: f32, font: &FontVec, lit: bool) -> Spots {
    let ink = if lit { LIGHT } else { DARK };
    let mut spots = vec![];
    // Triggers and bumpers lie behind the body.
    for (side, bumper) in [(0, 8), (1, 9)] {
        let turn = |x: f32| if side == 0 { x } else { WIDE - x };
        let across = |a: f32, b: f32| [turn(a).min(turn(b)), turn(a).max(turn(b))];
        let [x0, x1] = across(2.15, 3.55);
        let r = [x0, 0.05, x1, 0.62];
        let (at, size) = halves(r);
        c.shape(unit, r, ink, |p| boxed(p, at, size, 0.2));
        c.words(font, unit, ["LT", "RT"][side], at, 0.28, lit);
        spots.push((32 + side, r));
        let [x0, x1] = across(1.75, 3.9);
        let r = [x0, 0.69, x1, 1.04];
        let (at, size) = halves(r);
        c.shape(unit, r, ink, |p| boxed(p, at, size, 0.16));
        spots.push((bumper, r));
    }
    let body = |p: [f32; 2]| {
        let main = boxed(p, [WIDE / 2., 2.72], [3.35, 1.6], 1.35);
        let near = [(p[0] - WIDE / 2.).abs(), p[1]];
        // A grip is a thick line that leans outwards.
        let (a, b) = ([2.35, 2.75], [3.15, 4.2]);
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let along = ((near[0] - a[0]) * dx + (near[1] - a[1]) * dy) / (dx * dx + dy * dy);
        let t = along.clamp(0., 1.);
        let grip = round(near, [a[0] + t * dx, a[1] + t * dy], 0.92);
        // Both flow into each other.
        let mix = (0.5 + 0.5 * (grip - main) / 0.5).clamp(0., 1.);
        grip + (main - grip) * mix - 0.5 * mix * (1. - mix)
    };
    c.shape(unit, [0.5, 1.1, WIDE - 0.5, TALL], DARK, body);
    let deep = Ink {
        alpha: 0.85,
        rim: 0.5,
        ..DARK
    };
    let part = Ink {
        alpha: if lit { 0.97 } else { 0.8 },
        rim: if lit { 1. } else { 0.55 },
        ..ink
    };
    for at in STICKS {
        let r = [at[0] - WELL, at[1] - WELL, at[0] + WELL, at[1] + WELL];
        c.shape(unit, r, deep, |p| round(p, at, WELL));
    }
    for (bit, name, at, color) in FACES {
        const SIZE: f32 = 0.31;
        let r = [at[0] - SIZE, at[1] - SIZE, at[0] + SIZE, at[1] + SIZE];
        let own = Ink {
            fill: if lit { color } else { part.fill },
            ..part
        };
        c.shape(unit, r, own, |p| round(p, at, SIZE));
        c.words(font, unit, name, at, 0.34, lit);
        spots.push((bit, r));
    }
    let (thick, long) = (0.2, 0.62);
    for (bit, [dx, dy]) in [[0., -1.], [0., 1.], [-1., 0.], [1., 0.]]
        .iter()
        .enumerate()
    {
        let at = |far: f32| [CROSS[0] + dx * far, CROSS[1] + dy * far];
        let (a, b) = (at(thick + 0.03), at(long));
        let r = [
            a[0].min(b[0]) - thick * dy.abs(),
            a[1].min(b[1]) - thick * dx.abs(),
            a[0].max(b[0]) + thick * dy.abs(),
            a[1].max(b[1]) + thick * dx.abs(),
        ];
        let (middle, half) = halves(r);
        c.shape(unit, r, part, |p| boxed(p, middle, half, 0.08));
        spots.push((bit, r));
    }
    // View and Menu.
    for (bit, x) in [(5, 4.42), (4, 5.48)] {
        let r = [x - 0.17, 2.03, x + 0.17, 2.37];
        c.shape(unit, r, part, |p| round(p, [x, 2.2], 0.17));
        spots.push((bit, r));
    }
    spots
}

#[cfg(test)]
mod tests {
    use super::*;
    fn step(at: i64, who: u8, held: u32) -> Step {
        Step {
            at,
            who,
            held,
            axes: [0; 6],
        }
    }
    fn track(steps: &[Step]) -> Track {
        Track {
            clip: "C:/a.mp4".into(),
            steps: steps.to_vec(),
        }
    }
    #[test]
    fn keys_light_at_once_and_glow_out() {
        let t = track(&[
            step(0, KEYS, 0),
            step(1000, KEYS, 1 << 8),
            step(1500, KEYS, 0),
        ]);
        assert_eq!(t.pose(0.5).lit[8], 0.);
        assert_eq!(t.pose(1.0).lit[8], 1.);
        assert_eq!(t.pose(1.499).lit[8], 1.);
        assert!((t.pose(1.56).lit[8] - 0.5).abs() < 0.01);
        assert_eq!(t.pose(1.7).lit[8], 0.);
        assert_eq!((t.pose(3.).keys, t.pose(3.).pad), (1., 0.));
        assert!(track(&[]).pose(1.).hidden());
    }
    #[test]
    fn one_device_takes_the_place_of_the_other() {
        let mut stick = step(1000, PAD, 1 << 12);
        stick.axes = [100, 0, -50, 0, 0, 0];
        let t = track(&[step(0, KEYS, 1), stick, step(2000, NOTHING, 0)]);
        assert_eq!((t.pose(0.9).keys, t.pose(0.9).pad), (1., 0.));
        let half = t.pose(1.09);
        assert!((half.keys - 0.5).abs() < 0.05 && (half.pad - 0.5).abs() < 0.05);
        let pad = t.pose(1.5);
        assert_eq!((pad.keys, pad.pad), (0., 1.));
        assert_eq!((pad.pressed[12], pad.axes[0], pad.axes[2]), (1., 1., -0.5));
        assert!(t.pose(2.5).hidden());
    }
    #[test]
    fn a_part_begins_with_what_was_held() {
        let whole = track(&[
            step(0, KEYS, 0),
            step(400, KEYS, 1),
            step(1200, KEYS, 3),
            step(5000, KEYS, 0),
        ]);
        let mut part = Track::default();
        part.append(&whole, [1000, 3000], 0);
        assert_eq!(part.steps, [step(0, KEYS, 1), step(200, KEYS, 3)]);
        // One without inputs in between shows nothing.
        part.append(&Track::default(), [0, 1000], 2000);
        part.append(&whole, [0, 500], 3000);
        assert!(part.pose(2.5).hidden());
        assert_eq!(part.pose(3.45).lit[0], 1.);
    }
    #[test]
    fn files_keep_every_step_and_quiet_clips_get_none() {
        let notes = std::env::temp_dir().join(format!("vesper-inputs-{}/n", std::process::id()));
        let clips = ["a", "b"].map(|n| PathBuf::from(format!("C:/clips/{n} é.mp4")));
        let whole = track(&[step(0, KEYS, 1), step(700, PAD, 5)]);
        whole.store(&file(&notes, &clips[0]).unwrap()).unwrap();
        let quiet = track(&[step(0, KEYS, 0)]);
        quiet.store(&file(&notes, &clips[1]).unwrap()).unwrap();
        assert_eq!(Track::open(&file(&notes, &clips[0]).unwrap()), Some(whole));
        assert!(!file(&notes, &clips[1]).unwrap().exists());
        let target = Path::new("C:/clips/both.mp4");
        let lengths = [[0., 1.], [0., 2.], [0., 1.]];
        let order = [&clips[0], &clips[1], &clips[0]].map(|c| c.clone());
        let list: Vec<_> = order.into_iter().zip(lengths).collect();
        Track::joined(&notes, target, &list).unwrap();
        let both = Track::open(&file(&notes, target).unwrap()).unwrap();
        assert_eq!(both.pose(0.8).pressed[2], 1.);
        assert!(both.pose(2.).hidden());
        assert_eq!(both.pose(3.5).lit[0], 1.);
        std::fs::remove_dir_all(notes.parent().unwrap()).unwrap();
    }
    #[test]
    fn the_overlay_stays_in_every_shape() {
        let mut place = Place {
            x: 2.,
            y: 99.,
            size: 60.,
            ..Place::default()
        };
        for (w, h) in [
            (1920., 1080.),
            (1080., 1920.),
            (1080., 1080.),
            (864., 1080.),
        ] {
            let [x, y, own, tall] = place.lies(w, h);
            assert!(
                x >= 0. && y >= 0. && x + own <= w && y + tall <= h,
                "{w} {h}"
            );
            place.settle(w, h);
            let now = place.lies(w, h);
            assert!((now[0] - x).abs() < 0.01 && (now[1] - y).abs() < 0.01);
        }
    }
    #[test]
    fn a_lit_key_only_changes_itself() {
        let mut board = Board::new(495).unwrap();
        assert_eq!((board.width, board.height), (495, 260));
        let shown = Pose {
            keys: 1.,
            ..Pose::default()
        };
        let mut lit = shown.clone();
        // The first letter in the third row, A on most keyboards.
        lit.lit[13] = 1.;
        let (idle, now) = (board.draw(&shown, 1.), board.draw(&lit, 1.));
        let (_, _, x, y, _) = BOARD[13];
        let changed: Vec<_> = (0..495 * 260)
            .filter(|i| idle[i * 4..i * 4 + 4] != now[i * 4..i * 4 + 4])
            .map(|i| ((i % 495) as f32 / 50., (i / 495) as f32 / 50. - 0.1))
            .collect();
        assert!(changed.len() > 1500);
        assert!(
            changed.iter().all(|(px, py)| {
                (x..=x + 1.).contains(px) && (y - 0.02..=y + 1.02).contains(py)
            })
        );
        // Colours never exceed their alpha, and nothing is drawn when hidden.
        assert!(now.chunks(4).all(|p| p[..3].iter().all(|c| *c <= p[3])));
        assert!(board.draw(&Pose::default(), 1.).iter().all(|v| *v == 0));
    }
    /// Pictures to look at, and what one costs. Run by hand.
    #[test]
    #[ignore]
    fn draw_boards() {
        let mut board = Board::new(960).unwrap();
        let mut keys = step(0, KEYS, 1 << 8 | 1 << 13 | 1 << 18 | 1 << MOUSE);
        let mut pad = step(0, PAD, 1 << 12 | 1 << 8 | 1 << 3);
        pad.axes = [70, 0, -60, 80, 0, 0];
        for (name, step) in [("keys", &mut keys), ("pad", &mut pad)] {
            let pose = track(&[*step]).pose(1.);
            let began = std::time::Instant::now();
            for _ in 0..100 {
                board.draw(&pose, 1.);
            }
            println!("{name}: {:.2} ms", began.elapsed().as_secs_f64() * 10.);
            let picture = board.draw(&pose, 1.);
            let over = picture.chunks(4).enumerate().flat_map(|(i, p)| {
                let back = if (i % 960) * 2 / 960 == 0 { 0.62 } else { 0.25 };
                let left = back * f32::from(255 - p[3]);
                [p[0], p[1], p[2]].map(|c| (f32::from(c) + left) as u8)
            });
            let rgb: Vec<u8> = over.collect();
            let file = format!("../runs/inputs-{name}.png");
            let (w, h) = (board.width as u32, board.height as u32);
            image::save_buffer(file, &rgb, w, h, image::ColorType::Rgb8).unwrap();
        }
    }
}
