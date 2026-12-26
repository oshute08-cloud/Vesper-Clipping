//! Puts videos in a row as one new file that Studio can edit. They are only
//! read. The pictures of Vesper recordings are copied. Only a video from
//! elsewhere, or with another frame rate, is encoded, and that once: what is
//! on the timeline already never is again.
use super::{media::*, *};
use std::{collections::HashMap, io::Write};

const LONGEST: f64 = 3600.;

#[derive(serde::Deserialize)]
pub struct Wish {
    first: PathBuf,
    next: Vec<PathBuf>,
    target: PathBuf,
    /// Where to write the first frame of each video, as a JSON list.
    #[serde(default)]
    marks: Option<PathBuf>,
    /// Pictures a second, for one video that goes on a timeline.
    #[serde(default)]
    rate: Option<i64>,
    /// And the pictures of that timeline.
    #[serde(default)]
    frame: edit::Frame,
}
const MOST: usize = 64;
pub struct Source {
    pub path: PathBuf,
    key: Stamp,
    /// Pictures at the rate of the result.
    pub frames: i64,
    /// Which sound stream holds each track.
    pub tracks: HashMap<String, usize>,
    /// Its colours have to be brought back to those of a recording.
    tall: bool,
    /// The picture that suits it.
    pub frame: edit::Frame,
    /// Set for a Vesper recording.
    layout: Option<media::Layout>,
}

