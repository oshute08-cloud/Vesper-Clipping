//! Records what lies beside a clip in a video of its own: the chosen webcam,
//! and how bright an HDR game is. Only while capture runs, and for as long as
//! the replay is. FFmpeg ends by itself when this process goes, because nobody
//! reads its pictures any more, and a camera is off then.
use super::*;
use crate::webcam::{self as film, Kind, Part, RATE, Track};
use std::{
    collections::VecDeque,
    io::{BufRead, Write},
    sync::atomic::AtomicU32,
};

/// One compressed picture and when it came. For light, when it was shown.
struct Picture {
    at: i64,
    key: bool,
    /// Pictures with the same number follow each other without a gap.
    run: u32,
    data: Vec<u8>,
}
pub struct Webcam {
    kind: Kind,
    name: String,
    keep: i64,
    pictures: Mutex<VecDeque<Picture>>,
    runs: AtomicU32,
    white: Mutex<f32>,
    /// The light it holds is from an upright recording.
    upright: AtomicBool,
}
/// Whether the capture process makes upright pictures now.
pub static UPRIGHT: AtomicBool = AtomicBool::new(false);
/// Pictures of light a second.
const LIGHTS: f64 = 60.;
/// From a camera's sensor to here, about: half a picture of light, the way
/// through Windows and the encoder. Measured without the camera's own part.
const LATE: f64 = 0.05;

/// The window to look at. Zeros while no game is in front.
pub type Seen = (u64, u32);

