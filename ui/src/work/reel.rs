//! Makes one highlight reel from the best seconds of several clips. The clips
//! are only read. Each gives its best moment: the one the Library knows about,
//! or else the loudest. The reel is a new 1080p60 file with short blends.
use super::{media::*, *};

const FPS: i64 = 60;
const RATE: i64 = sound::RATE;
/// 0.3 seconds.
const BLEND: i64 = 18;
const MOST: usize = 12;
/// Quiet blends between most clips, with one that moves now and then.
const STYLES: [&str; 4] = ["fade", "smoothleft", "fade", "smoothup"];

#[derive(serde::Deserialize)]
pub struct Wish {
    clips: Vec<Clip>,
    each: f64,
}
#[derive(serde::Deserialize)]
struct Clip {
    path: PathBuf,
    #[serde(default)]
    at: Option<f64>,
}
struct Part {
    path: PathBuf,
    key: Stamp,
    start: f64,
    frames: i64,
    sound: bool,
}

/// The middle of the loudest second.
fn loudest(path: &Path, length: f64) -> Done<f64> {
    let pcm = samples(path, 0, "")?;
    let (mut best, mut at) = (-1., length / 2.);
    for (i, second) in pcm.windows(2000).step_by(500).enumerate() {
        let level = second.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>();
        if level > best * 1.05 {
            (best, at) = (level, i as f64 / 4. + 0.5);
        }
    }
    Ok(at)
}
/// Where to cut, in seconds. Most of it leads up to the moment.
fn window(at: f64, length: f64, each: f64) -> (f64, f64) {
    let each = each.min(length);
    ((at - each * 0.65).max(0.).min(length - each), each)
}
/// Filters for the parts, which already begin at their start.
fn graph(parts: &[(i64, bool)], frame: edit::Frame) -> (String, i64) {
    let (w, h) = frame.size();
    let mut out = vec![];
    let seconds = |frames: i64| frames as f64 / FPS as f64;
    for (i, (frames, sound)) in parts.iter().enumerate() {
        // Later steps expect every part to have exactly this many frames.
        out.push(format!(
            "[{i}:v]fps={FPS}:start_time=0,\
             scale={w}:{h}:force_original_aspect_ratio=decrease:flags=lanczos,\
             pad={w}:{h}:-1:-1,setsar=1,format=yuv420p,tpad=stop_mode=clone:stop=-1,\
             trim=end_frame={frames},setpts=PTS-STARTPTS,settb=1/{FPS}[v{i}]"
        ));
        let source = if *sound {
            format!("[{i}:a:0]")
        } else {
            format!("anullsrc=r={RATE}:cl=stereo,")
        };
        out.push(format!(
            "{source}aresample={RATE},aformat=sample_fmts=fltp:channel_layouts=stereo,apad,\
             atrim=end_sample={},asetpts=PTS-STARTPTS[a{i}]",
            frames * RATE / FPS
        ));
    }
    let (mut video, mut audio, mut total) = ("v0".to_string(), "a0".to_string(), parts[0].0);
    for (i, (frames, _)) in parts.iter().enumerate().skip(1) {
        let style = STYLES[(i - 1) % STYLES.len()];
        out.push(format!(
            "[{video}][v{i}]xfade=transition={style}:duration={}:offset={},\
             format=yuv420p[x{i}]",
            seconds(BLEND),
            seconds(total - BLEND)
        ));
        out.push(format!(
            "[{audio}][a{i}]acrossfade=ns={}:c1=qsin:c2=qsin[y{i}]",
            BLEND * RATE / FPS
        ));
        (video, audio) = (format!("x{i}"), format!("y{i}"));
        total += frames - BLEND;
    }
    let end = seconds(total);
    out.push(format!(
        "[{video}]fade=t=in:d=0.3,fade=t=out:st={}:d=0.5[v]",
        end - 0.5
    ));
    out.push(format!(
        "[{audio}]afade=t=in:d=0.2,afade=t=out:st={}:d=0.6,alimiter=limit=0.95:latency=1[a]",
        end - 0.6
    ));
    (out.join(";"), total)
}