pub fn open(path: &Path, rate: Option<i64>) -> Done<Source> {
    require(path.is_absolute(), "Unknown video")?;
    let key = stamp(path)?;
    let streams = mp4::read(path)?;
    let video = streams
        .iter()
        .find(|s| s.video)
        .ok_or(Fail::Bad("No picture"))?;
    let packets = video.packets.len() as i64;
    let layout = layout(path, packets).ok();
    let same = layout
        .as_ref()
        .is_some_and(|l| rate.is_none_or(|r| r == l.fps));
    let frames = match rate {
        Some(rate) if !same => (video.seconds * rate as f64).floor() as i64,
        _ => packets,
    };
    let mut tracks = HashMap::new();
    match &layout {
        Some(l) => tracks.extend(l.names.iter().cloned().zip(0..)),
        // Any other video has one sound at most that matters here.
        None if streams.iter().any(|s| !s.video) => {
            tracks.insert("Game".into(), 0);
        }
        None => {}
    }
    Ok(Source {
        path: path.into(),
        key,
        frames,
        tracks,
        tall: video.tall,
        frame: video.frame(),
        layout,
    })
}
/// What a timeline needs to know about a video before it is there.
pub struct About {
    pub frames: i64,
    /// Separate tracks. A video from elsewhere counts as one from a game.
    pub names: Vec<String>,
    /// Its pictures can be shown as they are.
    pub fits: bool,
}
pub fn about(path: &Path, rate: i64, frame: edit::Frame) -> Done<About> {
    let source = open(path, Some(rate))?;
    require(source.frames > 0, "The video is empty")?;
    let streams = mp4::read(path)?;
    let fits = source.layout.as_ref().is_some_and(|l| l.fps == rate)
        && streams
            .first()
            .is_some_and(|v| strip::suits(v, rate, frame));
    let has = |r: &&str| source.tracks.contains_key(*r);
    Ok(About {
        frames: source.frames,
        names: (sound::ROUTES.into_iter().filter(has).map(Into::into)).collect(),
        fits,
    })
}
/// The pictures of a timeline that starts with this video.
pub fn frame(path: &Path) -> Done<edit::Frame> {
    Ok(open(path, None)?.frame)
}
/// The rate of a timeline that starts with this video.
pub fn rate(path: &Path) -> Done<i64> {
    let source = open(path, None)?;
    if let Some(layout) = &source.layout {
        return Ok(layout.fps);
    }
    // From elsewhere. Phones and downloads rarely go beyond 60.
    let streams = mp4::read(path)?;
    let video = streams.iter().find(|s| s.video);
    let rate = video.map_or(0., |v| v.packets.len() as f64 / v.seconds.max(0.001));
    Ok(if rate > 75. { 120 } else { 60 })
}
/// The first picture of a video from elsewhere, to show until it is converted.
pub fn poster(path: &Path, (rate, frame): (i64, edit::Frame), target: &Path) -> Done {
    let mut source = open(path, Some(rate))?;
    source.frames = 1;
    let folder = target.parent().ok_or(Fail::Bad("No folder"))?;
    let part = target.with_extension(format!("{}.tmp", unique()));
    encode_told(
        converting(&source, (rate, frame), &part),
        (1, rate),
        20,
        Pictures::Files,
        folder,
        &|_| {},
    )?;
    fs::rename(part, target)?;
    Ok(())
}
/// A small video of how bright an HDR one is, like those from lab/light.cpp.
fn keep_light(source: &Source, upright: bool, target: &Path, folder: &Path) -> Done {
    use crate::webcam::{Kind, Part, Track, file};
    let Some(notes) = std::env::var_os("VESPER_NOTES") else {
        return Ok(());
    };
    let about = file(Path::new(&notes), Kind::Light, &source.path).ok_or(Fail::Bad("No name"))?;
    let made = target.with_extension("light.mp4");
    let streams = mp4::read(&source.path)?;
    let seconds = streams.first().map_or(0., |v| v.seconds);
    let mut args = words("-v error -xerror -nostdin -y");
    args.extend(words(coder::reader()));
    args.extend(input(&source.path));
    // In times white, as a logarithm. The space around another shape is dark.
    let level = "st(0,max(max(r(X,Y),g(X,Y)),b(X,Y)));\
                 clip((log(max(ld(0),0.001))/log(2)+.25)/5,0,.95)";
    let (w, h) = if upright { (540, 960) } else { (960, 540) };
    args.extend(words(&format!(
        "-map 0:v:0 -an -vf fps=30:start_time=0,\
         scale={w}:{h}:force_original_aspect_ratio=decrease:flags=bilinear,pad={w}:{h}:-1:-1,setsar=1,\
         zscale=t=linear:npl=203,format=gbrpf32le,zscale=p=bt709,format=gbrpf32le,\
         geq=r='{level}':g='{level}':b='{level}',\
         format=rgb24,format=yuv420p \
         -c:v h264_nvenc -preset p3 -rc vbr -cq 16 -b:v 0 -bf 0 -g 30 {COLOURS} -f mp4"
    )));
    args.push(made.clone().into());
    let frames = (seconds * 30.) as i64;
    encode_told(
        args,
        (frames, 30),
        120 + frames,
        Pictures::Files,
        folder,
        &|_| {},
    )?;
    let part = Part {
        file: made,
        at: 0.,
        from: 0.,
        to: seconds,
    };
    crate::library::store(
        &about,
        &Track {
            clip: source.path.clone(),
            wide: w as f32 / h as f32,
            parts: vec![part],
            white: 203.,
        },
    )?;
    Ok(())
}
/// Every track that one of them has, with a Mix when there are several.
pub fn names(sources: &[Source]) -> Vec<&'static str> {
    let mut all: Vec<_> = sound::ROUTES
        .into_iter()
        .filter(|r| sources.iter().any(|s| s.tracks.contains_key(*r)))
        .collect();
    if all.len() > 1 {
        all.insert(0, "Mix");
    }
    all
}
/// Filters that put each track of the sources in a row, each exactly as long
/// as its pictures. `at` is the input of the first source.
pub fn sounds(sources: &[Source], names: &[&str], fps: i64, at: usize) -> Vec<String> {
    let mut graph = vec![];
    for (n, name) in names.iter().enumerate() {
        let shape = if *name == "Mic" { "mono" } else { "stereo" };
        let mut row = String::new();
        for (i, source) in sources.iter().enumerate() {
            // A file with one track has no Mix of its own.
            let track = source
                .tracks
                .get(*name)
                .copied()
                .or_else(|| (*name == "Mix" && !source.tracks.is_empty()).then_some(0));
            let from = track.map_or(format!("anullsrc=r={}:cl=stereo,", sound::RATE), |t| {
                format!("[{}:a:{t}]", at + i)
            });
            let samples = source.frames * sound::RATE / fps;
            graph.push(format!(
                "{from}aresample={},aformat=sample_fmts=fltp:channel_layouts={shape},apad,\
                 atrim=end_sample={samples},asetpts=PTS-STARTPTS[s{n}_{i}]",
                sound::RATE
            ));
            row += &format!("[s{n}_{i}]");
        }
        graph.push(format!("{row}concat=n={}:v=0:a=1[a{n}]", sources.len()));
    }
    graph
}

