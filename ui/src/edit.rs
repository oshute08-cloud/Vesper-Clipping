//! The decisions in one Studio edit. Frames count from zero. "Source" frames
//! belong to the recording, "edit" frames to the shortened result.
use super::layers::{self, Layer};
use super::{grade, inputs, webcam};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sound {
    pub name: String,
    pub muted: bool,
    /// Percent of the recorded level.
    pub level: u32,
}
/// Fade in and fade out lengths, in frames from the edges of a piece.
pub type Fade = [i64; 2];
/// One exported range and the fades of each sound track inside it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Part {
    pub span: [i64; 2],
    pub fades: Vec<Fade>,
    #[serde(default, skip_serializing_if = "Shot::usual")]
    pub shot: Shot,
}
/// How a piece begins.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Enter {
    #[default]
    Cut,
    Black,
    White,
    /// The piece before goes on under it and fades away.
    Blend,
}
/// Seconds of a blend, which lie inside the piece that begins with it.
pub const BLEND: f64 = 0.5;
impl Enter {
    /// Seconds of cover before and after the join.
    pub fn times(self) -> (f64, f64) {
        match self {
            Self::Cut | Self::Blend => (0., 0.),
            Self::Black => (0.2, 0.25),
            Self::White => (0.06, 0.35),
        }
    }
}
/// How one piece of a finished video plays.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shot {
    /// Percent, on top of the whole video's speed and zoom.
    pub speed: u32,
    pub zoom: u32,
    /// Where a zoomed piece looks, from 0 to 100 percent.
    pub x: f32,
    pub y: f32,
    pub enter: Enter,
    /// Percent of each track's own level, in track order.
    #[serde(skip_serializing_if = "even")]
    pub loud: [u16; TRACKS],
    /// A quick zoom in, and a shake, as the piece begins.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub punch: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub shake: bool,
    /// Tenths of a second for which its first frame stands still.
    #[serde(skip_serializing_if = "zero")]
    pub hold: u16,
}
fn zero(v: &u16) -> bool {
    *v == 0
}
/// The most separate sound tracks a recording has.
pub const TRACKS: usize = 4;
fn even(loud: &[u16; TRACKS]) -> bool {
    *loud == [100; TRACKS]
}
/// A changed volume glides for this many seconds where nothing was cut out.
pub const SWELL: f64 = 0.15;
impl Default for Shot {
    fn default() -> Self {
        Self {
            speed: 100,
            zoom: 100,
            x: 50.,
            y: 50.,
            enter: Enter::Cut,
            loud: [100; TRACKS],
            punch: false,
            shake: false,
            hold: 0,
        }
    }
}
impl Shot {
    fn usual(&self) -> bool {
        self.plain() && even(&self.loud)
    }
    /// The volume of a track, where 1 keeps its level.
    pub fn volume(&self, track: usize) -> f32 {
        f32::from(self.loud.get(track).copied().unwrap_or(100)) / 100.
    }
    /// Seconds for which the first frame stands still.
    pub fn still(&self) -> f64 {
        f64::from(self.hold) / 10.
    }
    pub fn kicks(&self) -> bool {
        self.punch || self.shake
    }
    pub fn plain(&self) -> bool {
        self.speed == 100
            && self.zoom == 100
            && self.enter == Enter::Cut
            && !self.kicks()
            && self.hold == 0
    }
    pub fn fits(&self) -> bool {
        (10..=400).contains(&self.speed)
            && (100..=400).contains(&self.zoom)
            && (0.0..=100.).contains(&self.x)
            && (0.0..=100.).contains(&self.y)
            && self.loud.iter().all(|v| *v <= 200)
            && self.hold <= 100
    }
}
/// A changed zoom glides for this many seconds where nothing was cut out.
pub const GLIDE: f64 = 0.35;
pub fn ease(t: f64) -> f64 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}
/// Closer, and away from the middle, this many seconds into a piece. The view
/// never leaves the one it starts from. `lab/enhance.cpp` has the same lines.
pub fn kick(shot: &Shot, view: [f64; 4], t: f64) -> [f64; 4] {
    let t = t.max(0.);
    let end = 1. - ease((t - 0.6) / 0.3);
    let punch = if shot.punch {
        0.24 * ease(t / 0.07) * (-5. * (t - 0.07).max(0.)).exp() * end
    } else {
        0.
    };
    let shake = if shot.shake {
        0.03 * (-3.5 * t).exp() * end
    } else {
        0.
    };
    let turn = std::f64::consts::TAU * t;
    let away = [
        shake * (9.5 * turn).sin(),
        0.8 * shake * (12.5 * turn + 0.9).sin(),
    ];
    let zoom = 1. + punch + 2.2 * shake;
    let [x, y, w, h] = view;
    let (near, low) = (w / zoom, h / zoom);
    [
        x + (w - near) / 2. + away[0] * near,
        y + (h - low) / 2. + away[1] * low,
        near,
        low,
    ]
}
/// The kept area for a zoom in percent: left, top, width and height from zero
/// to one. `whole` runs from zero, which fills the frame, to one, which keeps
/// all of the recording. `slope` is how high that is for its width.
fn window((zoom, x, y): (f32, f32, f32), ratio: f32, whole: f32, slope: f32) -> [f32; 4] {
    let zoom = zoom / 100.;
    let wide = ratio * slope;
    let [w, h] =
        [wide.min(1.), (1. / wide).min(1.)].map(|part| (part + (1. - part) * whole) / zoom);
    [(1. - w) * x / 100., (1. - h) * y / 100., w, h]
}
/// Which finished second each edit frame falls on.
pub struct Pace {
    pieces: Vec<Beat>,
    /// Seconds that are still to pass on a frame that stands still.
    late: f64,
}
struct Beat {
    /// First and last edit frame.
    from: f64,
    to: f64,
    /// When it begins, and for how long its first frame stands still.
    start: f64,
    still: f64,
    /// Frames a second.
    rate: f64,
}
impl Pace {
    /// From the length, speed and still time of each piece.
    pub fn new(pieces: impl Iterator<Item = (i64, u32, f64)>, all: u32, fps: f64) -> Self {
        let (mut at, mut time) = (0., 0.);
        let pieces = pieces.map(|(length, speed, still)| {
            let rate = fps * f64::from(speed) / 100. * f64::from(all) / 100.;
            let (from, start) = (at, time);
            at += length as f64;
            time += still + length as f64 / rate;
            Beat {
                from,
                to: at,
                start,
                still,
                rate,
            }
        });
        Self {
            pieces: pieces.collect(),
            late: 0.,
        }
    }
    /// For playback, which waits this long on the frame it shows.
    pub fn waiting(self, late: f64) -> Self {
        Self { late, ..self }
    }
    pub fn seconds(&self, frame: f64) -> f64 {
        let piece = self.pieces.iter().find(|p| frame < p.to);
        let Some(p) = piece.or(self.pieces.last()) else {
            return 0.;
        };
        p.start + p.still + (frame - p.from) / p.rate - self.late
    }
    pub fn frame(&self, seconds: f64) -> f64 {
        let piece = self.pieces.iter().rev().find(|p| seconds >= p.start);
        let Some(p) = piece.or(self.pieces.first()) else {
            return 0.;
        };
        p.from + (seconds - p.start - p.still).max(0.) * p.rate
    }
    pub fn length(&self) -> f64 {
        self.pieces
            .last()
            .map_or(0., |p| p.start + p.still + (p.to - p.from) / p.rate)
    }
    pub fn start(&self, piece: usize) -> f64 {
        self.pieces[piece].start
    }
}
/// The first and last edit frame that show a range of source frames.
pub fn seen(spans: impl Iterator<Item = [i64; 2]>, [from, to]: [i64; 2]) -> Option<[i64; 2]> {
    let (mut at, mut found) = (0, None);
    for [a, b] in spans {
        let (first, last) = (a.max(from), b.min(to));
        if first < last {
            let start = found.map_or(at + first - a, |[start, _]: [i64; 2]| start);
            found = Some([start, at + last - a]);
        }
        at += b - a;
    }
    found
}
/// The most songs and other sounds over one video.
pub const MOST_SONGS: usize = 8;
/// A song or any other sound file over a finished video.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Song {
    pub file: std::path::PathBuf,
    /// Seconds: where the song starts, and where it comes in.
    pub from: f32,
    pub at: f32,
    /// Percent, for the song and for the clip under it.
    pub level: u32,
    pub clip: u32,
    /// Seconds of fade at the end.
    pub fade: f32,
    /// Seconds it plays, or zero to go on to the end.
    #[serde(default)]
    pub long: f32,
}
impl Song {
    pub fn new(file: std::path::PathBuf) -> Self {
        Self {
            file,
            from: 0.,
            at: 0.,
            level: 80,
            clip: 60,
            fade: 1.,
            long: 0.,
        }
    }
    /// When it stops in a finished video of this length.
    pub fn end(&self, all: f64) -> f64 {
        if self.long > 0. {
            f64::from(self.at + self.long).min(all)
        } else {
            all
        }
    }
    pub fn fits(&self) -> bool {
        self.file.is_absolute()
            && (0.0..=36000.).contains(&self.from)
            && (0.0..=36000.).contains(&self.at)
            && self.level <= 200
            && self.clip <= 200
            && (0.0..=36000.).contains(&self.long)
            && (0.0..=10.).contains(&self.fade)
    }
}
/// How an ordinary picture becomes HDR.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lift {
    /// In percent. At zero only the kind of file is HDR.
    pub strength: u32,
    /// The brightest light in nits.
    pub peak: u32,
    /// Vesper's own way also where NVIDIA's RTX Video could do it.
    pub own: bool,
}
impl Default for Lift {
    fn default() -> Self {
        Self {
            strength: 100,
            peak: 1000,
            own: false,
        }
    }
}
impl Lift {
    pub const PEAKS: [u32; 3] = [400, 600, 1000];
    fn usual(&self) -> bool {
        *self == Self::default()
    }
    fn fits(&self) -> bool {
        self.strength <= 100 && Self::PEAKS.contains(&self.peak)
    }
}
/// The most cutouts in one video.
pub const MOST_CUTOUTS: usize = 4;
/// A part of the recording, such as a map or the score, that shows again
/// somewhere on the finished video.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Cutout {
    /// Left, top, width and height in the recording, from zero to one.
    pub area: [f32; 4],
    /// Its middle on the video in percent, and its width in percent of the
    /// longer side.
    pub x: f32,
    pub y: f32,
    pub size: f32,
    /// As round as it gets, for maps.
    pub round: bool,
    /// The recording is.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub upright: bool,
}
impl Default for Cutout {
    fn default() -> Self {
        Self {
            area: [0.72, 0.02, 0.26, 0.26],
            x: 50.,
            y: 14.,
            size: 30.,
            round: false,
            upright: false,
        }
    }
}
impl inputs::Floating for Cutout {
    fn spot(&mut self) -> [&mut f32; 3] {
        [&mut self.x, &mut self.y, &mut self.size]
    }
    fn where_to(&self) -> [f32; 3] {
        [self.x, self.y, self.size]
    }
    fn ratio(&self) -> f32 {
        self.area[2] / (self.area[3] * slope(self.upright))
    }
}
impl Cutout {
    /// The smallest part, in each direction.
    pub const LEAST: f32 = 0.05;
    pub fn fits(&self) -> bool {
        let [x, y, w, h] = self.area;
        let sides = Self::LEAST - 1e-4..=1.0001;
        x >= 0.
            && y >= 0.
            && sides.contains(&w)
            && sides.contains(&h)
            && x + w <= 1.0001
            && y + h <= 1.0001
            && (0.0..=100.).contains(&self.x)
            && (0.0..=100.).contains(&self.y)
            && inputs::SIZES.contains(&self.size)
    }
    /// How round its corners are at this size.
    pub fn corner(&self, w: f32, h: f32) -> f32 {
        w.min(h) * if self.round { 0.5 } else { 0.06 }
    }
}
/// The folder for copies made to be posted, inside the clip folder. Library
/// doesn't list what is in it.
pub const TIKTOK: &str = "TikTok";
/// How many lines a recording can have, or columns when it is upright.
pub const LINES: [u32; 4] = [720, 1080, 1440, 2160];
/// The picture of a recording. It is 16:9 or 9:16.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Frame {
    pub upright: bool,
    /// Pixels on its short side.
    pub lines: u32,
}
impl Default for Frame {
    fn default() -> Self {
        Self {
            upright: false,
            lines: 1080,
        }
    }
}
impl Frame {
    pub fn size(self) -> (i64, i64) {
        let (short, long) = (i64::from(self.lines), i64::from(self.lines) * 16 / 9);
        if self.upright {
            (short, long)
        } else {
            (long, short)
        }
    }
}
pub fn usual_lines() -> u32 {
    1080
}
pub fn is_usual(lines: &u32) -> bool {
    *lines == 1080
}
/// How high a recording is for its width.
pub fn slope(upright: bool) -> f32 {
    if upright { 16. / 9. } else { 9. / 16. }
}
/// How a finished video for sharing differs from the recording.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    /// wide, tall, square or portrait.
    pub shape: String,
    /// Fill the empty area with a soft copy instead of cropping.
    pub blurred: bool,
    pub height: u32,
    pub rate: u32,
    /// Largest file, or zero for no limit.
    pub megabytes: u32,
    /// Percent. 100 shows the largest area that fits the shape.
    pub zoom: u32,
    /// Where the kept area lies, from 0 to 100 percent.
    pub x: f32,
    pub y: f32,
    pub grade: grade::Grade,
    pub sharpen: i32,
    pub speed: u32,
    /// How long the shutter stays open, in percent of an output frame.
    pub blur: u32,
    /// Enlarge with RTX Video where the driver has it.
    pub rtx: bool,
    /// Smaller files at the same quality, which old devices cannot play.
    #[serde(default)]
    pub av1: bool,
    /// A short silent GIF instead of a video.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub gif: bool,
    /// Also make a copy whose frames all survive being posted on TikTok.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub post: bool,
    /// Ten bits, with lights brighter than white.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hdr: bool,
    #[serde(skip_serializing_if = "Lift::usual")]
    pub lift: Lift,
    pub caption: String,
    pub place: u32,
    /// Edits had a single song before there were several.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub song: Option<Song>,
    pub songs: Vec<Song>,
    /// Words and pictures over the video, the last on top.
    pub layers: Vec<Layer>,
    /// Keys and buttons over the video, when they were remembered.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keys: Option<inputs::Place>,
    /// The webcam over the video, when there was one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cam: Option<webcam::Place>,
    /// Fade out at the end.
    pub ending: bool,
    /// Parts of the game that show again somewhere else.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cutouts: Vec<Cutout>,
    /// Only this part of the recording, at this size. For drawing cutouts.
    #[serde(skip)]
    pub cut: Option<([f32; 4], (i64, i64))>,
    /// The recording is higher than wide. Belongs to the clip, not to the
    /// choices, like the next one.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub upright: bool,
    /// Pixels on the short side of the recording.
    #[serde(skip_serializing_if = "is_usual")]
    pub lines: u32,
    /// Everything over the picture is drawn in black. For light maps.
    #[serde(skip)]
    pub blank: bool,
}
impl Default for Look {
    fn default() -> Self {
        Self {
            shape: "wide".into(),
            blurred: false,
            height: 1080,
            rate: 60,
            megabytes: 0,
            zoom: 100,
            x: 50.,
            y: 50.,
            grade: grade::style("Original"),
            sharpen: 0,
            speed: 100,
            blur: 0,
            rtx: true,
            av1: false,
            gif: false,
            post: false,
            hdr: false,
            lift: Lift::default(),
            caption: String::new(),
            place: 88,
            song: None,
            songs: vec![],
            layers: vec![],
            keys: None,
            cam: None,
            ending: false,
            cutouts: vec![],
            cut: None,
            upright: false,
            lines: 1080,
            blank: false,
        }
    }
}
impl Look {
    /// The picture of the recording.
    pub fn frame(&self) -> Frame {
        Frame {
            upright: self.upright,
            lines: self.lines,
        }
    }
    pub fn ratio(&self) -> f32 {
        match self.shape.as_str() {
            "tall" => 9. / 16.,
            "square" => 1.,
            "portrait" => 0.8,
            _ => 16. / 9.,
        }
    }
    /// The part of the picture that is kept sharp: left, top, width and height
    /// from zero to one.
    pub fn window(&self) -> [f32; 4] {
        self.framed(self.ratio(), f32::from(self.blurred))
    }
    /// The same for a frame that is still changing shape. `whole` runs from
    /// zero, which fills the frame, to one, which keeps the full width.
    pub fn framed(&self, ratio: f32, whole: f32) -> [f32; 4] {
        let place = (self.zoom as f32, self.x, self.y);
        window(place, ratio, whole, slope(self.upright))
    }
    /// The same for one piece.
    pub fn shot(&self, shot: &Shot, ratio: f32, whole: f32) -> [f32; 4] {
        let close = shot.zoom > 100;
        let (x, y) = if close {
            (shot.x, shot.y)
        } else {
            (self.x, self.y)
        };
        let zoom = self.zoom as f32 * shot.zoom as f32 / 100.;
        window((zoom, x, y), ratio, whole, slope(self.upright))
    }
    /// Captions were a single line before there were layers.
    pub fn upgraded(mut self) -> Self {
        self.songs.extend(self.song.take());
        let caption = std::mem::take(&mut self.caption);
        if !caption.trim().is_empty() {
            self.layers.push(Layer {
                text: caption,
                y: self.place as f32,
                ..Layer::default()
            });
        }
        self
    }
    /// Move the kept area by a fraction of the picture.
    pub fn slide(&mut self, x: f32, y: f32) {
        let [_, _, w, h] = self.window();
        let moved = |at: f32, by: f32, size: f32| {
            if size > 0.999 {
                at
            } else {
                (at + by / (1. - size) * 100.).clamp(0., 100.)
            }
        };
        (self.x, self.y) = (moved(self.x, x, w), moved(self.y, y, h));
    }
    pub fn fits(&self) -> bool {
        ["wide", "tall", "square", "portrait"].contains(&self.shape.as_str())
            && LINES.contains(&self.height)
            && LINES.contains(&self.lines)
            && [30, 60, 120].contains(&self.rate)
            && self.megabytes <= 4000
            && self.lift.fits()
            && (100..=300).contains(&self.zoom)
            && (0.0..=100.).contains(&self.x)
            && (0.0..=100.).contains(&self.y)
            && self.grade.fits()
            && self.blur <= 200
            && (0..=100).contains(&self.sharpen)
            && (25..=200).contains(&self.speed)
            && self.place <= 100
            && self.song.as_ref().is_none_or(Song::fits)
            && self.songs.len() <= MOST_SONGS
            && self.songs.iter().all(Song::fits)
            && self.layers.len() <= layers::MOST
            && self.layers.iter().all(Layer::fits)
            && self.keys.as_ref().is_none_or(inputs::Place::fits)
            && self.cam.as_ref().is_none_or(webcam::Place::fits)
            && self.cutouts.len() <= MOST_CUTOUTS
            && self.cutouts.iter().all(Cutout::fits)
    }
}

