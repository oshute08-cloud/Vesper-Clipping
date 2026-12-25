//! Finished videos, meant to be watched and not edited again. A look changes
//! the frame, colour, speed or file size. It always encodes the picture and
//! carries one mixed sound track, which is what chat apps and phones play.
use super::{media::*, *};
use edit::Look;

/// Short side, and the video bitrate that still looks right at 60 fps.
const LADDER: [(i64, f64); 4] = [(1080, 5500.), (720, 2200.), (540, 1200.), (480, 0.)];
const LEAST: f64 = 350.;
pub const AUDIO: i64 = 128;
const FONT: &str = "C:/Windows/Fonts/seguisb.ttf";

fn even(value: f64) -> i64 {
    ((value / 2.).round_ties_even() as i64 * 2).max(2)
}
/// Output size from the shape and its shorter side.
pub fn canvas(shape: &str, short: i64) -> (i64, i64) {
    let (w, h) = match shape {
        "tall" => (9, 16),
        "square" => (1, 1),
        "portrait" => (4, 5),
        _ => (16, 9),
    };
    let part = |a: i64, b: i64| even(short as f64 * a as f64 / b as f64);
    if w >= h {
        (part(w, h), short)
    } else {
        (short, part(h, w))
    }
}
/// Video kilobits a second, short side and rate for a size limit. None when it
/// cannot hold this much video.
pub fn budget(megabytes: u32, seconds: f64) -> Option<(i64, i64, i64)> {
    let kilobits = f64::from(megabytes) * 8000. * 0.955 / seconds - AUDIO as f64;
    if kilobits < LEAST {
        return None;
    }
    let kilobits = kilobits.min(40000.);
    let short = LADDER.iter().find(|(_, need)| kilobits >= *need)?.0;
    let rate = if kilobits >= 1800. { 60 } else { 30 };
    Some((kilobits as i64, short, rate))
}

