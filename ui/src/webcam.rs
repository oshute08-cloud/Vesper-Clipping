//! The webcam of a clip. Like the inputs it lies beside the clip, in a small
//! video of its own, so Studio can move it or leave it out at any time.
use super::inputs::Floating;
use serde::{Deserialize, Serialize};
use std::{
    io,
    path::{Path, PathBuf},
};

/// Pictures a second.
pub const RATE: f64 = 30.;
/// A camera video in a clip. All in seconds of the clip.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Part {
    pub file: PathBuf,
    /// When its first picture was taken, usually a little before the clip.
    pub at: f64,
    /// Where it is shown.
    pub from: f64,
    pub to: f64,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Track {
    /// The clip they belong to.
    pub clip: PathBuf,
    /// Width divided by height.
    pub wide: f32,
    pub parts: Vec<Part>,
    /// For light maps: how many nits white has. Otherwise zero.
    #[serde(default)]
    pub white: f32,
}
/// What lies beside a clip in a video of its own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Webcam,
    /// How bright an HDR game was, see lab/light.cpp.
    Light,
}
/// The folder with these videos of every clip, beside the Library's notes.
pub fn folder(notes: &Path, kind: Kind) -> PathBuf {
    notes.with_file_name(match kind {
        Kind::Webcam => "webcam",
        Kind::Light => "light",
    })
}
/// The file that describes a clip's camera or light.
pub fn file(notes: &Path, kind: Kind, clip: &Path) -> Option<PathBuf> {
    let name = clip.file_name()?.to_string_lossy();
    Some(folder(notes, kind).join(format!("{name}.json")))
}
impl Track {
    pub fn open(file: &Path) -> Option<Self> {
        let read: Self = super::library::read(file)?;
        let good = |p: &Part| {
            p.file.is_absolute() && p.file.is_file() && p.at.is_finite() && p.from < p.to
        };
        let fits = (0.3..4.).contains(&read.wide) && !read.parts.is_empty();
        (fits && read.parts.iter().all(good)).then_some(read)
    }
    /// The picture to show at a time: its part and its number there.
    pub fn picture(&self, seconds: f64) -> Option<(usize, usize)> {
        let i = (self.parts.iter()).position(|p| p.from <= seconds && seconds < p.to)?;
        let number = (seconds - self.parts[i].at) * RATE + 1e-6;
        (number >= 0.).then_some((i, number as usize))
    }
    /// Add what another one shows between two of its times, after `start`.
    fn append(&mut self, other: &Self, [from, to]: [f64; 2], start: f64) {
        let shift = start - from;
        for part in &other.parts {
            let (a, b) = (part.from.max(from), part.to.min(to));
            if a < b {
                (self.wide, self.white) = (other.wide, other.white);
                self.parts.push(Part {
                    file: part.file.clone(),
                    at: part.at + shift,
                    from: a + shift,
                    to: b + shift,
                });
            }
        }
    }
    /// Join the cameras of what now follows each other: each clip, and its
    /// first and last second there. Every clip keeps videos of its own, so
    /// one can go without the others.
    pub fn joined(
        notes: &Path,
        kind: Kind,
        target: &Path,
        clips: &[(PathBuf, [f64; 2])],
    ) -> io::Result<()> {
        let mut all = Self {
            clip: target.into(),
            ..Self::default()
        };
        let mut start = 0.;
        for (clip, [from, to]) in clips {
            if let Some(own) = file(notes, kind, clip).and_then(|f| Self::open(&f)) {
                all.append(&own, [*from, *to], start);
            }
            start += to - from;
        }
        if all.parts.is_empty() {
            return Ok(());
        }
        let about = file(notes, kind, target).ok_or(io::ErrorKind::InvalidInput)?;
        if super::strip::is(target) {
            return super::library::store(&about, &all);
        }
        let mut known: Vec<(PathBuf, PathBuf)> = vec![];
        for part in &mut all.parts {
            let same = known.iter().find(|(old, _)| *old == part.file);
            let own = match same {
                Some((_, own)) => own.clone(),
                None => {
                    let own = about.with_extension(format!("{}.mp4", known.len()));
                    // The same data under another name takes no room.
                    if std::fs::hard_link(&part.file, &own).is_err() {
                        std::fs::copy(&part.file, &own)?;
                    }
                    known.push((part.file.clone(), own.clone()));
                    own
                }
            };
            part.file = own;
        }
        super::library::store(&about, &all)
    }
}

