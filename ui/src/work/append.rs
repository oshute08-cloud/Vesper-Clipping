//! Puts another video behind a recording, as one new file that Studio can
//! edit. Both are only read. Pictures are copied when the two were recorded
//! alike, and encoded again when they were not.
use super::{media::*, *};
use std::{collections::HashMap, io::Write};

const LONGEST: f64 = 3600.;

#[derive(serde::Deserialize)]
pub struct Wish {
    first: PathBuf,
    next: PathBuf,
    target: PathBuf,
}
struct Source {
    path: PathBuf,
    key: Stamp,
    /// Pictures at the rate of the result.
    frames: i64,
    /// Which sound stream holds each track.
    tracks: HashMap<String, usize>,
    /// Set for a Vesper recording.
    layout: Option<media::Layout>,
}

fn open(path: &Path, rate: Option<i64>) -> Done<Source> {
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
        layout,
    })
}
/// Every track that one of them has, with a Mix when there are several.
fn names(sources: &[Source]) -> Vec<&'static str> {
    let mut all: Vec<_> = sound::ROUTES
        .into_iter()
        .filter(|r| sources.iter().any(|s| s.tracks.contains_key(*r)))
        .collect();
    if all.len() > 1 {
        all.insert(0, "Mix");
    }
    all
}
/// Filters that put each track of both sources in a row, each exactly as long
/// as its pictures. `at` is the input of the first source.
fn sounds(sources: &[Source], names: &[&str], fps: i64, at: usize) -> Vec<String> {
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

pub fn main(wish: &Wish) -> Done {
    let first = open(&wish.first, None)?;
    let layout_of = |s: &Source| s.layout.as_ref().map(|l| (l.fps, l.decoder.clone()));
    let (fps, _) = layout_of(&first).ok_or(Fail::Bad("Not a Vesper recording"))?;
    let next = open(&wish.next, Some(fps))?;
    let alike = layout_of(&first) == layout_of(&next);
    let sources = [first, next];
    let (start, total) = (sources[0].frames, sources[0].frames + sources[1].frames);
    require(sources[1].frames > 0, "The second video is empty")?;
    require(
        total as f64 / fps as f64 <= LONGEST,
        "Together they are too long",
    )?;
    let folder = wish.target.parent().ok_or(Fail::Bad("No folder"))?;
    if wish.target.exists() {
        return Err(Fail::Exists);
    }
    let size: u64 = sources.iter().map(|s| s.key.size).sum();
    // Encoded pictures can need up to 60 Mbps.
    let most = if alike {
        size + size / 10
    } else {
        (total / fps) as u64 * 8_000_000
    };
    if free_space(folder)? < most + (256 << 20) {
        return Err(Fail::Space);
    }
    let names = names(&sources);
    let work = Scratch::new(folder, "append")?;
    let output = work.0.join("append.partial");
    let mut args = words("-v error -xerror -nostdin -n");
    let mut graph;
    if alike {
        let mut list = fs::File::create_new(work.0.join("list"))?;
        list.write_all(b"ffconcat version 1.0\n")?;
        for source in &sources {
            let path = source.path.to_string_lossy().replace('\\', "/");
            require(!path.contains(['\n', '\r']), "Unknown video")?;
            let seconds = source.frames as f64 / fps as f64;
            let path = path.replace('\'', "'\\''");
            write!(list, "file 'file:{path}'\nduration {seconds:.9}\n")?;
        }
        args.extend(words(
            "-protocol_whitelist file -f concat -safe 0 -auto_convert 0 -i",
        ));
        args.push(work.0.join("list").into());
        graph = sounds(&sources, &names, fps, 1);
    } else {
        graph = sounds(&sources, &names, fps, 0);
        let mut row = String::new();
        for (i, source) in sources.iter().enumerate() {
            graph.push(format!(
                "[{i}:v:0]fps={fps}:start_time=0,\
                 scale=1920:1080:force_original_aspect_ratio=decrease:flags=lanczos,\
                 pad=1920:1080:-1:-1,setsar=1,format=yuv420p,tpad=stop_mode=clone:stop=-1,\
                 trim=end_frame={},setpts=N/({fps}*TB)[v{i}]",
                source.frames
            ));
            row += &format!("[v{i}]");
        }
        graph.push(format!(
            "{row}concat=n=2:v=1:a=0,setpts=N/({fps}*TB),fps={fps}[v]"
        ));
    }
    for source in &sources {
        args.extend(input(&source.path));
    }
    if !graph.is_empty() {
        args.extend(["-filter_complex".into(), graph.join(";").into()]);
    }
    if alike {
        let step = format!("N/({fps}*TB)");
        args.extend(words(&format!(
            "-map 0:v:0 -c:v copy -bsf:v setts=pts={step}:dts={step}:duration=1/({fps}*TB)"
        )));
    } else {
        // Edited and exported again later, so this step keeps more detail.
        args.extend(words(&format!(
            "-map [v] -c:v h264_nvenc -preset p5 -tune hq -profile:v high -rc vbr -cq 17 \
             -b:v 0 -maxrate 60M -bufsize 120M -bf 0 -g {fps} \
             -forced-idr 1 -force_key_frames {:.6} {COLOURS}",
            (start as f64 - 0.5) / fps as f64
        )));
    }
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
    encode(
        args,
        (total, fps),
        120 + total / 10,
        Pictures::Files,
        &work.0,
    )?;
    say("Checking the video");
    let made = layout(&output, total)?;
    require(made.fps == fps && made.names == names, "Unexpected result")?;
    check_frames(&output, fps, total, &[0, start])?;
    for source in &sources {
        require(stamp(&source.path)? == source.key, "A video has changed")?;
    }
    finish(&output, &wish.target)?;
    credit(&wish.target);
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
            layout: None,
        }
    }
    #[test]
    fn tracks_of_both_are_kept_and_gaps_are_silent() {
        let both = [source(&["Mix", "Game", "Mic"], 60), source(&["Game"], 30)];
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