/// What the graphics tool does with the recorded frames.
pub struct Plan {
    pub size: (i64, i64),
    crop: [i64; 4],
    step: f64,
    shutter: f64,
    total: i64,
    sharpen: f64,
    rtx: bool,
    cuts: Vec<i64>,
    grade: Option<Vec<[f32; 3]>>,
}
/// None if the recorded frames already are what is wanted.
pub fn plan(
    look: &Look,
    (width, height): (i64, i64),
    spans: &[[i64; 2]],
    fps: i64,
    rate: i64,
    total: i64,
) -> Option<Plan> {
    let (ratio, zoom) = (width as f64 / height as f64, f64::from(look.zoom) / 100.);
    let whole = 16. / 9.;
    let (crop, height) = if look.blurred && (ratio - whole).abs() > 0.01 {
        // The whole width of the recording, between blurred edges.
        ((1920., 1080.), even(width as f64 * 9. / 16.))
    } else if ratio > whole {
        ((1920., 1920. / ratio), height)
    } else {
        // The largest area with the output's shape, then closer by the zoom.
        ((1080. * ratio, 1080.), height)
    };
    let (w, h) = (even(crop.0 / zoom), even(crop.1 / zoom));
    let place = |full: i64, part: i64, at: f32| {
        ((full - part) as f64 * f64::from(at) / 100.).round_ties_even() as i64
    };
    let step = fps as f64 * f64::from(look.speed) / 100. / rate as f64;
    let same = (w, h, width, height) == (1920, 1080, 1920, 1080) && step.fract() == 0.;
    let grade = (!look.grade.plain()).then(|| {
        let cube = look.grade.file.as_deref().and_then(grade::Cube::load);
        look.grade.table(cube.as_ref())
    });
    if same && look.blur == 0 && look.sharpen == 0 && grade.is_none() {
        return None;
    }
    // Nothing moves from one side of a cut to the other.
    let mut at = 0;
    let cuts = spans[..spans.len() - 1].iter().map(|[a, b]| {
        at += b - a;
        at
    });
    Some(Plan {
        size: (width, height),
        crop: [place(1920, w, look.x), place(1080, h, look.y), w, h],
        step,
        shutter: step * f64::from(look.blur) / 100.,
        total,
        sharpen: f64::from(look.sharpen) / 100.,
        rtx: look.rtx,
        cuts: cuts.collect(),
        grade,
    })
}
impl Plan {
    pub fn arguments(&self, work: &Path) -> Done<Args> {
        let [x, y, w, h] = self.crop;
        let mut args = words(&format!(
            "in 1920,1080 out {},{} crop {x},{y},{w},{h} step {} shutter {} frames {} \
             sharpen {} scaler {}",
            self.size.0,
            self.size.1,
            self.step,
            self.shutter,
            self.total,
            self.sharpen,
            if self.rtx { "rtx" } else { "clean" }
        ));
        if !self.cuts.is_empty() {
            let cuts: Vec<_> = self.cuts.iter().map(i64::to_string).collect();
            args.extend(words(&format!("cuts {}", cuts.join(","))));
        }
        if let Some(table) = &self.grade {
            let file = work.join("grade");
            let data: Vec<u8> = table
                .iter()
                .flatten()
                .flat_map(|v| v.to_le_bytes())
                .collect();
            fs::write(&file, data)?;
            args.extend(["lut".into(), file.into()]);
        }
        Ok(args)
    }
    /// FFmpeg filters that stand in for the tool where it cannot run. Blur
    /// becomes an average of whole frames, and enlarging is ordinary.
    pub fn stand_in(&self, work: &Path) -> Done<String> {
        let [x, y, w, h] = self.crop;
        let mut steps = vec![];
        let mixed = (self.shutter.round_ties_even() as i64).min(64);
        if mixed > 1 {
            steps.push(format!("tmix=frames={mixed}"));
        }
        let (width, height) = self.size;
        steps.push(format!(
            "crop={w}:{h}:{x}:{y},scale={width}:{height}:flags=lanczos"
        ));
        if let Some(table) = &self.grade {
            let mut cube = format!("LUT_3D_SIZE {}\n", grade::GRID);
            for [r, g, b] in table {
                cube += &format!("{r:.6} {g:.6} {b:.6}\n");
            }
            fs::write(work.join("grade.cube"), cube)?;
            // The same colour matrix both ways, whatever the picture's size.
            steps.push(
                "scale=in_color_matrix=bt709:in_range=tv,format=gbrp10le,\
                 lut3d=grade.cube:interp=tetrahedral,\
                 scale=out_color_matrix=bt709:out_range=tv,format=yuv420p"
                    .into(),
            );
        }
        if self.sharpen > 0. {
            steps.push(format!("unsharp=5:5:{}:5:5:0", self.sharpen));
        }
        Ok(steps.join(","))
    }
}