/// Where it lies in a finished video.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Place {
    /// The clip's camera.
    pub file: PathBuf,
    /// The middle, in percent of the frame.
    pub x: f32,
    pub y: f32,
    /// Width in percent of the frame's longer side.
    pub size: f32,
    /// A circle instead of the whole picture.
    pub round: bool,
    pub mirror: bool,
    /// The camera's own width divided by its height.
    pub wide: f32,
}
impl Default for Place {
    fn default() -> Self {
        Self {
            file: PathBuf::new(),
            x: 87.5,
            y: 13.7,
            size: 22.,
            round: false,
            mirror: false,
            wide: 16. / 9.,
        }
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
        if self.round { 1. } else { self.wide }
    }
}
impl Place {
    pub fn fits(&self) -> bool {
        self.file.is_absolute()
            && (0.0..=100.).contains(&self.x)
            && (0.0..=100.).contains(&self.y)
            && super::inputs::SIZES.contains(&self.size)
            && (0.3..4.).contains(&self.wide)
    }
    /// The part of the camera picture that is shown: left, top, right, bottom
    /// from zero to one. Left and right change places in a mirror.
    pub fn view(&self) -> [f32; 4] {
        let [mut l, mut t, mut r, mut b] = [0., 0., 1., 1.];
        if self.round && self.wide > 1. {
            (l, r) = (0.5 - 0.5 / self.wide, 0.5 + 0.5 / self.wide);
        } else if self.round {
            (t, b) = (0.5 - 0.5 * self.wide, 0.5 + 0.5 * self.wide);
        }
        if self.mirror {
            (l, r) = (r, l);
        }
        [l, t, r, b]
    }
    /// How round the corners are, for a picture of this size.
    pub fn corner(&self, w: f32, h: f32) -> f32 {
        if self.round {
            w.min(h) / 2.
        } else {
            w.min(h) * 0.08
        }
    }
}

