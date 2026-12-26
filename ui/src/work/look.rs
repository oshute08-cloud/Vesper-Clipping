//! Finished videos, meant to be watched and not edited again. A look changes
//! the frame, colour, speed or file size. It always encodes the picture and
//! carries one mixed sound track, which is what chat apps and phones play.
use super::{media::*, *};
use crate::webcam as film;
use edit::{GLIDE, Look, Part};
use inputs::Floating;
use layers::{MOVE, RISE};

/// Short side, and the video bitrate that still looks right at 60 fps.
const LADDER: [(i64, f64); 4] = [(1080, 5500.), (720, 2200.), (540, 1200.), (480, 0.)];
const LEAST: f64 = 350.;
pub const AUDIO: i64 = 128;

pub fn even(value: f64) -> i64 {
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
    source: (i64, i64),
    pub size: (i64, i64),
    crop: [i64; 4],
    step: f64,
    shutter: f64,
    total: i64,
    sharpen: f64,
    rtx: bool,
    cuts: Vec<i64>,
    grade: Option<Vec<[f32; 3]>>,
    /// Pieces with their own pace or view. Empty when all are alike.
    pieces: Vec<Piece>,
    glide: f64,
}
struct Piece {
    frames: i64,
    step: f64,
    view: [f64; 4],
    joined: bool,
    /// One for a punch and two for a shake.
    kick: u8,
    /// Output frames for which the first one stands still.
    still: f64,
}
/// None if the recorded frames already are what is wanted.
pub fn plan(
    look: &Look,
    (width, height): (i64, i64),
    (spans, parts): (&[[i64; 2]], &[Part]),
    fps: i64,
    rate: i64,
    total: i64,
) -> Option<Plan> {
    let (ratio, zoom) = (width as f64 / height as f64, f64::from(look.zoom) / 100.);
    // The recording's own size.
    let source = edit::frame(look.upright);
    let (across, down) = (source.0 as f64, source.1 as f64);
    let whole = across / down;
    let (crop, (width, height)) = if look.blurred && (ratio - whole).abs() > 0.01 {
        // All of the recording, between blurred edges.
        let inner = if ratio < whole {
            (width, even(width as f64 / whole))
        } else {
            (even(height as f64 * whole), height)
        };
        ((across, down), inner)
    } else if ratio > whole {
        ((across, across / ratio), (width, height))
    } else {
        // The largest area with the output's shape, then closer by the zoom.
        ((down * ratio, down), (width, height))
    };
    let (w, h) = (even(crop.0 / zoom), even(crop.1 / zoom));
    let place = |full: i64, part: i64, at: f32| {
        ((full - part) as f64 * f64::from(at) / 100.).round_ties_even() as i64
    };
    // A cutout keeps its place, whatever the picture around it does.
    let fixed = look.cut.map(|([x, y, w, h], _)| {
        let side = |v: f32, full: f64| even(f64::from(v) * full).max(16);
        let (w, h) = (side(w, across), side(h, down));
        let left = |v: f32, full: i64, own: i64| even(f64::from(v) * full as f64).min(full - own);
        [left(x, source.0, w), left(y, source.1, h), w, h]
    });
    let step = fps as f64 * f64::from(look.speed) / 100. / rate as f64;
    let mut pieces = vec![];
    if parts
        .iter()
        .any(|p| (p.shot.speed, p.shot.zoom) != (100, 100) || p.shot.kicks() || p.shot.hold > 0)
    {
        let wide = f32::from(look.blurred && (ratio - whole).abs() > 0.01);
        let mut last = None;
        for part in parts {
            let [x, y, w, h] = look.shot(&part.shot, ratio as f32, wide).map(f64::from);
            pieces.push(Piece {
                frames: part.span[1] - part.span[0],
                step: step * f64::from(part.shot.speed) / 100.,
                view: fixed.map_or([x * across, y * down, w * across, h * down], |f| {
                    f.map(|v| v as f64)
                }),
                joined: last == Some(part.span[0]),
                kick: match fixed {
                    Some(_) => 0,
                    None => u8::from(part.shot.punch) + 2 * u8::from(part.shot.shake),
                },
                still: part.shot.still() * rate as f64,
            });
            last = Some(part.span[1]);
        }
    }
    let same =
        fixed.is_none() && (w, h) == source && (width, height) == source && step.fract() == 0.;
    let grade = (!look.grade.plain()).then(|| {
        let cube = look.grade.file.as_deref().and_then(grade::Cube::load);
        look.grade.table(cube.as_ref())
    });
    if same && look.blur == 0 && look.sharpen == 0 && grade.is_none() && pieces.is_empty() {
        return None;
    }
    // Nothing moves from one side of a cut to the other.
    let mut at = 0;
    let cuts = spans[..spans.len() - 1].iter().map(|[a, b]| {
        at += b - a;
        at
    });
    Some(Plan {
        source,
        size: (width, height),
        crop: fixed.unwrap_or([place(source.0, w, look.x), place(source.1, h, look.y), w, h]),
        step,
        shutter: step * f64::from(look.blur) / 100.,
        total,
        sharpen: f64::from(look.sharpen) / 100.,
        rtx: look.rtx,
        cuts: cuts.collect(),
        grade,
        pieces,
        glide: GLIDE * rate as f64,
    })
}
impl Plan {
    /// AMD's upscaler works after the tool, not inside it like NVIDIA's. So
    /// the tool keeps the size of what is shown. Gives that size, and the
    /// filters which enlarge it.
    pub fn enlarger(&self) -> Option<((i64, i64), String)> {
        let first = self.pieces.first().map(|p| p.view);
        let view = first.unwrap_or(self.crop.map(|v| v as f64));
        // A view that moves would tremble.
        let still = (self.pieces.iter()).all(|p| p.kick == 0 && p.view == view);
        let (w, h) = (even(view[2]), even(view[3]));
        let (width, height) = self.size;
        let larger = w * 21 / 20 < width || h * 21 / 20 < height;
        if !self.rtx || !still || !larger || !coder::amd() {
            return None;
        }
        Some(((w, h), coder::upscaler((w, h), self.size)?))
    }
    /// What the tool has to do for pictures of this size.
    pub fn arguments(&self, size: (i64, i64), work: &Path) -> Done<Args> {
        let [x, y, w, h] = self.crop;
        let mut args = words(&format!(
            "in {},{} out {},{} crop {x},{y},{w},{h} step {} shutter {} frames {} \
             sharpen {} scaler {}",
            self.source.0,
            self.source.1,
            size.0,
            size.1,
            self.step,
            if self.pieces.is_empty() {
                self.shutter
            } else {
                self.shutter / self.step
            },
            self.total,
            self.sharpen,
            if self.rtx { "rtx" } else { "clean" }
        ));
        if !self.cuts.is_empty() {
            let cuts: Vec<_> = self.cuts.iter().map(i64::to_string).collect();
            args.extend(words(&format!("cuts {}", cuts.join(","))));
        }
        if !self.pieces.is_empty() {
            let pieces = self.pieces.iter().map(|p| {
                let [x, y, w, h] = p.view;
                let joined = i32::from(p.joined);
                format!(
                    "{},{},{x:.3},{y:.3},{w:.3},{h:.3},{joined},{},{}",
                    p.frames, p.step, p.kick, p.still
                )
            });
            let all = pieces.collect::<Vec<_>>().join(",");
            args.extend(words(&format!("glide {} pieces {all}", self.glide)));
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
        let (width, height) = self.size;
        // Pieces of their own already have the right size and blur.
        if self.pieces.is_empty() {
            let mixed = (self.shutter.round_ties_even() as i64).min(64);
            if mixed > 1 {
                steps.push(format!("tmix=frames={mixed}"));
            }
            steps.push(format!(
                "crop={w}:{h}:{x}:{y},scale={width}:{height}:flags=lanczos"
            ));
        }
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
    /// Pace and view of each piece for the stand-in, without gliding.
    pub fn stand_ins(&self, fps: i64, rate: i64) -> Vec<String> {
        let (mut time, mut made) = (0., 0);
        let one = |p: &Piece| {
            time += p.still + p.frames as f64 / p.step;
            let still = p.still.round() as i64;
            let count = (time.round() as i64 - made).max(1);
            made += count;
            let mixed = ((self.shutter / self.step * p.step).round() as i64).clamp(1, 64);
            let [w, h] = [p.view[2], p.view[3]].map(even);
            let x = (p.view[0] as i64).clamp(0, self.source.0 - w);
            let y = (p.view[1] as i64).clamp(0, self.source.1 - h);
            format!(
                "tmix=frames={mixed},crop={w}:{h}:{x}:{y},scale={}:{}:flags=lanczos,\
                 setpts=PTS/{},fps={rate},tpad=start_mode=clone:start={still}:\
                 stop_mode=clone:stop=2,trim=end_frame={count}",
                self.size.0,
                self.size.1,
                p.step * rate as f64 / fps as f64,
            )
        };
        self.pieces.iter().map(one).collect()
    }
}

/// Overlays between finished frames and the encoder: where pieces meet, then
/// words and pictures. Gives their inputs, filters and the last label.
pub struct Over {
    pub inputs: Args,
    pub graph: Vec<String>,
}
/// Everything that lies over the frames `[from]`. `next` is the number of
/// FFmpeg's next input. The result is `[out]`.
pub fn over(
    look: &Look,
    parts: &[Part],
    (pace, fps): (&edit::Pace, i64),
    ((width, height), rate): ((i64, i64), i64),
    (from, mut next): (&str, usize),
    cutouts: Vec<Filmed>,
    work: &Path,
) -> Done<Over> {
    let mut made = Over {
        inputs: vec![],
        graph: vec![],
    };
    let mut at = from.to_string();
    let mut count = 0;
    let mut cover = |graph: &mut Vec<String>, at: &mut String, color, start: f64, up: f64, down| {
        let length = up + down;
        let mut fades = String::new();
        if up > 0. {
            fades += &format!(",fade=t=in:st=0:d={up:.3}:alpha=1");
        }
        if down > 0. {
            fades += &format!(",fade=t=out:st={up:.3}:d={down:.3}:alpha=1");
        }
        graph.push(format!(
            "color=c={color}:s={width}x{height}:r={rate}:d={length:.3},format=yuva420p{fades},\
             setpts=PTS+{start:.4}/TB[c{count}]"
        ));
        graph.push(format!("{at}[c{count}]overlay=eof_action=pass[o{count}]"));
        *at = format!("[o{count}]");
        count += 1;
    };
    for (i, part) in parts.iter().enumerate() {
        let (before, after) = part.shot.enter.times();
        if after > 0. {
            let before = if i > 0 { before.min(pace.start(i)) } else { 0. };
            let color = if part.shot.enter == edit::Enter::White && !look.blank {
                "white"
            } else {
                "black"
            };
            let start = pace.start(i) - before;
            cover(&mut made.graph, &mut at, color, start, before, after);
        }
    }
    let black = if look.blank {
        ",lutyuv=y=16:u=128:v=128"
    } else {
        ""
    };
    let frame = (width as f32, height as f32);
    // Cutouts, which already have everything that belongs to them, and then
    // the webcam.
    let mut films: Vec<_> = cutouts.into_iter().map(|f| (f, "")).collect();
    if let Some(place) = &look.cam {
        let made_of = filmed(place, parts, (pace, fps), frame, rate, work)?;
        films.push((made_of, black));
    }
    for (i, (film, black)) in films.into_iter().enumerate() {
        for file in [film.video, film.mask] {
            made.inputs.extend(["-i".into(), file.into()]);
        }
        made.graph
            .push(format!("[{next}:v:0]format=yuv420p{black}[film{i}]"));
        made.graph
            .push(format!("[{}:v:0]format=gray[mask{i}]", next + 1));
        made.graph
            .push(format!("[film{i}][mask{i}]alphamerge[clear{i}]"));
        let [x, y] = film.at;
        made.graph.push(format!(
            "{at}[clear{i}]overlay=x={x}:y={y}:eof_action=repeat{}[filmed{i}]",
            film.when
        ));
        at = format!("[filmed{i}]");
        next += 2;
    }
    if let Some(place) = &look.keys {
        let ([x, y], made_of) = pressed(place, parts, (pace, fps), frame, rate, work)?;
        made.inputs.extend(["-i".into(), made_of.into()]);
        made.graph.push(format!(
            "[{next}:v:0]scale=out_color_matrix=bt709:out_range=tv,format=yuva420p{black}[keys]"
        ));
        made.graph.push(format!(
            "{at}[keys]overlay=x={x}:y={y}:eof_action=repeat[under]"
        ));
        at = "[under]".into();
        next += 1;
    }
    let spans = || parts.iter().map(|p| p.span);
    for (i, layer) in look.layers.iter().enumerate() {
        let Some(seen) = edit::seen(spans(), [layer.from, layer.to]) else {
            continue;
        };
        let [start, end] = seen.map(|f| pace.seconds(f as f64));
        let end = if seen[1] >= spans().map(|[a, b]| b - a).sum() {
            pace.length()
        } else {
            end
        };
        if let Some(file) = &layer.file {
            require(file.is_file(), "A picture is missing")?;
        }
        let Some(drawing) = layer.draw(width as f32, height as f32) else {
            require(layer.file.is_none(), "A picture cannot be read")?;
            continue;
        };
        let name = work.join(format!("layer{i}.png"));
        let (w, h) = (drawing.width as u32, drawing.height as u32);
        image::RgbaImage::from_raw(w, h, drawing.pixels)
            .and_then(|p| p.save(&name).ok())
            .ok_or(Fail::Bad("Could not draw a layer"))?;
        made.inputs.extend(words(&format!("-framerate {rate} -i")));
        made.inputs.push(name.into());
        let clear = f64::from(layer.opacity) / 100.;
        let mut filters =
            format!("scale=out_color_matrix=bt709:out_range=tv,format=yuva420p{black}");
        if layer.opacity < 100 {
            filters += &format!(",colorchannelmixer=aa={clear}");
        }
        let x = width as f64 * f64::from(layer.x) / 100. - f64::from(w) / 2.;
        let y = height as f64 * f64::from(layer.y) / 100. - f64::from(h) / 2.;
        let mut place = format!("x={x:.0}:y={y:.0}:enable='gte(t,{start:.4})*lt(t,{end:.4})'");
        if layer.motion == 3 {
            // Springs to its size around its middle.
            let first = (start * rate as f64).round() as i64;
            let frames = ((end - start) * rate as f64).ceil().max(1.) as i64;
            let (damp, turn) = layers::SPRING;
            let t = format!("clip(t-{start:.4},0,{})", layers::POP);
            let size = format!("max(0.02,1-exp(-{damp}*{t})*cos({turn}*{t}))");
            filters += &format!(
                ",loop=loop={frames}:size=1:start=0,setpts=(N+{first})/({rate}*TB),\
                 fade=t=out:st={:.4}:d={MOVE}:alpha=1,\
                 scale=w='max(2,round(iw*{size}))':h='max(2,round(ih*{size}))':eval=frame",
                (end - MOVE).max(start)
            );
            place = format!(
                "x='{:.1}-w/2':y='{:.1}-h/2':enable='gte(t,{start:.4})*lt(t,{end:.4})'",
                x + f64::from(w) / 2.,
                y + f64::from(h) / 2.
            );
        } else if layer.motion > 0 {
            let first = (start * rate as f64).round() as i64;
            let frames = ((end - start) * rate as f64).ceil().max(1.) as i64;
            filters += &format!(
                ",loop=loop={frames}:size=1:start=0,setpts=(N+{first})/({rate}*TB),\
                 fade=t=in:st={start:.4}:d={MOVE}:alpha=1,\
                 fade=t=out:st={:.4}:d={MOVE}:alpha=1",
                (end - MOVE).max(start)
            );
            if layer.motion == 2 {
                let far = RISE * height as f64;
                place = format!(
                    "x={x:.0}:y='{y:.0}+{far:.0}*pow(1-clip((t-{start:.4})/{MOVE},0,1),3)':\
                     enable='gte(t,{start:.4})*lt(t,{end:.4})'"
                );
            }
        }
        made.graph.push(format!("[{next}:v:0]{filters}[l{i}]"));
        made.graph.push(format!("{at}[l{i}]overlay={place}[p{i}]"));
        at = format!("[p{i}]");
        next += 1;
    }
    if look.ending {
        let start = (pace.length() - edit::ENDING).max(0.);
        cover(&mut made.graph, &mut at, "black", start, edit::ENDING, 0.2);
    }
    made.graph.push(format!("{at}format=yuv420p[out]"));
    Ok(made)
}
/// The recorded frame on screen in every finished one.
fn shown(parts: &[Part], pace: &edit::Pace, rate: i64) -> Vec<i64> {
    let count = ((pace.length() * rate as f64).round_ties_even() as i64).max(1);
    let last = parts.iter().map(|p| p.span[1] - p.span[0]).sum::<i64>() - 1;
    let frame = |n: i64| {
        // The one that is on screen, not one between two.
        let at = pace.frame((n as f64 + 0.01) / rate as f64) as i64;
        let mut left = at.clamp(0, last);
        let found = parts.iter().find_map(|p| {
            let long = p.span[1] - p.span[0];
            let here = (left < long).then_some(p.span[0] + left);
            left -= long;
            here
        });
        found.unwrap_or(0)
    };
    (0..count).map(frame).collect()
}
/// Give pictures to a new video in the work folder, one after another.
fn draw_video(
    args: Args,
    output: &Path,
    mut pictures: impl FnMut(&mut std::process::ChildStdin) -> io::Result<()>,
) -> Done {
    let mut child = Command::new(ffmpeg())
        .args(coder::suited(args))
        .arg(output)
        .creation_flags(QUIET)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let mut pipe = child.stdin.take().unwrap();
    let result = pictures(&mut pipe);
    drop(pipe);
    if CANCELLED.load(Ordering::Relaxed) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(Fail::Cancelled);
    }
    require(
        child.wait()?.success() && result.is_ok(),
        "Could not draw an overlay",
    )
}
/// A video that lies over the finished one.
pub struct Filmed {
    pub video: PathBuf,
    /// White where it shows.
    pub mask: PathBuf,
    pub at: [i64; 2],
    /// An option for the overlay, when there is not always a picture.
    pub when: String,
}
/// A white shape with round corners on black.
pub fn mask(file: PathBuf, (w, h): (u32, u32), corner: f32) -> Done<PathBuf> {
    let white = image::GrayImage::from_fn(w, h, |px, py| {
        let from = |v: u32, size: u32| {
            ((v as f32 + 0.5 - size as f32 / 2.).abs() - size as f32 / 2. + corner).max(0.)
        };
        let far = from(px, w).hypot(from(py, h)) - corner;
        image::Luma([((0.5 - far).clamp(0., 1.) * 255.) as u8])
    });
    (white.save(&file)).map_err(|_| Fail::Bad("Could not draw an overlay"))?;
    Ok(file)
}
/// The webcam as a video of its own that follows the cuts and speeds.
fn filmed(
    place: &film::Place,
    parts: &[Part],
    (pace, fps): (&edit::Pace, i64),
    (width, height): (f32, f32),
    rate: i64,
    work: &Path,
) -> Done<Filmed> {
    use std::io::Write;
    const LOST: Fail = Fail::Bad("The webcam of this clip is missing");
    let track = film::Track::open(&place.file).ok_or(LOST)?;
    let [x, y, w, h] = place.lies(width, height);
    let (w, h) = (even(w.into()).max(16) as u32, even(h.into()).max(16) as u32);
    let [l, t, r, b] = place.view();
    // As large as it gets, so nothing is enlarged twice.
    let whole = even(f64::from(w) / f64::from((r - l).abs())).clamp(64, 1280) as u32;
    let pictures = film::Film::load(&track, whole, 3).ok_or(LOST)?;
    let frames = shown(parts, pace, rate);
    let numbers: Vec<_> = (frames.iter())
        .map(|f| track.picture(*f as f64 / fps as f64))
        .collect();
    let mut when = String::new();
    if numbers.iter().any(Option::is_none) {
        let mut runs = vec![];
        let mut start = None;
        for (n, there) in (numbers.iter().map(Option::is_some))
            .chain([false])
            .enumerate()
        {
            match (start, there) {
                (None, true) => start = Some(n),
                (Some(a), false) => {
                    runs.push(format!("between(n,{a},{})", n - 1));
                    start = None;
                }
                _ => {}
            }
        }
        let never = "0".to_string();
        let all = if runs.is_empty() {
            never
        } else {
            runs.join("+")
        };
        when = format!(":enable='{all}'");
    }
    let corner = place.corner(w as f32, h as f32);
    let mask = mask(work.join("webcam.png"), (w, h), corner)?;
    let video = work.join("webcam.mp4");
    let args = words(&format!(
        "-v error -xerror -nostdin -n -f rawvideo -pix_fmt rgb24 -s {w}x{h} -r {rate} -i pipe:0 \
         -vf scale=out_color_matrix=bt709:out_range=tv,format=yuv420p -c:v h264_nvenc -preset p5 \
         -rc vbr -cq 14 -b:v 0 -maxrate 60M -bufsize 120M -bf 0 -g {rate} {COLOURS}"
    ));
    let (mut last, mut pixels) = (None, vec![0; (w * h * 3) as usize]);
    draw_video(args, &video, |pipe| {
        for number in &numbers {
            if CANCELLED.load(Ordering::Relaxed) {
                break;
            }
            if number.is_some() && *number != last {
                if let Some(picture) = number.and_then(|n| pictures.picture(n)) {
                    pixels = framed(&picture, [l, t, r, b], (w, h));
                }
                last = *number;
            }
            pipe.write_all(&pixels)?;
        }
        Ok(())
    })?;
    let at = [x, y].map(|v| v.round() as i64);
    Ok(Filmed {
        video,
        mask,
        at,
        when,
    })
}
/// The chosen part of a picture at this size, turned if its sides are.
fn framed(picture: &image::RgbImage, [l, t, r, b]: [f32; 4], (w, h): (u32, u32)) -> Vec<u8> {
    let (full_w, full_h) = (picture.width() as f32, picture.height() as f32);
    let (left, right) = (l.min(r) * full_w, l.max(r) * full_w);
    let (x, y) = (left.round() as u32, (t * full_h).round() as u32);
    let (cw, ch) = (
        ((right - left).round() as u32).max(1),
        (((b - t) * full_h).round() as u32).max(1),
    );
    let part = image::imageops::crop_imm(picture, x, y, cw, ch).to_image();
    let filter = image::imageops::FilterType::Triangle;
    let mut out = image::imageops::resize(&part, w, h, filter);
    if l > r {
        image::imageops::flip_horizontal_in_place(&mut out);
    }
    out.into_raw()
}
/// The input overlay as a video of its own, with a clear background, and where
/// it lies.
fn pressed(
    place: &inputs::Place,
    parts: &[Part],
    (pace, fps): (&edit::Pace, i64),
    (width, height): (f32, f32),
    rate: i64,
    work: &Path,
) -> Done<([i64; 2], PathBuf)> {
    use std::io::Write;
    const LOST: Fail = Fail::Bad("The inputs of this clip are missing");
    let track = inputs::Track::open(&place.file).ok_or(LOST)?;
    let [x, y, w, _] = place.lies(width, height);
    let mut board = inputs::Board::new(w.round() as usize).ok_or(Fail::Bad("No font"))?;
    let output = work.join("keys.mov");
    let args = words(&format!(
        "-v error -xerror -nostdin -n -f rawvideo -pix_fmt rgba -s {}x{} -r {rate} -i pipe:0 \
         -c:v qtrle -f mov",
        board.width, board.height
    ));
    let (mut last, mut pixels) = (None, vec![]);
    draw_video(args, &output, |pipe| {
        for frame in shown(parts, pace, rate) {
            if CANCELLED.load(Ordering::Relaxed) {
                break;
            }
            let pose = track.pose(frame as f64 / fps as f64);
            if last.as_ref() != Some(&pose) {
                board.plain(&pose, place.opacity as f32 / 100., &mut pixels);
                last = Some(pose);
            }
            pipe.write_all(&pixels)?;
        }
        Ok(())
    })?;
    Ok(([x, y].map(|v| v.round() as i64), output))
}
/// A soft copy of the picture around one that keeps all of itself.
pub fn backdrop((width, height): (i64, i64), inner: (i64, i64)) -> String {
    if inner == (width, height) {
        return "null".into();
    }
    let ratio = width as f64 / height as f64;
    // The part of the picture that fills the whole frame.
    let edge = if inner.0 == width {
        (even(inner.1 as f64 * ratio), inner.1)
    } else {
        (inner.0, even(inner.0 as f64 / ratio))
    };
    let small = (even(width as f64 / 8.), even(height as f64 / 8.));
    format!(
        "split[back][front];[back]crop={}:{},scale={}:{},gblur=sigma=6,\
         scale={width}:{height},eq=brightness=-.1[soft];\
         [soft][front]overlay=(W-w)/2:(H-h)/2",
        edge.0, edge.1, small.0, small.1
    )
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
/// Ten bits and wide colours, tagged as HLG. Phones know this kind best.
pub const TALL: &str =
    "-color_range tv -colorspace bt2020nc -color_primaries bt2020 -color_trc arib-std-b67";
pub fn tall_encoder(kilobits: i64, rate: i64, short: i64) -> Args {
    let limits = if kilobits > 0 {
        format!(
            "-multipass fullres -b:v {kilobits}k -maxrate {}k -bufsize {}k",
            kilobits * 3 / 2,
            kilobits * 2
        )
    } else {
        // Above this TikTok is said to compress a video once more.
        let ceiling = if short <= 1080 { 35 } else { 80 };
        format!(
            "-cq 20 -b:v 0 -maxrate {ceiling}M -bufsize {}M",
            ceiling * 2
        )
    };
    words(&format!(
        "-c:v hevc_nvenc -profile:v main10 -tag:v hvc1 -pix_fmt p010le -bf 2 -preset p5 -tune hq \
         -g {} -spatial-aq 1 -rc-lookahead 16 -rc vbr {limits}",
        rate * 2
    ))
}
/// `fine` is for a picture that will be worked on once more.
pub fn encoder(kilobits: i64, rate: i64, short: i64, av1: bool, fine: bool) -> Args {
    if fine {
        return words(&format!(
            "-c:v h264_nvenc -profile:v high -bf 2 -preset p5 -tune hq -g {} -spatial-aq 1 \
             -rc vbr -cq 10 -b:v 0 -maxrate 240M -bufsize 480M",
            rate * 2
        ));
    }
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
        let make = |look: &Look, size| {
            let parts = [[0, 60], [90, 120]].map(|span| Part {
                span,
                fades: vec![],
                shot: Default::default(),
            });
            plan(look, size, (&[[0, 60], [90, 120]], &parts), 120, 60, 45)
        };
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
    /// An upright recording mirrors everything a wide one does.
    #[test]
    fn upright_recordings_keep_every_pixel_they_can() {
        let make = |look: &Look, size| {
            let parts = [Part {
                span: [0, 120],
                fades: vec![],
                shot: Default::default(),
            }];
            plan(look, size, (&[[0, 120]], &parts), 120, 60, 60)
        };
        let own = Look {
            shape: "tall".into(),
            upright: true,
            ..Look::default()
        };
        // The same shape needs no work at all.
        assert!(make(&own, (1080, 1920)).is_none());
        // Cropped to a wide video: the full width, from its middle.
        let wide = Look {
            shape: "wide".into(),
            ..own.clone()
        };
        let made = make(&wide, (1920, 1080)).unwrap();
        assert_eq!((made.crop, made.size), ([0, 656, 1080, 608], (1920, 1080)));
        // All of it between soft edges, which are at its sides now.
        let soft = Look {
            blurred: true,
            ..wide
        };
        let made = make(&soft, (1920, 1080)).unwrap();
        assert_eq!((made.crop, made.size), ([0, 0, 1080, 1920], (608, 1080)));
        assert!(backdrop((1920, 1080), made.size).contains("crop=608:342"));
        assert_eq!(soft.window(), [0., 0., 1., 1.]);
        let args = made.arguments(made.size, Path::new("")).unwrap();
        assert!(args[1] == "1080,1920", "{args:?}");
    }
    #[test]
    fn pieces_have_their_own_step_and_view() {
        let mut parts = [[0, 60], [60, 120]].map(|span| Part {
            span,
            fades: vec![],
            shot: Default::default(),
        });
        parts[1].shot.speed = 50;
        parts[1].shot.zoom = 200;
        let look = Look::default();
        let made = plan(&look, (1920, 1080), (&[[0, 120]], &parts), 120, 60, 90).unwrap();
        assert_eq!(
            made.pieces.iter().map(|p| p.step).collect::<Vec<_>>(),
            [2., 1.]
        );
        assert_eq!(made.pieces[1].view, [480., 270., 960., 540.]);
        assert!(made.pieces[1].joined && !made.pieces[0].joined && made.cuts.is_empty());
        let stand_ins = made.stand_ins(120, 60);
        assert!(stand_ins[0].ends_with("trim=end_frame=30"));
        assert!(stand_ins[1].contains("crop=960:540:480:270") && stand_ins[1].contains("PTS/0.5"));
    }
}
