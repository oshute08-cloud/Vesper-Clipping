//! Records the chosen webcam while capture runs, for as long as the replay is.
//! The camera is on only then. FFmpeg opens it and ends by itself when this
//! process goes, because nobody reads its pictures any more.
use super::*;
use crate::webcam::{self as film, Part, RATE, Track};
use std::{collections::VecDeque, io::Write};

/// One compressed picture and when it came.
struct Picture {
    at: i64,
    key: bool,
    data: Vec<u8>,
}
pub struct Webcam {
    name: String,
    keep: i64,
    pictures: Mutex<VecDeque<Picture>>,
}
/// From a camera's sensor to here, about: half a picture of light, the way
/// through Windows and the encoder. Measured without the camera's own part.
const LATE: f64 = 0.05;

impl Webcam {
    /// `history` is the length of the replay in seconds.
    pub fn new(name: String, history: i64) -> Self {
        Self {
            name,
            keep: history + 20,
            pictures: Mutex::default(),
        }
    }
    pub fn watch(&self, done: &session::Gate) {
        loop {
            // Not every camera has this size. Then take what it gives.
            for asked in [true, false] {
                let began = Instant::now();
                let _ = self.record(asked, done);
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
    fn record(&self, asked: bool, done: &session::Gate) -> Done {
        // Pictures go to the card first. Otherwise the encoder needs 240 MB more.
        let card = if coder::nvenc() {
            ":,vendor_id=0x10de"
        } else {
            ""
        };
        let mut args = media::words(&format!(
            "-v error -nostdin -filter_threads 1 -init_hw_device d3d11va=gpu{card} \
             -filter_hw_device gpu"
        ));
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
        args.extend(media::words(&format!(
            "-an -vf fps={RATE},scale=-2:'min(720,ih)':flags=fast_bilinear,format=nv12,hwupload \
             -c:v h264_nvenc -preset p3 -tune ull -delay 0 -surfaces 4 -rc vbr -cq 24 -b:v 0 \
             -maxrate 6M -bufsize 6M -bf 0 -g {RATE} -profile:v high {} \
             -bsf:v h264_metadata=aud=insert -f h264 pipe:1",
            media::COLOURS
        )));
        self.pictures.lock().unwrap().clear();
        let mut child = Command::new(ffmpeg())
            .args(coder::suited(args))
            .creation_flags(media::QUIET)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut pipe = child.stdout.take().unwrap();
        let over = session::Gate::default();
        thread::scope(|scope| {
            let (child, over) = (&mut child, &over);
            scope.spawn(move || {
                while !done.wait(Duration::from_millis(100)) && !over.is_open() {}
                let _ = child.kill();
                let _ = child.wait();
            });
            let mut units = Units::default();
            let mut block = vec![0; 1 << 16];
            while let Ok(n) = pipe.read(&mut block) {
                if n == 0 {
                    break;
                }
                let now = ticks();
                for (key, data) in units.feed(&block[..n]) {
                    self.add(now, key, data);
                }
            }
            over.open();
        });
        Ok(())
    }
    /// A picture is complete once the next one begins.
    fn add(&self, now: i64, key: bool, data: Vec<u8>) {
        let at = now - (frequency() as f64 / RATE) as i64;
        let mut pictures = self.pictures.lock().unwrap();
        pictures.push_back(Picture { at, key, data });
        let old = at - self.keep * frequency();
        while pictures.front().is_some_and(|p| p.at < old) {
            pictures.pop_front();
        }
    }
    /// Keep the camera of a saved clip. The clip is already safe, so a
    /// failure here is not reported.
    pub fn save(&self, notes: &Path, clip: &Path, from: i64, to: i64) {
        let _ = self.store(notes, clip, from, to);
    }
    fn store(&self, notes: &Path, clip: &Path, from: i64, to: i64) -> Done {
        let second = frequency() as f64;
        let (mut data, mut times) = (vec![], vec![]);
        {
            let pictures = self.pictures.lock().unwrap();
            let start = pictures.iter().rposition(|p| p.key && p.at <= from);
            let start = start.or_else(|| pictures.iter().position(|p| p.key));
            for picture in pictures.iter().skip(start.unwrap_or(pictures.len())) {
                if picture.at >= to {
                    break;
                }
                times.push(picture.at);
                data.extend_from_slice(&picture.data);
            }
        }
        require(times.len() > 5, "No camera pictures")?;
        // They come unevenly, but were taken evenly. The middle of all is the
        // best guess for when the first one was.
        let mut first: Vec<f64> = (times.iter().enumerate())
            .map(|(i, at)| (at - from) as f64 / second - i as f64 / RATE)
            .collect();
        let half = first.len() / 2;
        let at = *first.select_nth_unstable_by(half, f64::total_cmp).1 - LATE;
        let about = film::file(notes, clip).ok_or(Fail::Bad("No name"))?;
        fs::create_dir_all(film::folder(notes))?;
        let video = about.with_extension("0.mp4");
        let raw = media::Passing(about.with_extension("h264"));
        fs::File::create(&raw.0)?.write_all(&data)?;
        let mut args = media::words(&format!("-v error -nostdin -y -r {RATE} -f h264 -i"));
        args.push(raw.0.clone().into());
        args.extend(media::words("-c copy -movflags +faststart -f mp4"));
        args.push(video.clone().into());
        run(&ffmpeg(), args, 30, media::QUIET)?;
        let made = mp4::read(&video)?;
        let picture = made.first().ok_or(Fail::Bad("No picture"))?;
        let length = (to - from) as f64 / second;
        let track = Track {
            clip: clip.into(),
            wide: picture.width as f32 / picture.height.max(1) as f32,
            parts: vec![Part {
                file: video,
                at,
                from: at.max(0.),
                to: (at + times.len() as f64 / RATE + 0.2).min(length),
            }],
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

/// Remove the cameras of clips that have been gone for a month.
pub fn tidy(notes: &Path) {
    let old = Duration::from_secs(30 * 86400);
    for entry in fs::read_dir(film::folder(notes))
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
            let own = film::folder(notes);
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
            camera.add(i * frequency(), i % 2 == 0, vec![0; 10]);
        }
        assert_eq!(camera.pictures.lock().unwrap().len(), 36);
    }
}
