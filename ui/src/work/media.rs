//! Shared parts of the jobs that read recordings and write new files.
use super::*;
use std::{
    ffi::OsString,
    io::{BufRead, Write},
    process::ChildStdin,
};

pub type Args = Vec<OsString>;
/// Split a fixed command at its spaces.
pub fn words(text: &str) -> Args {
    text.split_whitespace().map(OsString::from).collect()
}
/// Only read the named file, as MP4.
pub fn input(path: &Path) -> Args {
    if strip::is(path) {
        return strip::input(path);
    }
    let mut args = words("-protocol_whitelist file -f mov -i");
    args.push(path.into());
    args
}
pub const QUIET: u32 = HIDDEN | BELOW_NORMAL;
/// A recording can hold this many frames for each second at most.
pub const COLOURS: &str =
    "-colorspace bt709 -color_primaries bt709 -color_trc bt709 -color_range tv";

/// Progress for the window. It may have closed meanwhile.
pub fn say(message: &str) {
    let _ = writeln!(io::stdout(), "{message}");
}

/// The size and times of a file, to notice any change while it is read.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Stamp {
    pub size: u64,
    pub written: u64,
    created: u64,
}
impl Stamp {
    /// For a timeline. Its name alone says which one it is.
    pub const NONE: Self = Self {
        size: 0,
        written: 0,
        created: 0,
    };
}
pub fn stamp(path: &Path) -> Done<Stamp> {
    use std::os::windows::fs::MetadataExt;
    let about = fs::symlink_metadata(path)?;
    const REPARSE_POINT: u32 = 0x400;
    require(
        about.is_file() && about.file_attributes() & REPARSE_POINT == 0,
        "Not a regular file",
    )?;
    Ok(Stamp {
        size: about.len(),
        written: about.last_write_time(),
        created: about.creation_time(),
    })
}

/// Whether an H.264 file has a profile that Windows and graphics cards decode:
/// Baseline, Main or High, not 4:4:4 or 10-bit.
fn plain(config: &[u8]) -> bool {
    matches!(config.get(1), Some(66 | 77 | 100))
}

/// The layout of a Vesper recording.
#[derive(PartialEq)]
pub struct Layout {
    pub fps: i64,
    pub names: Vec<String>,
    /// 1080 by 1920.
    pub upright: bool,
    /// Equal for files whose pictures can follow each other as they are.
    pub decoder: (i64, Vec<u8>),
}
pub fn layout(path: &Path, frames: i64) -> Done<Layout> {
    let streams = mp4::read(path)?;
    let (video, sounds) = streams.split_first().ok_or(Fail::Bad("No streams"))?;
    let fps = video.fps().unwrap_or(0);
    require(
        RATES.contains(&fps)
            && video.codec == "avc1"
            && plain(&video.config)
            && video.recorded()
            && !video.reordered
            && video.length * fps == frames * video.scale
            && video.start == 0.,
        "Not a Vesper recording",
    )?;
    let names: Vec<_> = sounds.iter().map(|s| s.name.clone()).collect();
    let mut usual: Vec<_> = sound::ROUTES
        .into_iter()
        .filter(|r| names.iter().any(|n| n == r))
        .collect();
    if usual.len() > 1 {
        usual.insert(0, "Mix");
    }
    require(names == usual, "Unknown sound tracks")?;
    save::sound_streams(sounds, &usual, frames as f64 / fps as f64)?;
    Ok(Layout {
        fps,
        names,
        upright: video.upright(),
        decoder: (video.scale, video.config.clone()),
    })
}
/// Check a finished file: every frame, each needed keyframe, and both ends.
pub fn check_frames(path: &Path, fps: i64, frames: i64, keys: &[i64]) -> Done {
    let streams = mp4::read(path)?;
    let video = streams.first().ok_or(Fail::Bad("No streams"))?;
    require(
        video.fps() == Some(fps)
            && video.packets.len() as i64 == frames
            && !video.reordered
            && keys
                .iter()
                .all(|k| video.packets.get(*k as usize).is_some_and(|p| p.key)),
        "The result has uneven frames",
    )?;
    save::decodes(path, 0, fps, QUIET)?;
    save::decodes(path, frames - 1, fps, QUIET)
}