impl Webcam {
    /// `history` is the length of the replay in seconds.
    pub fn new(name: String, history: i64) -> Self {
        Self {
            kind: Kind::Webcam,
            name,
            keep: history + 20,
            pictures: Mutex::default(),
            runs: AtomicU32::new(0),
            white: Mutex::default(),
            upright: AtomicBool::default(),
        }
    }
    /// `framing` is that of the clips.
    pub fn light(framing: String, history: i64) -> Self {
        Self {
            kind: Kind::Light,
            ..Self::new(framing, history)
        }
    }
    fn rate(&self) -> f64 {
        match self.kind {
            Kind::Webcam => RATE,
            Kind::Light => LIGHTS,
        }
    }
    pub fn watch(&self, done: &session::Gate, seen: impl Fn() -> Seen + Sync) {
        if self.kind == Kind::Light {
            // Most screens are not in HDR. Asking Windows costs next to nothing.
            while !done.wait(Duration::from_secs(1)) {
                let game = seen();
                if game.0 != 0 && display::hdr() {
                    let _ = self.record_light(game, done, &seen);
                }
            }
            return;
        }
        loop {
            // Not every camera has this size. Then take what it gives.
            for asked in [true, false] {
                let began = Instant::now();
                let _ = self.record_camera(asked, done);
                if done.is_open() || began.elapsed() > Duration::from_secs(3) {
                    break;
                }
            }
            // It may be in use, or unplugged for a moment.
            if done.wait(Duration::from_secs(3)) {
                return;
            }
        }
    }
    /// FFmpeg's options before the input. Pictures go to the card first.
    /// Otherwise the encoder needs 240 MB more.
    fn begin() -> media::Args {
        let card = if coder::nvenc() {
            ":,vendor_id=0x10de"
        } else {
            ""
        };
        media::words(&format!(
            "-v error -nostdin -filter_threads 1 -init_hw_device d3d11va=gpu{card} \
             -filter_hw_device gpu"
        ))
    }
    /// And those after it. `most` is in megabits a second.
    fn end(filters: &str, rate: f64, cq: u32, most: u32) -> media::Args {
        media::words(&format!(
            "-an -vf {filters}format=nv12,hwupload -c:v h264_nvenc -preset p3 -tune ull -delay 0 \
             -surfaces 4 -rc vbr -cq {cq} -b:v 0 -maxrate {most}M -bufsize {most}M -bf 0 \
             -g {rate} -profile:v high {} -bsf:v h264_metadata=aud=insert -f h264 pipe:1",
            media::COLOURS
        ))
    }
    fn record_camera(&self, asked: bool, done: &session::Gate) -> Done {
        let mut args = Self::begin();
        if let Some(test) = self.name.strip_prefix("test:") {
            // Other pictures instead of a camera, for checks.
            args.extend(media::words(test));
        } else {
            args.extend(media::words("-f dshow -rtbufsize 32M"));
            if asked {
                args.extend(media::words("-video_size 1280x720 -framerate 30"));
            }
            args.extend(["-i".into(), format!("video={}", self.name).into()]);
        }
        let size = format!("fps={RATE},scale=-2:'min(720,ih)':flags=fast_bilinear,");
        args.extend(Self::end(&size, RATE, 24, 6));
        self.collect(args, Stdio::null(), None, &|| done.is_open())
    }
    fn record_light(
        &self,
        game: Seen,
        done: &session::Gate,
        seen: &(impl Fn() -> Seen + Sync),
    ) -> Done {
        let upright = UPRIGHT.load(Ordering::Relaxed);
        // A plain pipe. Rust's own would pass every picture through here.
        let (frames, output) = link()?;
        let mut helper = Command::new(tool("light.exe"))
            .args([game.0.to_string(), self.name.clone()])
            .args(upright.then_some("upright"))
            .creation_flags(HIDDEN)
            .stdin(Stdio::null())
            .stdout(output)
            .stderr(Stdio::piped())
            .spawn()?;
        // "start 123 white 240.0", or nothing where there is no HDR.
        let mut line = String::new();
        let _ = io::BufReader::new(helper.stderr.take().unwrap()).read_line(&mut line);
        let words: Vec<_> = line.split_whitespace().collect();
        let begun = match words[..] {
            ["start", at, "white", nits] => at.parse::<i64>().ok().zip(nits.parse::<f32>().ok()),
            _ => None,
        };
        let result = match begun {
            Some((start, white)) => {
                {
                    // Clips have one white. Another one makes a new start.
                    let mut now = self.white.lock().unwrap();
                    let turned = self.upright.swap(upright, Ordering::Relaxed) != upright;
                    if *now != white || turned {
                        self.pictures.lock().unwrap().clear();
                    }
                    *now = white;
                }
                let mut args = Self::begin();
                args.extend(media::words(&format!(
                    "-f rawvideo -pix_fmt nv12 -s {} -r {LIGHTS} {} -i pipe:0",
                    if upright { "540x960" } else { "960x540" },
                    media::COLOURS
                )));
                args.extend(Self::end("", LIGHTS, 20, 8));
                // Windows change with the game and when it goes to the desktop.
                let turned = || UPRIGHT.load(Ordering::Relaxed) != upright;
                let over = || done.is_open() || seen() != game || turned();
                self.collect(args, frames, Some(start), &over)
            }
            None => Err(Fail::Bad("No HDR here")),
        };
        let _ = helper.kill();
        let _ = helper.wait();
        // It says no at once, so do not ask it all the time.
        if result.is_err() {
            done.wait(Duration::from_secs(4));
        }
        result
    }
    /// Run FFmpeg and hold its pictures until `over`. With a start in ticks
    /// they came evenly from then on.
    fn collect(
        &self,
        args: media::Args,
        input: Stdio,
        start: Option<i64>,
        over: &(dyn Fn() -> bool + Sync),
    ) -> Done {
        let run = self.runs.fetch_add(1, Ordering::Relaxed);
        let mut child = Command::new(ffmpeg())
            .args(coder::suited(args))
            .creation_flags(media::QUIET)
            .stdin(input)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut pipe = child.stdout.take().unwrap();
        let ended = session::Gate::default();
        thread::scope(|scope| {
            let (child, ended) = (&mut child, &ended);
            scope.spawn(move || {
                while !ended.wait(Duration::from_millis(100)) && !over() {}
                let _ = child.kill();
                let _ = child.wait();
            });
            let mut units = Units::default();
            let mut block = vec![0; 1 << 16];
            let step = frequency() as f64 / self.rate();
            let mut number = 0;
            while let Ok(n) = pipe.read(&mut block) {
                if n == 0 {
                    break;
                }
                let now = ticks();
                for (key, data) in units.feed(&block[..n]) {
                    // A picture is complete once the next one begins.
                    let at = match start {
                        Some(start) => start + (number as f64 * step) as i64,
                        None => now - step as i64,
                    };
                    number += 1;
                    self.add(Picture { at, key, run, data });
                }
            }
            ended.open();
        });
        Ok(())
    }
    fn add(&self, picture: Picture) {
        let old = picture.at - self.keep * frequency();
        let mut pictures = self.pictures.lock().unwrap();
        pictures.push_back(picture);
        while pictures.front().is_some_and(|p| p.at < old) {
            pictures.pop_front();
        }
    }
    /// Keep the pictures of a saved clip. The clip is already safe, so a
    /// failure here is not reported.
    pub fn save(&self, notes: &Path, clip: &Path, from: i64, to: i64) {
        let _ = self.store(notes, clip, from, to);
    }
    fn store(&self, notes: &Path, clip: &Path, from: i64, to: i64) -> Done {
        let (second, rate) = (frequency() as f64, self.rate());
        // Each run becomes a video of its own: its times and pictures.
        let mut runs: Vec<(u32, Vec<i64>, Vec<u8>)> = vec![];
        {
            let pictures = self.pictures.lock().unwrap();
            let start = (pictures.iter()).rposition(|p| p.key && p.at <= from);
            for picture in pictures.iter().skip(start.unwrap_or(0)) {
                if picture.at >= to {
                    break;
                }
                if runs.last().is_none_or(|r| r.0 != picture.run) {
                    runs.push((picture.run, vec![], vec![]));
                }
                let (_, times, data) = runs.last_mut().unwrap();
                // The oldest ones may have lost their keyframe.
                if times.is_empty() && !picture.key {
                    continue;
                }
                times.push(picture.at);
                data.extend_from_slice(&picture.data);
            }
        }
        // What came before the clip has nothing to show in it.
        runs.retain(|(_, times, _)| times.len() > 5 && times.last().is_some_and(|t| *t > from));
        require(!runs.is_empty(), "No pictures")?;
        let about = film::file(notes, self.kind, clip).ok_or(Fail::Bad("No name"))?;
        fs::create_dir_all(film::folder(notes, self.kind))?;
        let length = (to - from) as f64 / second;
        let (mut parts, mut wide) = (vec![], 1.);
        for (i, (_, times, data)) in runs.into_iter().enumerate() {
            // A camera's pictures come unevenly, but were taken evenly. The
            // middle of all is the best guess for when the first one was.
            let mut first: Vec<f64> = (times.iter().enumerate())
                .map(|(i, at)| (at - from) as f64 / second - i as f64 / rate)
                .collect();
            let half = first.len() / 2;
            let late = if self.kind == Kind::Webcam { LATE } else { 0. };
            let at = *first.select_nth_unstable_by(half, f64::total_cmp).1 - late;
            let video = about.with_extension(format!("{i}.mp4"));
            let raw = media::Passing(about.with_extension("h264"));
            fs::File::create(&raw.0)?.write_all(&data)?;
            let mut args = media::words(&format!("-v error -nostdin -y -r {rate} -f h264 -i"));
            args.push(raw.0.clone().into());
            args.extend(media::words("-c copy -movflags +faststart -f mp4"));
            args.push(video.clone().into());
            run(&ffmpeg(), args, 30, media::QUIET)?;
            let made = mp4::read(&video)?;
            let picture = made.first().ok_or(Fail::Bad("No picture"))?;
            wide = picture.width as f32 / picture.height.max(1) as f32;
            let end = at + times.len() as f64 / rate;
            // The last picture is still on its way when a clip is saved.
            let rest = if self.kind == Kind::Webcam { 0.2 } else { 0.1 };
            parts.push(Part {
                file: video,
                at,
                from: at.max(0.),
                to: (end + rest).min(length),
            });
        }
        let track = Track {
            clip: clip.into(),
            wide,
            white: *self.white.lock().unwrap(),
            parts,
        };
        Ok(crate::library::store(&about, &track)?)
    }
}