/// Break a caption into lines that fit the picture.
fn wrapped(text: &str, room: usize) -> String {
    let mut lines: Vec<String> = vec![];
    for word in text.split_whitespace() {
        match lines.last_mut() {
            Some(line) if line.chars().count() + 1 + word.chars().count() <= room => {
                line.push(' ');
                line.push_str(word);
            }
            _ => lines.push(word.into()),
        }
    }
    lines.join("\n")
}
/// What is left between finished frames and the encoder.
pub fn frame_filters(
    look: &Look,
    (width, height): (i64, i64),
    inner: (i64, i64),
    work: &Path,
) -> Done<String> {
    let mut chain = String::new();
    if inner != (width, height) {
        let edge = even(inner.1 as f64 * width as f64 / height as f64);
        let small = (even(width as f64 / 8.), even(height as f64 / 8.));
        chain += &format!(
            "split[back][front];[back]crop={edge}:{},scale={}:{},gblur=sigma=6,\
             scale={width}:{height},eq=brightness=-.1[soft];\
             [soft][front]overlay=(W-w)/2:(H-h)/2,",
            inner.1, small.0, small.1
        );
    }
    let caption: String = look.caption.trim().chars().take(120).collect();
    if !caption.is_empty() {
        // Relative names need no escaping. FFmpeg runs inside this folder.
        fs::copy(FONT, work.join("caption.ttf"))?;
        let letters = width.min(height) as f64 * 0.052;
        let room = (width as f64 * 0.86 / (letters * 0.54)) as usize;
        fs::write(work.join("caption.txt"), wrapped(&caption, room))?;
        chain += &format!(
            "drawtext=fontfile=caption.ttf:textfile=caption.txt:expansion=none:\
             fontsize={letters:.0}:fontcolor=white:borderw={}:bordercolor=black@.75:\
             line_spacing=6:text_align=C:x=(w-text_w)/2:y=(h-text_h)*{:.3},",
            (letters * 0.07).round_ties_even().max(2.),
            f64::from(look.place) / 100.
        );
    }
    Ok(chain + "format=yuv420p")
}
/// Change the pace of sound without its pitch. One step goes to half speed.
pub fn tempo(mut speed: f64) -> String {
    let mut steps = String::new();
    while speed < 0.5 {
        steps += "atempo=.5,";
        speed /= 0.5;
    }
    format!("{steps}atempo={speed}")
}
pub fn encoder(kilobits: i64, rate: i64, short: i64, av1: bool) -> Args {
    // Ten bits keep skies smooth, also when the source has eight.
    let kind = if av1 {
        "av1_nvenc -highbitdepth 1"
    } else {
        "h264_nvenc -profile:v high -bf 2"
    };
    let limits = if kilobits > 0 {
        format!(
            "-multipass fullres -b:v {kilobits}k -maxrate {}k -bufsize {}k",
            kilobits * 3 / 2,
            kilobits * 2
        )
    } else {
        let ceiling = match short {
            ..=720 => 20,
            721..=1080 => 40,
            1081..=1440 => 70,
            _ => 130,
        };
        let quality = if av1 { 28 } else { 21 };
        format!(
            "-cq {quality} -b:v 0 -maxrate {ceiling}M -bufsize {}M",
            ceiling * 2
        )
    };
    words(&format!(
        "-c:v {kind} -preset p5 -tune hq -g {} -spatial-aq 1 -rc-lookahead 16 -rc vbr {limits}",
        rate * 2
    ))
}
/// Read the result back before it gets its final name.
pub fn check(
    path: &Path,
    size: (i64, i64),
    rate: i64,
    frames: i64,
    sound: bool,
    av1: bool,
) -> Done {
    let streams = mp4::read(path)?;
    let (video, sounds) = streams.split_first().ok_or(Fail::Bad("No streams"))?;
    let seconds = frames as f64 / rate as f64;
    require(
        video.codec == if av1 { "av01" } else { "avc1" }
            && (i64::from(video.width), i64::from(video.height)) == size
            && (video.packets.len() as i64 - frames).abs() <= 2
            && sounds.len() == usize::from(sound)
            && sounds
                .iter()
                .all(|s| s.codec == "mp4a" && (s.seconds - seconds).abs() < 0.1),
        "The finished video is not as expected",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sizes_and_budgets() {
        assert_eq!(canvas("wide", 1440), (2560, 1440));
        assert_eq!(canvas("tall", 1080), (1080, 1920));
        assert_eq!(canvas("portrait", 1080), (1080, 1350));
        assert_eq!(budget(10, 60.), Some((1145, 480, 30)));
        let (_, short, rate) = budget(50, 60.).unwrap();
        assert_eq!((short, rate), (1080, 60));
        assert_eq!(budget(10, 300.), None);
        assert_eq!(tempo(0.25), "atempo=.5,atempo=0.5");
    }
    #[test]
    fn untouched_frames_skip_the_tool() {
        let look = Look::default();
        let make = |look: &Look, size| plan(look, size, &[[0, 60], [90, 120]], 120, 60, 45);
        assert!(make(&look, (1920, 1080)).is_none());
        let tall = Look {
            shape: "tall".into(),
            x: 100.,
            ..Look::default()
        };
        let made = make(&tall, (1080, 1920)).unwrap();
        assert_eq!(
            (made.crop, &made.cuts[..]),
            ([1312, 0, 608, 1080], &[60][..])
        );
        let slow = Look {
            speed: 75,
            ..Look::default()
        };
        assert_eq!(make(&slow, (1920, 1080)).unwrap().step, 1.5);
        let soft = Look {
            blurred: true,
            ..tall
        };
        assert_eq!(make(&soft, (1080, 1920)).unwrap().size, (1080, 608));
    }
    #[test]
    fn captions_wrap_by_word() {
        assert_eq!(wrapped("one two three four", 9), "one two\nthree\nfour");
        assert_eq!(wrapped("extraordinarily", 5), "extraordinarily");
    }
}