/// A folder next to the result that is gone when the job is.
pub struct Scratch(pub PathBuf);
impl Scratch {
    pub fn new(folder: &Path, name: &str) -> Done<Self> {
        let path = folder.join(format!(".vesper-{name}-{}", unique()));
        fs::create_dir(&path)?;
        Ok(Self(path))
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
/// A single file that is gone when the job is.
pub struct Passing(pub PathBuf);
impl Drop for Passing {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
/// Give a checked file its final name, on the same drive.
pub fn finish(output: &Path, target: &Path) -> Done {
    fs::OpenOptions::new()
        .write(true)
        .open(output)?
        .sync_all()?;
    checkpoint()?;
    Ok(save::publish(output, target)?)
}
/// A short name that is the same for the same choices.
pub fn fingerprint(text: &str) -> String {
    // FNV-1a. It must never change, or a repeat would make a second file.
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3)
    });
    format!("{hash:016x}")
}

/// Where an encoder gets its pictures.
pub enum Pictures<'a> {
    Files,
    Pipe(Stdio),
    Feed(&'a mut (dyn FnMut(&mut ChildStdin) -> Done + Send)),
}
/// Run FFmpeg and print its progress. The last argument is the output.
pub fn encode(args: Args, size: (i64, i64), seconds: i64, source: Pictures, folder: &Path) -> Done {
    let told = |done| say(&format!("Exporting {done}%"));
    encode_told(args, size, seconds, source, folder, &told)
}
/// The same, with another way to tell the percentage.
pub fn encode_told(
    mut args: Args,
    (frames, fps): (i64, i64),
    seconds: i64,
    source: Pictures,
    folder: &Path,
    told: &dyn Fn(i64),
) -> Done {
    checkpoint()?;
    let output = args.pop().ok_or(Fail::Bad("No output"))?;
    let (stdin, feed) = match source {
        Pictures::Files => (Stdio::null(), None),
        Pictures::Pipe(pipe) => (pipe, None),
        Pictures::Feed(feed) => (Stdio::piped(), Some(feed)),
    };
    let mut child = Command::new(ffmpeg())
        .args(coder::suited(args))
        .args(["-progress", "pipe:1", "-nostats"])
        .arg(output)
        .current_dir(folder)
        .creation_flags(QUIET)
        .stdin(stdin)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let limit = Duration::from_secs(seconds.max(1) as u64);
    save::guarded(&mut child, limit, |child| {
        let pipe = child.stdin.take();
        let progress = child.stdout.take().unwrap();
        let fed = thread::scope(|scope| {
            let supplier = feed.zip(pipe).map(|(feed, mut pipe)| {
                scope.spawn(move || {
                    let result = feed(&mut pipe);
                    drop(pipe);
                    result
                })
            });
            let mut shown = -1;
            for line in io::BufReader::new(progress).lines().map_while(Result::ok) {
                if let Some(time) = line.strip_prefix("out_time_us=")
                    && let Ok(time) = time.trim().parse::<i64>()
                {
                    let done = (time * fps / (frames.max(1) * 10000)).clamp(0, 99);
                    if done > shown {
                        shown = done;
                        told(done);
                    }
                }
            }
            supplier.map_or(Ok(()), |s| {
                s.join().unwrap_or(Err(Fail::Bad("The feed stopped")))
            })
        });
        let status = child.wait()?;
        checkpoint()?;
        fed?;
        require(status.success(), "Encoding failed")
    })
}

/// Decode one sound track to samples at a low rate, for measuring.
pub fn samples(path: &Path, track: usize, filter: &str) -> Done<Vec<i16>> {
    let mut args = words("-v error -nostdin");
    args.extend(input(path));
    args.extend(words(&format!("-map 0:a:{track}")));
    if !filter.is_empty() {
        args.extend(["-af".into(), filter.into()]);
    } else {
        args.extend(words("-ac 1"));
    }
    args.extend(words("-ar 2000 -f s16le pipe:1"));
    let data = run(&ffmpeg(), args, 300, QUIET)?;
    let pairs = data.as_chunks::<2>().0.iter();
    Ok(pairs.map(|v| i16::from_le_bytes(*v)).collect())
}