pub fn main(folder: &Path, wish: &Wish) -> Done {
    require(
        (2..=MOST).contains(&wish.clips.len()) && (2. ..=20.).contains(&wish.each),
        "A reel needs 2 to 12 clips",
    )?;
    let mut parts = vec![];
    // Only a reel of nothing but upright clips is upright, and it is as fine as
    // the coarsest of them.
    let (mut upright, mut lines) = (true, 2160);
    for (i, clip) in wish.clips.iter().enumerate() {
        let count = wish.clips.len();
        say(&format!("Finding highlights {} / {count}", i + 1));
        let path = &clip.path;
        require(path.is_absolute(), "Unknown clip")?;
        let key = stamp(path)?;
        let streams = mp4::read(path)?;
        let sound = streams.iter().any(|s| !s.video);
        let video = streams.iter().find(|s| s.video);
        let video = video.ok_or(Fail::Bad("No picture"))?;
        let length = video.seconds;
        let at = match clip.at {
            Some(at) => at,
            None if sound => loudest(path, length)?,
            None => length / 2.,
        };
        require(at.is_finite() && at >= 0., "Unknown moment")?;
        let (start, span) = window(at, length, wish.each);
        let frames = (span * FPS as f64) as i64;
        if frames >= BLEND * 3 {
            upright &= video.upright();
            lines = lines.min(video.frame().lines);
            parts.push(Part {
                path: path.clone(),
                key,
                start,
                frames,
                sound,
            });
        }
    }
    require(parts.len() > 1, "A reel needs two clips")?;
    // Reels before version 2 could have colours that Windows cannot play. The
    // same clips must be able to make a new one.
    let about: Vec<_> = parts
        .iter()
        .map(|p| format!("{:?} {:?} {} {}", p.path, p.key, p.start, p.frames))
        .collect();
    let target = folder.join(format!(
        "Reel-{}.mp4",
        fingerprint(&format!("2\n{}", about.join("\n")))
    ));
    if target.exists() {
        return Err(Fail::Exists);
    }
    let lengths: Vec<_> = parts.iter().map(|p| (p.frames, p.sound)).collect();
    let (graph, total) = graph(&lengths, edit::Frame { upright, lines });
    if (free_space(folder)? as f64) < total as f64 / FPS as f64 * 4e6 + 256e6 {
        return Err(Fail::Space);
    }
    let work = Scratch::new(folder, "reel")?;
    let output = work.0.join("reel.partial");
    let mut args = words("-v error -nostdin -n");
    for part in &parts {
        let length = part.frames as f64 / FPS as f64 + 0.5;
        args.extend(words(&format!("-ss {:.6} -t {length:.6}", part.start)));
        args.extend(input(&part.path));
    }
    args.extend(["-filter_complex".into(), graph.into()]);
    args.extend(words(&format!(
        "-map [v] -map [a] -frames:v {total} -c:v h264_nvenc -preset p5 -tune hq -profile:v high \
         -rc vbr -cq 20 -b:v 0 -maxrate 30M -bufsize 60M -bf 0 -g {FPS} {COLOURS} \
         -video_track_timescale {} -c:a aac -b:a 192k -metadata:s:a:0 handler_name=Game \
         -movflags +faststart -f mp4",
        FPS * 1000
    )));
    args.push(output.clone().into());
    encode(args, (total, FPS), 120 + total, Pictures::Files, &work.0)?;
    say("Checking the reel");
    let made = layout(&output, total)?;
    require(made.fps == FPS && made.names == ["Game"], "Unexpected reel")?;
    for part in &parts {
        require(stamp(&part.path)? == part.key, "A clip has changed")?;
    }
    finish(&output, &target)?;
    credit(&target);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_stay_inside_the_clip() {
        assert_eq!(window(0., 60., 6.), (0., 6.));
        assert_eq!(window(60., 60., 6.), (54., 6.));
        assert_eq!(window(3., 4., 6.), (0., 4.));
        assert!((30. - window(30., 60., 6.).0 - 3.9).abs() < 1e-9);
    }
}