/// The longest GIF, in seconds.
pub const GIF: f64 = 20.;
/// Seconds of fade at the end of a video.
pub const ENDING: f64 = 0.8;
/// The export worker accepts this many separate cuts.
pub const MOST_PIECES: usize = 64;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Edit {
    /// Kept source ranges in order. Each end is exclusive.
    pub spans: Vec<[i64; 2]>,
    pub sounds: Vec<Sound>,
    /// Fades by piece, then by sound track. Edits saved before fades have none.
    #[serde(default)]
    fades: Vec<Vec<Fade>>,
    /// How each piece plays. Edits saved before this have none.
    #[serde(default)]
    shots: Vec<Shot>,
    /// Keep the recorded picture packets and start cuts on keyframes.
    pub copy: bool,
    /// Render a finished video with `look` instead of a clip to edit again.
    #[serde(default)]
    pub share: bool,
    #[serde(default)]
    pub look: Look,
    /// Marked source frames, in order.
    #[serde(default)]
    pub markers: Vec<i64>,
}
impl Edit {
    pub fn new(frames: i64, names: &[String]) -> Self {
        Self {
            spans: vec![[0, frames]],
            sounds: names
                .iter()
                .map(|name| Sound {
                    name: name.clone(),
                    muted: false,
                    level: 100,
                })
                .collect(),
            fades: vec![vec![[0; 2]; names.len()]],
            shots: vec![Shot::default()],
            copy: false,
            share: false,
            look: Look::default(),
            markers: vec![],
        }
    }
    /// Add a marker, or remove the one within `near` frames.
    pub fn mark(&mut self, frame: i64, near: i64) {
        if let Some(i) = self.markers.iter().position(|m| (m - frame).abs() <= near) {
            self.markers.remove(i);
        } else if self.markers.len() < 200 {
            let i = self.markers.partition_point(|m| *m < frame);
            self.markers.insert(i, frame);
        }
    }
    /// Replace every piece and drop the fades.
    pub fn set_spans(&mut self, spans: Vec<[i64; 2]>) {
        self.fades = vec![vec![[0; 2]; self.sounds.len()]; spans.len()];
        self.shots = vec![Shot::default(); spans.len()];
        self.spans = spans;
    }
    /// The same edit on a longer recording, with what was added as its last
    /// piece. `names` are the tracks of the longer one.
    pub fn extended(mut self, from: i64, to: i64, names: &[String]) -> Option<Self> {
        if self.spans.len() >= MOST_PIECES || from >= to {
            return None;
        }
        self = self.renamed(names);
        self.spans.push([from, to]);
        self.fades.push(vec![[0; 2]; names.len()]);
        self.shots.push(Shot::default());
        self.fits(to, names).then_some(self)
    }
    /// The same edit where the recording has these tracks now. New ones play
    /// as they are.
    pub fn renamed(mut self, names: &[String]) -> Self {
        self = self.upgraded();
        if self.sounds.iter().map(|s| &s.name).eq(names) {
            return self;
        }
        let place: Vec<_> = names
            .iter()
            .map(|n| self.sounds.iter().position(|s| s.name == *n))
            .collect();
        for piece in &mut self.fades {
            *piece = place
                .iter()
                .map(|i| i.map_or([0; 2], |i| piece[i]))
                .collect();
        }
        for shot in &mut self.shots {
            let old = shot.loud;
            shot.loud = std::array::from_fn(|i| {
                let from = place.get(i).copied().flatten();
                from.and_then(|i| old.get(i)).copied().unwrap_or(100)
            });
        }
        self.sounds = names
            .iter()
            .zip(&place)
            .map(|(name, i)| match i {
                Some(i) => self.sounds[*i].clone(),
                None => Sound {
                    name: name.clone(),
                    muted: false,
                    level: 100,
                },
            })
            .collect();
        self
    }
    /// Give an edit saved before fades its empty ones.
    pub fn upgraded(mut self) -> Self {
        if self.fades.is_empty() {
            self.set_spans(self.spans.clone());
        }
        self.shots.resize(self.spans.len(), Shot::default());
        self.look = self.look.upgraded();
        self
    }
    /// Nothing about the sound or the pieces was changed.
    pub fn untouched(&self) -> bool {
        self.sounds.iter().all(|s| !s.muted && s.level == 100)
            && self.fades.iter().flatten().all(|f| *f == [0, 0])
            && self.shots.iter().all(|s| *s == Shot::default())
    }
    /// Saved edits are only used with a clip they fit.
    pub fn fits(&self, frames: i64, names: &[String]) -> bool {
        // Pieces can be in any order, and show the same moment again.
        let spans = &self.spans;
        !spans.is_empty()
            && spans.len() <= MOST_PIECES
            && (spans.iter()).all(|&[a, b]| 0 <= a && a < b && b <= frames)
            && self.sounds.iter().map(|s| &s.name).eq(names)
            && self.sounds.iter().all(|s| s.level <= 200)
            && self.look.fits()
            && (self.shots.is_empty() || self.shots.len() == self.spans.len())
            && self.shots.iter().all(Shot::fits)
            && self.markers.len() <= 200
            && self.markers.iter().all(|m| (0..frames).contains(m))
            && (self.fades.is_empty()
                || self.fades.len() == self.spans.len()
                    && self.fades.iter().all(|f| {
                        f.len() == self.sounds.len()
                            && f.iter().flatten().all(|n| (0..=frames).contains(n))
                    }))
    }
    /// The fades in effect. A trimmed piece can be shorter than its fades,
    /// which return when it grows again.
    pub fn fade(&self, piece: usize, track: usize) -> Fade {
        let [a, b] = self.spans[piece];
        let [rise, fall] = self.fades[piece][track];
        let rise = rise.min(b - a);
        [rise, fall.min(b - a - rise)]
    }
    /// Volumes of a track at the start of a piece and in the rest of it.
    pub fn swell(&self, piece: usize, track: usize) -> [f32; 2] {
        let own = self.shots[piece].volume(track);
        let glides = piece > 0 && self.joins(piece);
        [
            if glides {
                self.shots[piece - 1].volume(track)
            } else {
                own
            },
            own,
        ]
    }
    /// Set one fade. It stops at the other fade of the same piece.
    pub fn set_fade(&mut self, piece: usize, track: usize, end: bool, frames: i64) {
        let [a, b] = self.spans[piece];
        let mut fade = self.fade(piece, track);
        let other = fade[usize::from(!end)];
        fade[usize::from(end)] = frames.clamp(0, b - a - other);
        self.fades[piece][track] = fade;
    }
    /// How much of a track is left by its fades at a source position.
    pub fn faded(&self, piece: usize, track: usize, source: f64) -> f32 {
        let [a, b] = self.spans[piece];
        let [rise, fall] = self.fade(piece, track);
        let part = |from_edge: f64, length: i64| {
            if length > 0 {
                (from_edge / length as f64).clamp(0., 1.)
            } else {
                1.
            }
        };
        (part(source - a as f64, rise) * part(b as f64 - source, fall)) as f32
    }
    /// Playback gain of each track, matching the export. `heard` is zero for
    /// the Mix, or one more than a track. `weights` are the recorded Mix levels.
    pub fn gains(&self, weights: &[f32], heard: usize) -> Vec<f32> {
        let mixed = self.sounds.iter().filter(|s| !s.muted).count() > 1;
        self.sounds
            .iter()
            .enumerate()
            .map(|(i, s)| {
                if s.muted || (heard > 0 && heard != i + 1) {
                    return 0.;
                }
                let weight = if heard == 0 && mixed { weights[i] } else { 1. };
                weight * s.level as f32 / 100.
            })
            .collect()
    }
    pub fn len(&self) -> i64 {
        self.spans.iter().map(|s| s[1] - s[0]).sum()
    }
    /// The piece holding an edit frame, and that frame in the source.
    pub fn source(&self, at: i64) -> (usize, i64) {
        let mut left = at.clamp(0, self.len() - 1);
        for (i, &[a, b]) in self.spans.iter().enumerate() {
            if left < b - a {
                return (i, a + left);
            }
            left -= b - a;
        }
        unreachable!("the frame is inside the edit")
    }
    /// Where a source position lies in the edit. Removed ones move to the next
    /// kept frame, or to the last one.
    pub fn place(&self, source: f64) -> f64 {
        let (mut before, mut next) = (0., None);
        for &[a, b] in &self.spans {
            let (a, b) = (a as f64, b as f64);
            if a <= source && source < b {
                return before + source - a;
            }
            if source < a && next.is_none_or(|(from, _)| a < from) {
                next = Some((a, before));
            }
            before += b - a;
        }
        next.map_or(before - 1., |(_, at)| at)
    }
    /// The same for a moment that can be there more than once. `near` is the
    /// piece on screen, which goes first.
    pub fn place_in(&self, source: f64, near: Option<usize>) -> f64 {
        if let Some(i) = near
            && let Some(&[a, b]) = self.spans.get(i)
            && a as f64 <= source
            && source < b as f64
        {
            return self.begins(i) as f64 + source - a as f64;
        }
        self.place(source)
    }
    /// The first edit frame of a piece.
    pub fn begins(&self, piece: usize) -> i64 {
        self.spans[..piece].iter().map(|[a, b]| b - a).sum()
    }
    /// The piece that shows a source frame, `near` before any other.
    pub fn holder_in(&self, source: i64, near: Option<usize>) -> Option<usize> {
        near.filter(|&i| (self.spans.get(i)).is_some_and(|&[a, b]| a <= source && source < b))
            .or_else(|| self.holder(source))
    }
    /// The piece that shows a source frame.
    pub fn holder(&self, source: i64) -> Option<usize> {
        (self.spans.iter()).position(|&[a, b]| a <= source && source < b)
    }
    pub fn keeps(&self, source: i64) -> bool {
        self.holder(source).is_some()
    }
    /// Take a piece out and put it back in another place, with its fades,
    /// speed, zoom and entrance.
    pub fn carry(&mut self, from: usize, to: usize) -> bool {
        let count = self.spans.len();
        if from == to || from >= count || to >= count {
            return false;
        }
        let span = self.spans.remove(from);
        self.spans.insert(to, span);
        let fades = self.fades.remove(from);
        self.fades.insert(to, fades);
        let shot = self.shots.remove(from);
        self.shots.insert(to, shot);
        true
    }
    /// How far a piece can grow before it meets another one in the recording,
    /// wherever that one is on the timeline.
    fn reach(&self, index: usize, frames: i64) -> [i64; 2] {
        let [a, b] = self.spans[index];
        let low = self.spans.iter().map(|s| s[1]).filter(|e| *e <= a).max();
        let high = self.spans.iter().map(|s| s[0]).filter(|s| *s >= b).min();
        [low.unwrap_or(0), high.unwrap_or(frames)]
    }
    pub fn split(&mut self, at: i64) -> bool {
        let (i, frame) = self.source(at);
        let [a, b] = self.spans[i];
        if frame == a || self.spans.len() >= MOST_PIECES {
            return false;
        }
        self.spans[i] = [a, frame];
        self.spans.insert(i + 1, [frame, b]);
        // The outer edges keep their fades and the new ones have none.
        let mut right = self.fades[i].clone();
        for (left, right) in self.fades[i].iter_mut().zip(&mut right) {
            left[1] = 0;
            right[0] = 0;
        }
        self.fades.insert(i + 1, right);
        let shot = Shot {
            enter: Enter::Cut,
            punch: false,
            shake: false,
            hold: 0,
            ..self.shots[i]
        };
        self.shots.insert(i + 1, shot);
        true
    }
    /// Slow down around a frame, and speed up on both sides of it. Gives the
    /// piece that holds the moment, or nothing where there is no room.
    pub fn ramp(&mut self, at: i64, fps: u32) -> Option<usize> {
        // Seconds of the recording around the moment, and their speeds.
        const STEPS: [(f64, u32); 7] = [
            (-0.95, 250),
            (-0.6, 175),
            (-0.35, 100),
            (-0.18, 30),
            (0.22, 100),
            (0.4, 175),
            (0.65, 250),
        ];
        const END: f64 = 1.;
        let (piece, moment) = self.source(at);
        let [a, b] = self.spans[piece];
        let shot = self.shots[piece];
        let frame = |seconds: f64| moment + (seconds * f64::from(fps)).round() as i64;
        if self.spans.len() + STEPS.len() > MOST_PIECES || frame(-0.4) <= a || frame(0.45) >= b {
            return None;
        }
        let start = self.begins(piece);
        let mut found = piece;
        let marks = STEPS.iter().copied().chain([(END, 0)]);
        for (seconds, speed) in marks {
            let mark = frame(seconds);
            if mark >= b {
                break;
            }
            // Clips that begin close to the moment lose the first steps.
            if mark > a {
                self.split(start + mark - a);
            }
            let here = self.source(start + (mark - a).max(0)).0;
            let own = if speed == 0 { shot.speed } else { speed };
            self.shots[here].speed = own;
            if speed == 30 {
                found = here;
            }
        }
        self.share = true;
        Some(found)
    }
    /// Show the moment that ends at an edit frame once more, slowly, before
    /// the video goes on. Gives the new piece, or nothing without room.
    pub fn again(&mut self, at: i64, fps: u32) -> Option<usize> {
        let fps = i64::from(fps);
        let (piece, frame) = self.source(at);
        let [a, b] = self.spans[piece];
        // A piece of a few frames would only flicker.
        let near = fps / 4;
        let end = if b - frame < near { b } else { frame };
        let from = (end - fps * 3 / 2).max(a);
        if end - from < near || self.spans.len() + 2 > MOST_PIECES {
            return None;
        }
        if end < b {
            self.split(at);
        }
        let shot = Shot {
            speed: 40,
            enter: Enter::White,
            punch: false,
            shake: false,
            hold: 0,
            ..self.shots[piece]
        };
        self.insert(
            piece + 1,
            [from, end],
            vec![[0; 2]; self.sounds.len()],
            shot,
        );
        self.share = true;
        Some(piece + 1)
    }
    /// Put a copy of a piece right after it.
    pub fn double(&mut self, piece: usize) -> bool {
        let room = self.spans.len() < MOST_PIECES;
        if room {
            let (fades, shot) = (self.fades[piece].clone(), self.shots[piece]);
            self.insert(piece + 1, self.spans[piece], fades, shot);
        }
        room
    }
    fn insert(&mut self, at: usize, span: [i64; 2], fades: Vec<Fade>, shot: Shot) {
        self.spans.insert(at, span);
        self.fades.insert(at, fades);
        self.shots.insert(at, shot);
    }
    /// Remove a piece and close the gap.
    pub fn remove(&mut self, index: usize) -> bool {
        if self.spans.len() < 2 {
            return false;
        }
        self.spans.remove(index);
        self.fades.remove(index);
        self.shots.remove(index);
        true
    }
    /// Drop everything before an edit frame.
    pub fn start_at(&mut self, at: i64) {
        let (i, frame) = self.source(at);
        self.spans.drain(..i);
        self.fades.drain(..i);
        self.shots.drain(..i);
        self.spans[0][0] = frame;
    }
    /// Drop everything after an edit frame.
    pub fn end_at(&mut self, at: i64) {
        let (i, frame) = self.source(at);
        self.spans.truncate(i + 1);
        self.fades.truncate(i + 1);
        self.shots.truncate(i + 1);
        self.spans[i][1] = frame + 1;
    }
    /// Move one edge of a piece without crossing its neighbours.
    pub fn trim(&mut self, index: usize, end: bool, source: i64, frames: i64) {
        let [low, high] = self.reach(index, frames);
        let span = &mut self.spans[index];
        if end {
            span[1] = source.clamp(span[0] + 1, high);
        } else {
            span[0] = source.clamp(low, span[1] - 1);
        }
    }
    /// The ranges to export. A split alone is not a cut.
    pub fn cuts(&self) -> Vec<[i64; 2]> {
        joined(self.spans.iter().map(|&s| (s, s[0])))
    }
    /// The ranges to export when every cut must start on a keyframe.
    pub fn copied(&self, keys: &[i64]) -> Vec<[i64; 2]> {
        joined(self.spans.iter().map(|&[a, b]| ([keyframe(keys, a), b], a)))
    }
    pub fn shot(&self, piece: usize) -> &Shot {
        &self.shots[piece]
    }
    pub fn shot_mut(&mut self, piece: usize) -> &mut Shot {
        &mut self.shots[piece]
    }
    /// The finished video's time for every edit frame.
    pub fn pace(&self, fps: u32) -> Pace {
        let speeds = self.spans.iter().zip(&self.shots);
        let (all, share) = (self.look.speed, self.share);
        Pace::new(
            speeds.map(|([a, b], s)| {
                let (speed, still) = if share {
                    (s.speed, s.still())
                } else {
                    (100, 0.)
                };
                (b - a, speed, still)
            }),
            if share { all } else { 100 },
            f64::from(fps),
        )
    }
    /// Seconds for which a piece stands still before it plays.
    pub fn still(&self, piece: usize) -> f64 {
        self.shots
            .get(piece)
            .filter(|_| self.share)
            .map_or(0., Shot::still)
    }
    /// How fast a piece plays in the result.
    pub fn speed(&self, piece: usize) -> f64 {
        if self.share {
            f64::from(self.look.speed * self.shots[piece].speed) / 10000.
        } else {
            1.
        }
    }
    /// Whether a piece goes on from the one before it.
    pub fn joins(&self, piece: usize) -> bool {
        piece > 0 && self.spans[piece - 1][1] == self.spans[piece][0]
    }
    /// The kept area at an edit frame, with zooms on their way.
    pub fn framing(&self, at: f64, pace: &Pace, ratio: f32, whole: f32) -> [f32; 4] {
        let i = self.source(at as i64).0;
        let here = self.look.shot(&self.shots[i], ratio, whole);
        let time = pace.seconds(at) - pace.start(i);
        let mut view = here;
        if time < GLIDE && self.joins(i) {
            let from = self.look.shot(&self.shots[i - 1], ratio, whole);
            let t = ease(time / GLIDE) as f32;
            view = std::array::from_fn(|k| from[k] + (here[k] - from[k]) * t);
        }
        if self.shots[i].kicks() {
            view = kick(&self.shots[i], view.map(f64::from), time).map(|v| v as f32);
        }
        view
    }
    /// The colour over the picture where pieces meet, and how much of it.
    pub fn cover(&self, at: f64, pace: &Pace) -> Option<(Enter, f32)> {
        let now = pace.seconds(at);
        let mut most = None;
        for (i, shot) in self.shots.iter().enumerate() {
            let (before, after) = shot.enter.times();
            let by = now - pace.start(i);
            let part = if after == 0. {
                0.
            } else if by >= 0. {
                1. - by / after
            } else if i > 0 {
                1. + by / before
            } else {
                0.
            };
            if part > most.map_or(0., |(_, p)| p) {
                most = Some((shot.enter, part));
            }
        }
        most.map(|(enter, part)| (enter, part.clamp(0., 1.) as f32))
    }
    /// How much of the piece before still lies over a blended one.
    pub fn blend(&self, at: f64, pace: &Pace) -> f32 {
        let i = self.source(at as i64).0;
        // Moving and standing still at once would not match the export.
        let still = self.shots[i].hold > 0;
        if i == 0 || still || self.shots[i].enter != Enter::Blend || self.joins(i) {
            return 0.;
        }
        let since = pace.seconds(at) - pace.start(i);
        (1. - since / BLEND).clamp(0., 1.) as f32
    }
    /// How dark the end of the video is.
    pub fn dusk(&self, at: f64, pace: &Pace) -> f32 {
        let left = pace.length() - pace.seconds(at);
        if self.look.ending {
            (1. - left / ENDING).clamp(0., 1.) as f32
        } else {
            0.
        }
    }
    /// End every piece on the nearest of these finished seconds.
    pub fn follow_beats(&mut self, beats: &[f64], fps: u32, frames: i64) {
        let mut time = 0.;
        for i in 0..self.spans.len() {
            let rate = f64::from(fps) * self.speed(i);
            let [a, b] = self.spans[i];
            let most = self.reach(i, frames)[1];
            let end = time + (b - a) as f64 / rate;
            let reach = time + (most - a) as f64 / rate;
            let near = (beats.iter())
                .filter(|t| **t >= time + 0.2 && **t <= reach + 1e-6)
                .min_by(|x, y| (**x - end).abs().total_cmp(&(**y - end).abs()));
            if let Some(beat) = near {
                let length = ((beat - time) * rate).round() as i64;
                self.spans[i][1] = (a + length).clamp(a + 1, most);
            }
            let [a, b] = self.spans[i];
            time += (b - a) as f64 / rate;
        }
    }
    /// Every piece with its fades, or nothing when there are none. `keys` are
    /// given when cuts move back to keyframes. The added sound joins the fade
    /// in, so it cannot play at full level before the fade starts.
    pub fn parts(&self, keys: Option<&[i64]>) -> Vec<Part> {
        let mut last = [0; 2];
        let parts: Vec<_> = self
            .spans
            .iter()
            .enumerate()
            .map(|(i, &[a, b])| {
                let mut start = keys.map_or(a, |k| keyframe(k, a));
                // Going back to a keyframe must not repeat the piece before.
                if a >= last[1] && (last[0]..last[1]).contains(&start) {
                    start = last[1];
                }
                last = [start, b];
                let fades = (0..self.sounds.len())
                    .map(|track| {
                        let [rise, fall] = self.fade(i, track);
                        [if rise > 0 { rise + a - start } else { 0 }, fall]
                    })
                    .collect();
                let shot = if self.share && keys.is_none() {
                    self.shots[i]
                } else {
                    Shot {
                        loud: self.shots[i].loud,
                        ..Shot::default()
                    }
                };
                Part {
                    span: [start, b],
                    fades,
                    shot,
                }
            })
            .collect();
        let any = (parts.iter()).any(|p| !p.shot.usual() || p.fades.iter().any(|f| *f != [0; 2]));
        if any { parts } else { vec![] }
    }
}
/// The last keyframe at or before a frame.
fn keyframe(keys: &[i64], frame: i64) -> i64 {
    let after = keys.partition_point(|&k| k <= frame);
    after.checked_sub(1).map_or(0, |i| keys[i])
}
/// Ranges, each with the frame where its piece really begins. One that only
/// reaches back into the range before it belongs to that one.
fn joined(spans: impl Iterator<Item = ([i64; 2], i64)>) -> Vec<[i64; 2]> {
    let mut out: Vec<[i64; 2]> = vec![];
    for ([a, b], own) in spans {
        match out.last_mut() {
            Some(last) if own >= last[1] && (last[0]..=last[1]).contains(&a) => last[1] = b,
            _ => out.push([a, b]),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pieces_can_change_places() {
        let mut e = Edit::new(1000, &["Game".to_string()]);
        e.set_spans(vec![[0, 100], [100, 300], [500, 600]]);
        e.set_fade(2, 0, true, 40);
        e.shot_mut(2).speed = 50;
        assert!(e.carry(2, 0) && !e.carry(1, 1) && !e.carry(0, 3));
        assert_eq!(e.spans, [[500, 600], [0, 100], [100, 300]]);
        assert_eq!((e.fade(0, 0), e.shot(0).speed), ([0, 40], 50));
        assert!(e.fits(1000, &["Game".to_string()]));
        // The same frame is found in both directions.
        for at in [0, 99, 100, 250, 399] {
            assert_eq!(e.place(e.source(at).1 as f64), at as f64);
        }
        // Removed frames go to the next kept one of the recording.
        assert_eq!((e.place(400.), e.place(900.)), (0., 399.));
        assert_eq!(e.cuts(), [[500, 600], [0, 300]]);
        assert_eq!((e.joins(1), e.joins(2)), (false, true));
        // Edges stop at what is next in the recording, not on the timeline.
        e.trim(0, false, 0, 1000);
        assert_eq!(e.spans[0], [300, 600]);
        e.trim(0, true, 5000, 1000);
        assert_eq!(e.spans[0], [300, 1000]);
        e.trim(2, true, 5000, 1000);
        assert_eq!(e.spans[2], [100, 300]);
        // Fast copy goes back to keyframes for each piece alone.
        e.set_spans(vec![[500, 600], [110, 300], [310, 400]]);
        let keys: Vec<i64> = (0..10).map(|k| k * 120).collect();
        assert_eq!(e.copied(&keys), [[480, 600], [0, 400]]);
        e.set_fade(0, 0, false, 10);
        let spans: Vec<_> = e.parts(Some(&keys)).iter().map(|p| p.span).collect();
        assert_eq!(spans, [[480, 600], [0, 300], [300, 400]]);
    }
    #[test]
    fn a_longer_recording_keeps_the_edit_and_adds_a_piece() {
        let names = |list: &[&str]| list.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        let mut e = Edit::new(600, &names(&["Mic"]));
        e.set_spans(vec![[0, 100], [200, 500]]);
        e.set_fade(1, 0, false, 30);
        e.sounds[0].level = 60;
        let longer = names(&["Game", "Mic"]);
        e.shot_mut(1).loud[0] = 40;
        let more = e.clone().extended(600, 900, &longer).unwrap();
        assert_eq!(more.shot(1).loud, [100, 40, 100, 100]);
        assert_eq!(more.spans, [[0, 100], [200, 500], [600, 900]]);
        assert_eq!((more.sounds[0].level, more.sounds[1].level), (100, 60));
        assert_eq!((more.fade(1, 0), more.fade(1, 1)), ([0, 0], [30, 0]));
        assert!(e.extended(900, 900, &longer).is_none());
    }
    fn edit(spans: &[[i64; 2]]) -> Edit {
        let mut e = Edit::new(1000, &["Game".to_owned(), "Mic".to_owned()]);
        e.set_spans(spans.to_vec());
        e
    }
    #[test]
    fn a_saved_song_becomes_the_first_of_several() {
        let song = Song::new("C:/a.mp3".into());
        let old = Look {
            song: Some(song.clone()),
            ..Look::default()
        };
        let mut look = old.upgraded();
        assert_eq!((look.songs.as_slice(), &look.song), (&[song][..], &None));
        assert_eq!((look.songs[0].end(9.), look.fits()), (9., true));
        look.songs[0].at = 2.;
        look.songs[0].long = 3.;
        assert_eq!((look.songs[0].end(9.), look.songs[0].end(4.)), (5., 4.));
        look.songs = vec![look.songs[0].clone(); MOST_SONGS + 1];
        assert!(!look.fits());
    }
    #[test]
    fn a_still_frame_takes_time_but_no_frames() {
        let mut e = edit(&[[0, 100], [100, 300]]);
        e.share = true;
        e.shot_mut(1).hold = 15;
        e.shot_mut(1).speed = 200;
        let pace = e.pace(100);
        assert_eq!((e.len(), pace.length()), (300, 1. + 1.5 + 1.));
        assert_eq!((pace.start(1), pace.seconds(100.)), (1., 2.5));
        assert_eq!((pace.frame(1.7), pace.frame(3.)), (100., 200.));
        // While playback waits, time still goes on.
        assert_eq!(e.pace(100).waiting(0.5).seconds(100.), 2.);
        // Neither half of a split piece repeats what the first one began with.
        assert!(e.split(200) && e.shots[2].hold == 0 && e.shots[2].speed == 200);
        e.share = false;
        assert_eq!(e.pace(100).length(), 3.);
    }
    #[test]
    fn a_kick_stays_inside_the_view_and_ends() {
        let view = [0.1, 0.2, 0.5, 0.6];
        for (punch, shake) in [(true, false), (false, true), (true, true)] {
            let shot = Shot {
                punch,
                shake,
                ..Shot::default()
            };
            let mut closest = 1_f64;
            for i in 0..1200 {
                let [x, y, w, h] = kick(&shot, view, f64::from(i) / 1000.);
                assert!(x >= 0.1 - 1e-9 && x + w <= 0.6 + 1e-9, "{i}");
                assert!(y >= 0.2 - 1e-9 && y + h <= 0.8 + 1e-9, "{i}");
                closest = closest.min(w / 0.5);
            }
            assert!(closest < 0.96);
            assert_eq!(kick(&shot, view, 0.95), view);
        }
    }
    #[test]
    fn volumes_belong_to_a_piece_and_glide_where_nothing_is_cut() {
        let mut e = edit(&[[0, 400], [400, 700], [800, 1000]]);
        e.shot_mut(1).loud[1] = 50;
        // They count for an exact copy too, unlike speed and zoom.
        e.shot_mut(1).speed = 200;
        let parts = e.parts(None);
        assert_eq!((parts[1].shot.volume(1), parts[1].shot.speed), (0.5, 100));
        assert_eq!((e.swell(1, 1), e.swell(2, 1)), ([1., 0.5], [1., 1.]));
        assert_eq!(e.swell(1, 0), [1., 1.]);
        // Both halves of a split piece keep the volume.
        assert!(e.split(500));
        assert_eq!(e.swell(2, 1), [0.5, 0.5]);
        e.shot_mut(0).loud[0] = 201;
        assert!(!e.fits(1000, &["Game".into(), "Mic".into()]));
        // Saved without a word where nothing changed.
        let text = serde_json::to_string(&Shot::default()).unwrap();
        assert!(!text.contains("loud"));
    }
    #[test]
    fn fades_stay_with_their_edges() {
        let mut e = edit(&[[0, 1000]]);
        assert!(e.parts(None).is_empty());
        e.set_fade(0, 0, false, 100);
        e.set_fade(0, 0, true, 200);
        assert_eq!((e.fade(0, 0), e.fade(0, 1)), ([100, 200], [0, 0]));
        assert_eq!(e.faded(0, 0, 50.), 0.5);
        assert_eq!(e.faded(0, 0, 500.), 1.);
        assert_eq!(e.faded(0, 0, 900.), 0.5);
        assert!(e.split(400));
        assert_eq!((e.fade(0, 0), e.fade(1, 0)), ([100, 0], [0, 200]));
        // A short piece shortens the fade, which returns with its length.
        e.trim(1, false, 950, 1000);
        assert_eq!(e.fade(1, 0), [0, 50]);
        e.trim(1, false, 400, 1000);
        assert_eq!(e.fade(1, 0), [0, 200]);
        // The two fades of a piece never overlap.
        e.set_fade(1, 0, false, 5000);
        assert_eq!(e.fade(1, 0), [400, 200]);
        assert!(e.remove(0));
        assert_eq!(e.fade(0, 0), [400, 200]);
        e.set_spans(vec![[0, 10], [20, 30]]);
        assert!(e.parts(None).is_empty() && e.fits(1000, &["Game".into(), "Mic".into()]));
    }
    #[test]
    fn copied_starts_are_part_of_the_fade() {
        let keys = [0, 120, 240];
        let mut e = edit(&[[0, 100], [150, 200], [210, 300]]);
        e.set_fade(1, 1, false, 20);
        e.set_fade(2, 0, false, 30);
        let spans = |parts: Vec<Part>| parts.iter().map(|p| p.span).collect::<Vec<_>>();
        assert_eq!(spans(e.parts(None)), e.spans);
        let parts = e.parts(Some(&keys));
        assert_eq!(parts[1].fades, [[0, 0], [50, 0]]);
        // The third start would reach back into the second piece.
        assert_eq!(parts[2].span, [200, 300]);
        assert_eq!(parts[2].fades, [[40, 0], [0, 0]]);
        assert_eq!(
            joined(spans(parts).into_iter().map(|s| (s, s[0]))),
            e.copied(&keys)
        );
    }
    #[test]
    fn playback_gains_follow_the_export() {
        let mut e = edit(&[[0, 10]]);
        assert_eq!(e.gains(&[1., 0.4], 0), [1., 0.4]);
        e.sounds[1].level = 150;
        assert_eq!(e.gains(&[1., 0.5], 0), [1., 0.75]);
        assert_eq!(e.gains(&[1., 0.5], 2), [0., 1.5]);
        // One remaining track is exported by itself, not at its Mix level.
        e.sounds[0].muted = true;
        assert_eq!(e.gains(&[1., 0.5], 0), [0., 1.5]);
        assert_eq!(e.gains(&[1., 0.5], 1), [0., 0.]);
    }
    #[test]
    fn the_kept_area_stays_inside_the_picture() {
        let mut look = Look::default();
        assert_eq!(look.window(), [0., 0., 1., 1.]);
        look.slide(0.3, 0.3);
        assert_eq!((look.x, look.y), (50., 50.));
        look.shape = "tall".into();
        let [left, _, w, h] = look.window();
        assert!((w * 16. / 9. / h - 9. / 16.).abs() < 1e-5 && (left + w / 2. - 0.5).abs() < 1e-5);
        look.slide(-0.1, 0.);
        assert!((look.window()[0] - (left - 0.1)).abs() < 1e-5);
        look.slide(-5., 0.);
        assert_eq!(look.window()[0], 0.);
        look.blurred = true;
        assert_eq!(look.window()[2], 1.);
        look.zoom = 200;
        look.slide(5., 5.);
        assert_eq!(look.window(), [0.5, 0.5, 0.5, 0.5]);
        assert!(look.fits());
        look.zoom = 50;
        assert!(!look.fits());
    }
    #[test]
    fn markers_toggle_and_stay_in_order() {
        let mut e = edit(&[[0, 1000]]);
        for at in [500, 100, 900, 503] {
            e.mark(at, 5);
        }
        assert_eq!(e.markers, [100, 900]);
        assert!(e.fits(1000, &["Game".into(), "Mic".into()]));
        assert!(!e.fits(900, &["Game".into(), "Mic".into()]));
    }
    #[test]
    fn edits_saved_before_fades_still_open() {
        let names = ["Game".to_owned()];
        let old = r#"{"spans":[[0,5],[7,9]],"sounds":[{"name":"Game","muted":false,"level":80}],"copy":true}"#;
        let e: Edit = serde_json::from_str(old).unwrap();
        assert!(e.fits(9, &names));
        let e = e.upgraded();
        assert!(e.fits(9, &names) && e.fade(1, 0) == [0, 0] && e.parts(None).is_empty());
    }
    #[test]
    fn frames_map_between_the_edit_and_its_source() {
        let e = edit(&[[10, 20], [50, 60]]);
        assert_eq!(e.len(), 20);
        assert_eq!(e.source(0), (0, 10));
        assert_eq!(e.source(9), (0, 19));
        assert_eq!(e.source(10), (1, 50));
        assert_eq!(e.source(99), (1, 59));
        for at in 0..20 {
            assert_eq!(e.place(e.source(at).1 as f64), at as f64);
        }
        // Removed frames move to the next kept one.
        assert_eq!(e.place(0.), 0.);
        assert_eq!(e.place(30.), 10.);
        assert_eq!(e.place(900.), 19.);
        assert!(e.keeps(19) && !e.keeps(20) && !e.keeps(49));
    }
    #[test]
    fn a_moment_can_be_shown_again() {
        let names = ["Game".to_owned(), "Mic".to_owned()];
        let mut e = edit(&[[0, 900]]);
        e.set_fade(0, 0, true, 60);
        assert_eq!(e.again(600, 120), Some(1));
        assert_eq!(e.spans, [[0, 600], [420, 600], [600, 900]]);
        assert_eq!((e.shot(1).speed, e.shot(1).enter), (40, Enter::White));
        assert_eq!(
            (e.fade(0, 0), e.fade(1, 0), e.fade(2, 0)),
            ([0; 2], [0; 2], [0, 60])
        );
        assert!(e.fits(1000, &names) && e.share);
        // The same frame is in two places. The piece on screen decides.
        assert_eq!((e.place(500.), e.place_in(500., Some(1))), (500., 680.));
        assert_eq!((e.place_in(700., Some(1)), e.begins(2)), (880., 780));
        assert_eq!(
            (e.holder_in(500, Some(1)), e.holder_in(500, None)),
            (Some(1), Some(0))
        );
        for at in [0, 599, 600, 779, 780, 1079] {
            let (piece, frame) = e.source(at);
            assert_eq!(e.place_in(frame as f64, Some(piece)), at as f64);
        }
        // The export keeps both, and joins only what really goes on.
        assert_eq!(e.cuts(), [[0, 600], [420, 900]]);
        let spans: Vec<_> = e.parts(None).iter().map(|p| p.span).collect();
        assert_eq!(spans, e.spans);
        let keys: Vec<i64> = (0..10).map(|k| k * 120).collect();
        assert_eq!(e.copied(&keys), [[0, 600], [360, 900]]);
        // At the very end nothing follows, and at the start nothing came before.
        let mut e = edit(&[[0, 900]]);
        assert_eq!((e.again(895, 120), e.spans.len()), (Some(1), 2));
        assert_eq!(e.spans[1], [720, 900]);
        let mut e = edit(&[[0, 900]]);
        assert_eq!((e.again(10, 120), e.spans.len()), (None, 1));
        assert!(e.double(0));
        assert_eq!(
            (e.spans.as_slice(), e.cuts().len()),
            (&[[0, 900]; 2][..], 2)
        );
    }
    #[test]
    fn a_ramp_is_slow_only_at_the_moment() {
        let mut e = edit(&[[1000, 1600]]);
        assert_eq!(e.ramp(300, 120), Some(4));
        let speeds: Vec<_> = e.shots.iter().map(|s| s.speed).collect();
        assert_eq!(speeds, [100, 250, 175, 100, 30, 100, 175, 250, 100]);
        // Nothing is lost, and the moment is in the slow piece.
        assert_eq!((e.cuts(), e.len()), (vec![[1000, 1600]], 600));
        assert!(e.spans[4][0] < 1300 && 1300 < e.spans[4][1]);
        // Close to the start there are fewer steps, and none without room.
        let mut e = edit(&[[1000, 1600]]);
        assert_eq!(e.ramp(60, 120), Some(2));
        assert_eq!(e.shots[0].speed, 175);
        let mut e = edit(&[[1000, 1600]]);
        assert_eq!((e.ramp(10, 120), e.spans.len()), (None, 1));
    }
    #[test]
    fn split_and_delete_close_the_gap() {
        let mut e = edit(&[[0, 1000]]);
        assert!(!e.split(0) && !e.remove(0));
        assert!(e.split(300) && e.split(600));
        assert!(!e.split(300));
        // Splitting alone changes nothing in the result.
        assert_eq!(e.cuts(), [[0, 1000]]);
        assert!(e.remove(1));
        assert_eq!(e.cuts(), [[0, 300], [600, 1000]]);
        assert_eq!(e.len(), 700);
    }
    #[test]
    fn trimming_never_crosses_a_neighbour() {
        let mut e = edit(&[[100, 200], [300, 400]]);
        e.trim(1, false, 50, 1000);
        assert_eq!(e.spans[1], [200, 400]);
        e.trim(1, false, 900, 1000);
        assert_eq!(e.spans[1], [399, 400]);
        e.trim(0, true, 900, 1000);
        assert_eq!(e.spans[0], [100, 399]);
        e.trim(1, true, 5000, 1000);
        assert_eq!(e.spans[1], [399, 1000]);
        let mut e = edit(&[[0, 100], [200, 300], [400, 500]]);
        e.start_at(150);
        assert_eq!(e.spans, [[250, 300], [400, 500]]);
        e.end_at(9);
        assert_eq!(e.spans, [[250, 260]]);
    }
    #[test]
    fn copying_extends_starts_back_to_keyframes() {
        let keys = [0, 120, 240, 360];
        assert_eq!(edit(&[[130, 300]]).copied(&keys), [[120, 300]]);
        assert_eq!(edit(&[[120, 300]]).copied(&keys), [[120, 300]]);
        // An extended start can meet the piece before it.
        let e = edit(&[[0, 130], [200, 300]]);
        assert_eq!(e.copied(&keys), [[0, 300]]);
        assert_eq!(
            edit(&[[0, 100], [250, 300]]).copied(&keys),
            [[0, 100], [240, 300]]
        );
    }
    #[test]
    fn pieces_keep_their_own_pace() {
        let mut e = edit(&[[0, 1000]]);
        assert!(e.split(200) && e.split(400));
        e.shot_mut(1).speed = 50;
        e.shot_mut(1).zoom = 200;
        // Only a finished video plays pieces differently.
        assert_eq!(e.pace(100).length(), 10.);
        assert!(e.parts(None).is_empty());
        e.share = true;
        let pace = e.pace(100);
        assert_eq!(pace.length(), 12.);
        for (frame, second) in [(0., 0.), (200., 2.), (300., 4.), (400., 6.), (1000., 12.)] {
            assert_eq!(pace.seconds(frame), second);
            assert_eq!(pace.frame(second), frame);
        }
        // The zoom glides in, because nothing was removed there.
        let width = |e: &Edit, at| e.framing(at, &pace, 16. / 9., 0.)[2];
        assert_eq!((width(&e, 199.), width(&e, 200.)), (1., 1.));
        assert!((width(&e, 300.) - 0.5).abs() < 1e-6);
        assert!((0.5..1.0).contains(&width(&e, 208.)));
        e.trim(1, false, 210, 1000);
        assert!((width(&e, 200.) - 0.5).abs() < 1e-6);
        // A split keeps the pace on both sides, but not the way in.
        e.shot_mut(1).enter = Enter::White;
        assert!(e.split(300));
        assert_eq!((e.shot(2).speed, e.shot(2).enter), (50, Enter::Cut));
        assert_eq!(e.parts(None).len(), 4);
        let pace = e.pace(100);
        assert_eq!(e.cover(200., &pace), Some((Enter::White, 1.)));
        // A blend needs a cut before it.
        let mut b = Edit::new(1000, &[]);
        b.set_spans(vec![[0, 120], [240, 480], [480, 600]]);
        (b.shot_mut(1).enter, b.shot_mut(2).enter) = (Enter::Blend, Enter::Blend);
        b.share = true;
        let own = b.pace(120);
        let blends = [119., 120., 150., 180., 361.].map(|at| b.blend(at, &own));
        assert_eq!(blends, [0., 1., 0.5, 0., 0.]);
        assert_eq!(e.cover(100., &pace), None);
        assert!(e.remove(1) && e.shots.len() == 3 && e.fits(1000, &["Game".into(), "Mic".into()]));
    }
    #[test]
    fn cuts_land_on_beats() {
        let mut e = edit(&[[0, 130], [200, 290], [400, 420]]);
        e.share = true;
        e.shot_mut(1).speed = 50;
        let beats: Vec<f64> = (0..20).map(|i| f64::from(i) * 0.5).collect();
        e.follow_beats(&beats, 100, 1000);
        // The slow piece takes twice as long. Tiny pieces grow to one beat.
        assert_eq!(e.spans, [[0, 150], [200, 300], [400, 450]]);
        e.follow_beats(&[], 100, 1000);
        assert_eq!(e.spans[0], [0, 150]);
    }
    #[test]
    fn layers_follow_their_source_frames() {
        let spans = || [[100, 200], [300, 400]].into_iter();
        assert_eq!(seen(spans(), [0, 1000]), Some([0, 200]));
        assert_eq!(seen(spans(), [150, 350]), Some([50, 150]));
        assert_eq!(seen(spans(), [200, 300]), None);
        assert_eq!(seen(spans(), [350, i64::MAX]), Some([150, 200]));
    }
    #[test]
    fn captions_become_layers() {
        let look = Look {
            caption: "Hi".into(),
            ..Look::default()
        };
        let look = look.upgraded();
        assert!(look.caption.is_empty() && look.layers[0].text == "Hi" && look.fits());
        assert_eq!(look.clone().upgraded(), look);
    }
    #[test]
    fn saved_edits_must_fit_their_clip() {
        let names = ["Game".to_owned()];
        let e = Edit::new(500, &names);
        assert!(e.fits(500, &names) && !e.fits(499, &names) && !e.fits(500, &[]));
        for spans in [vec![], vec![[5, 5]], vec![[-1, 50]], vec![[40, 501]]] {
            let mut e = e.clone();
            e.set_spans(spans);
            assert!(!e.fits(500, &names));
        }
        let mut e = e;
        e.fades.push(vec![[0; 2]]);
        assert!(!e.fits(500, &names));
    }
}