/// Make the pictures of one video fit behind Vesper recordings.
fn convert(
    source: &Source,
    (fps, frame): (i64, edit::Frame),
    output: &Path,
    folder: &Path,
    told: &dyn Fn(i64),
) -> Done {
    let frames = source.frames;
    let args = converting(source, (fps, frame), output);
    let limit = 120 + frames / 10;
    encode_told(args, (frames, fps), limit, Pictures::Files, folder, told)?;
    check_frames(output, fps, frames, &[0])
}
fn converting(source: &Source, (fps, frame): (i64, edit::Frame), output: &Path) -> Args {
    let frames = source.frames;
    let (w, h) = frame.size();
    let mut args = words("-v error -xerror -nostdin -n");
    args.extend(words(coder::reader()));
    args.extend(input(&source.path));
    // White stays white, and only what is brighter than that gets less so.
    let light = if source.tall {
        "zscale=t=linear:npl=203,format=gbrpf32le,zscale=p=bt709,\
         tonemap=mobius:param=0.9:desat=0,zscale=t=iec61966-2-1:m=bt709:r=tv,"
    } else {
        ""
    };
    let graph = format!(
        "[0:v:0]fps={fps}:start_time=0,\
         scale={w}:{h}:force_original_aspect_ratio=decrease:flags=lanczos,\
         pad={w}:{h}:-1:-1,setsar=1,{light}format=yuv420p,tpad=stop_mode=clone:stop=-1,\
         trim=end_frame={frames},setpts=N/({fps}*TB)[v]"
    );
    args.extend(["-filter_complex".into(), graph.into()]);
    // Edited and exported again later, so this step keeps more detail. A
    // slower preset looks no better here and takes twice as long.
    args.extend(words(&format!(
        "-map [v] -an -c:v h264_nvenc -preset p3 -tune hq -profile:v high -rc vbr -cq 17 \
         -b:v 0 -maxrate 60M -bufsize 120M -bf 0 -g {fps} -forced-idr 1 {COLOURS} \
         -frames:v {frames} -video_track_timescale {} -f mp4",
        fps * 1000
    )));
    args.push(output.into());
    args
}