/// All pictures of a clip's camera at a small size, still as JPEG. A minute
/// takes about 15 MB. They only live while something shows them.
pub struct Film(Vec<Vec<Vec<u8>>>);
impl Film {
    /// `width` is that of one picture. Slow, so not for the window's thread.
    pub fn load(track: &Track, width: u32, quality: u32) -> Option<Self> {
        let parts = track.parts.iter().map(|part| {
            use std::os::windows::process::CommandExt;
            const QUIET: u32 = 0x0800_0000 | 0x4000;
            let out = std::process::Command::new(super::work::ffmpeg())
                .args("-v error -nostdin -protocol_whitelist file -f mov -i".split(' '))
                .arg(&part.file)
                .args([
                    "-vf",
                    &format!(
                        "scale={width}:-2:flags=area:in_color_matrix=bt709:\
                         out_color_matrix=bt601:out_range=pc,format=yuvj420p"
                    ),
                ])
                .args(format!("-q:v {quality} -f mjpeg pipe:1").split(' '))
                .creation_flags(QUIET)
                .stderr(std::process::Stdio::null())
                .output()
                .ok()?;
            let pictures = split(&out.stdout);
            (!pictures.is_empty()).then_some(pictures)
        });
        Some(Self(parts.collect::<Option<_>>()?))
    }
    /// The last picture stays when a camera stopped a little early.
    pub fn picture(&self, (part, number): (usize, usize)) -> Option<image::RgbImage> {
        let part = self.0.get(part)?;
        let data = part.get(number).or(part.last())?;
        let format = image::ImageFormat::Jpeg;
        Some(
            image::load_from_memory_with_format(data, format)
                .ok()?
                .into_rgb8(),
        )
    }
}
/// Pictures one after another, each with its own start and end marks.
fn split(data: &[u8]) -> Vec<Vec<u8>> {
    let mut starts: Vec<usize> = (0..data.len().saturating_sub(3))
        .filter(|&i| {
            data[i..].starts_with(&[0xff, 0xd8, 0xff])
                && (i == 0 || data[..i].ends_with(&[0xff, 0xd9]))
        })
        .collect();
    starts.push(data.len());
    let pictures = starts.windows(2).map(|w| data[w[0]..w[1]].to_vec());
    pictures.collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn part(file: &str, at: f64, from: f64, to: f64) -> Part {
        Part {
            file: file.into(),
            at,
            from,
            to,
        }
    }
    #[test]
    fn the_right_picture_for_every_time() {
        let track = Track {
            clip: PathBuf::new(),
            wide: 1.5,
            white: 0.,
            parts: vec![part("a", -0.5, 0., 4.), part("b", 5.9, 6., 9.)],
        };
        assert_eq!(track.picture(0.), Some((0, 15)));
        assert_eq!(track.picture(1.), Some((0, 45)));
        assert_eq!((track.picture(4.5), track.picture(9.)), (None, None));
        assert_eq!(track.picture(6.), Some((1, 3)));
        // Only the middle of it, later in another clip.
        let mut cut = Track::default();
        cut.append(&track, [2., 7.], 10.);
        assert_eq!(
            cut.parts,
            [part("a", 7.5, 10., 12.), part("b", 13.9, 14., 15.)]
        );
        assert_eq!(cut.picture(10.), track.picture(2.));
        assert_eq!(cut.picture(14.5).unwrap().1, track.picture(6.5).unwrap().1);
    }
    #[test]
    fn a_circle_shows_the_middle_and_a_mirror_turns_it() {
        let mut place = Place {
            round: true,
            wide: 2.,
            ..Place::default()
        };
        assert_eq!((place.view(), place.ratio()), ([0.25, 0., 0.75, 1.], 1.));
        place.mirror = true;
        assert_eq!(place.view(), [0.75, 0., 0.25, 1.]);
        place.round = false;
        (place.x, place.y) = (100., 0.);
        assert_eq!((place.view(), place.ratio()), ([1., 0., 0., 1.], 2.));
        let [x, y, w, h] = place.lies(1920., 1080.);
        assert!((x + w - 1920.).abs() < 0.1 && y == 0. && (w / h - 2.).abs() < 0.01);
    }
    #[test]
    fn pictures_are_told_apart() {
        let one = [0xff, 0xd8, 0xff, 1, 2, 0xff, 0xd9];
        let two = [0xff, 0xd8, 0xff, 9, 0xff, 0xd9];
        let data = [&one[..], &two[..], &one[..]].concat();
        assert_eq!(split(&data), [one.to_vec(), two.to_vec(), one.to_vec()]);
        assert!(split(&[]).is_empty());
    }
    #[test]
    fn each_clip_keeps_a_video_of_its_own() {
        let root = std::env::temp_dir().join(format!("vesper-webcam-{}", std::process::id()));
        let notes = root.join("notes");
        let clip = PathBuf::from("C:/clips/a.mp4");
        std::fs::create_dir_all(folder(&notes, Kind::Webcam)).unwrap();
        let video = folder(&notes, Kind::Webcam).join("a.mp4.0.mp4");
        std::fs::write(&video, b"video").unwrap();
        let track = Track {
            clip: clip.clone(),
            wide: 1.6,
            white: 0.,
            parts: vec![part(video.to_str().unwrap(), 0., 0., 10.)],
        };
        super::super::library::store(&file(&notes, Kind::Webcam, &clip).unwrap(), &track).unwrap();
        let target = Path::new("C:/clips/both.mp4");
        let other = PathBuf::from("C:/clips/none.mp4");
        let order = [
            (clip.clone(), [2., 5.]),
            (other.clone(), [0., 4.]),
            (clip, [0., 1.]),
        ];
        Track::joined(&notes, Kind::Webcam, target, &order).unwrap();
        std::fs::remove_file(video).unwrap();
        let both = Track::open(&file(&notes, Kind::Webcam, target).unwrap()).unwrap();
        assert_eq!(both.parts.len(), 2);
        assert_eq!(both.parts[0].file, both.parts[1].file);
        assert_eq!((both.parts[1].from, both.parts[1].to), (7., 8.));
        assert_eq!(std::fs::read(&both.parts[0].file).unwrap(), b"video");
        // Nothing is written where no clip had a camera.
        Track::joined(
            &notes,
            Kind::Webcam,
            Path::new("C:/clips/c.mp4"),
            &[(other, [0., 1.])],
        )
        .unwrap();
        assert!(
            !file(&notes, Kind::Webcam, Path::new("C:/clips/c.mp4"))
                .unwrap()
                .exists()
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