/// Finds whole pictures in a stream where each begins with a delimiter.
#[derive(Default)]
struct Units {
    held: Vec<u8>,
    /// How far this was searched.
    seen: usize,
}
impl Units {
    fn feed(&mut self, block: &[u8]) -> Vec<(bool, Vec<u8>)> {
        self.held.extend_from_slice(block);
        let mut found = vec![];
        let mut at = self.seen.max(3);
        while at + 4 < self.held.len() {
            // Four bytes of start code, then the delimiter's own number.
            if self.held[at..].starts_with(&[0, 0, 0, 1, 9]) {
                let rest = self.held.split_off(at);
                let whole = std::mem::replace(&mut self.held, rest);
                found.push((holds_key(&whole), whole));
                at = 3;
            } else {
                at += 1;
            }
        }
        self.seen = at;
        found
    }
}
fn holds_key(data: &[u8]) -> bool {
    data.windows(4)
        .any(|w| w[..3] == [0, 0, 1] && w[3] & 31 == 5)
}

/// Remove the pictures of clips that have been gone for a month.
pub fn tidy(notes: &Path, kind: Kind) {
    let old = Duration::from_secs(30 * 86400);
    for entry in fs::read_dir(film::folder(notes, kind))
        .into_iter()
        .flatten()
        .flatten()
    {
        let path = entry.path();
        let aged = (entry.metadata().and_then(|m| m.modified()))
            .is_ok_and(|t| t.elapsed().is_ok_and(|a| a > old));
        if !aged || path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let Some(track) = crate::library::read::<Track>(&path) else {
            continue;
        };
        let clip = track.clip;
        if !clip.exists() && clip.parent().is_some_and(Path::is_dir) {
            let own = film::folder(notes, kind);
            for part in track.parts.iter().filter(|p| p.file.parent() == Some(&own)) {
                let _ = fs::remove_file(&part.file);
            }
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pictures_come_whole_in_any_blocks() {
        let picture = |key: bool, n: u8| {
            let mut data = vec![0, 0, 0, 1, 9, 16];
            if key {
                data.extend([0, 0, 0, 1, 0x67, 1, 0, 0, 0, 1, 0x68, 2]);
            }
            data.extend([0, 0, 1, if key { 0x65 } else { 0x61 }, n, n, n]);
            data
        };
        let all = [
            picture(true, 7),
            picture(false, 8),
            picture(true, 9),
            picture(false, 1),
        ];
        let stream = all.concat();
        for size in [1, 2, 5, 13, 400] {
            let mut units = Units::default();
            let found: Vec<_> = stream.chunks(size).flat_map(|b| units.feed(b)).collect();
            // The last one is still open.
            assert_eq!(found.len(), 3, "{size}");
            for (i, (key, data)) in found.iter().enumerate() {
                assert_eq!((*key, data), (i % 2 == 0, &all[i]));
            }
        }
    }
    #[test]
    fn only_the_replay_stays_in_memory() {
        let camera = Webcam::new("none".into(), 15);
        for i in 0..100 {
            camera.add(Picture {
                at: i * frequency(),
                key: i % 2 == 0,
                run: 0,
                data: vec![0; 10],
            });
        }
        assert_eq!(camera.pictures.lock().unwrap().len(), 36);
    }
}