pub fn main(wish: &Wish) -> Done {
    require(wish.next.len() < MOST, "Too many videos")?;
    let mut first = open(&wish.first, None)?;
    let fps = match (wish.rate, &first.layout) {
        (None, Some(layout)) => {
            require(!wish.next.is_empty(), "Nothing to add")?;
            layout.fps
        }
        (wanted, _) => {
            let fps = wanted.map_or_else(|| rate(&wish.first), Ok)?;
            require(RATES.contains(&fps), "Unknown frame rate")?;
            first = open(&wish.first, Some(fps))?;
            fps
        }
    };
    let mut sources = vec![first];
    for path in &wish.next {
        sources.push(open(path, Some(fps))?);
    }
    // One for a timeline takes its shape, several take that of the first.
    let frame = match wish.rate {
        Some(_) => wish.frame,
        None => sources[0].frame,
    };
    let ready = |s: &Source| {
        let layout = s.layout.as_ref();
        layout.is_some_and(|l| (l.fps, l.frame) == (fps, frame))
    };
    let mut starts = vec![];
    let mut total = 0;
    for source in &sources {
        require(source.frames > 0, "One of the videos is empty")?;
        starts.push(total);
        total += source.frames;
    }
    require(
        total as f64 / fps as f64 <= LONGEST,
        "Together they are too long",
    )?;
    let folder = wish.target.parent().ok_or(Fail::Bad("No folder"))?;
    if wish.target.exists() {
        return Err(Fail::Exists);
    }
    // Encoded pictures can need up to 60 Mbps, and are there twice for a while.
    let most: u64 = (sources.iter())
        .map(|s| match ready(s) {
            true => s.key.size + s.key.size / 10,
            false => (s.frames / fps + 1) as u64 * 16_000_000,
        })
        .sum();
    if free_space(folder)? < most + (256 << 20) {
        return Err(Fail::Space);
    }
    let names = names(&sources);
    let work = Scratch::new(folder, "append")?;
    let output = work.0.join("append.partial");
    let much: i64 = sources.iter().filter(|s| !ready(s)).map(|s| s.frames).sum();
    let mut done = 0;
    let mut list = fs::File::create_new(work.0.join("list"))?;
    list.write_all(b"ffconcat version 1.0\n")?;
    for (i, source) in sources.iter().enumerate() {
        let mut file = source.path.clone();
        if !ready(source) {
            file = work.0.join(format!("{i}.partial"));
            let told = |part: i64| {
                let all = (done * 100 + part * source.frames) / much.max(1);
                let what = if wish.rate.is_some() {
                    "Converting a clip"
                } else {
                    "Adding"
                };
                say(&format!("{what} · {all}%"));
            };
            convert(source, (fps, frame), &file, &work.0, &told)?;
            done += source.frames;
        }
        let path = file.to_string_lossy().replace('\\', "/");
        require(!path.contains(['\n', '\r']), "Unknown video")?;
        let seconds = source.frames as f64 / fps as f64;
        let path = path.replace('\'', "'\\''");
        write!(list, "file 'file:{path}'\nduration {seconds:.9}\n")?;
    }
    drop(list);
    say("Putting it on the timeline");
    // Each clip keeps its own headers before every keyframe, so it does not
    // matter whether they were encoded alike.
    let mut args = words(
        "-v error -xerror -nostdin -n -protocol_whitelist file -f concat -safe 0 \
         -auto_convert 1 -i",
    );
    args.push(work.0.join("list").into());
    for source in &sources {
        args.extend(input(&source.path));
    }
    let graph = sounds(&sources, &names, fps, 1);
    if !graph.is_empty() {
        args.extend(["-filter_complex".into(), graph.join(";").into()]);
    }
    let step = format!("N/({fps}*TB)");
    args.extend(words(&format!(
        "-map 0:v:0 -c:v copy -bsf:v setts=pts={step}:dts={step}:duration=1/({fps}*TB)"
    )));
    for i in 0..names.len() {
        args.extend(words(&format!("-map [a{i}]")));
    }
    if !names.is_empty() {
        args.extend(sound::describe(&names).into_iter().map(Into::into));
        args.extend(words("-c:a aac"));
    }
    args.extend(words(&format!(
        "-frames:v {total} -video_track_timescale {} -f mp4",
        fps * 1000
    )));
    args.push(output.clone().into());
    let limit = 120 + total / 10;
    encode_told(args, (total, fps), limit, Pictures::Files, &work.0, &|_| {})?;
    let made = layout(&output, total)?;
    require(made.fps == fps && made.names == names, "Unexpected result")?;
    check_frames(&output, fps, total, &starts)?;
    for source in &sources {
        require(stamp(&source.path)? == source.key, "A video has changed")?;
    }
    if let Some(marks) = &wish.marks {
        fs::write(marks, serde_json::to_vec(&starts)?)?;
    }
    finish(&output, &wish.target)?;
    if wish.rate.is_some() {
        // Only stands in for the original, which has the inputs and a name.
        // How bright an HDR video was is kept, so nobody has to guess later.
        if sources[0].tall {
            let _ = keep_light(&sources[0], frame.upright, &wish.target, folder);
        }
        return Ok(());
    }
    credit(&wish.target);
    let lengths = (sources.iter()).map(|s| [0., s.frames as f64 / fps as f64]);
    let clips: Vec<_> = (sources.iter().map(|s| s.path.clone()))
        .zip(lengths)
        .collect();
    keep_inputs(&wish.target, &clips);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn source(tracks: &[&str], frames: i64) -> Source {
        Source {
            path: PathBuf::new(),
            key: stamp(&std::env::current_exe().unwrap()).unwrap(),
            frames,
            tracks: tracks.iter().map(|t| t.to_string()).zip(0..).collect(),
            tall: false,
            frame: edit::Frame::default(),
            layout: None,
        }
    }
    #[test]
    fn tracks_of_both_are_kept_and_gaps_are_silent() {
        let both = vec![source(&["Mix", "Game", "Mic"], 60), source(&["Game"], 30)];
        let found = names(&both);
        assert_eq!(found, ["Mix", "Game", "Mic"]);
        let graph = sounds(&both, &found, 60, 1);
        assert!(graph[0].starts_with("[1:a:0]") && graph[0].contains("end_sample=48000"));
        // The only track of the second file stands in for its Mix.
        assert!(graph[1].starts_with("[2:a:0]") && graph[1].contains("end_sample=24000"));
        assert!(graph[7].starts_with("anullsrc") && graph[7].contains("mono"));
        assert_eq!(
            names(&[source(&["Game"], 1), source(&["Game"], 1)]),
            ["Game"]
        );
        assert!(names(&[source(&[], 1), source(&[], 1)]).is_empty());
    }
}
