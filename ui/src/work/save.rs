//! Turns a snapshot from the capture process into a checked MP4 file.
use super::*;
use serde_json::{Value, json};
use std::io::Write;

/// Set while the game comes first, which also slows other small work down.
pub static GENTLE: AtomicBool = AtomicBool::new(false);
/// Validation, sound encoding and muxing never compete with a game. On a PC
/// with time to spare this changes nothing.
pub fn flags() -> u32 {
    HIDDEN | BELOW_NORMAL
}

/// Decode one pixel of a frame. The file index alone cannot show damage.
pub fn decodes(path: &Path, frame: i64, fps: i64, flags: u32) -> Done {
    // Seek just before the frame to avoid rounding past the end.
    let at = format!("{:.6}", (frame as f64 - 0.25).max(0.) / fps as f64);
    let mut args: Vec<&OsStr> = [
        "-v", "error", "-xerror", "-nostdin", "-threads", "1", "-ss", &at,
    ]
    .map(OsStr::new)
    .to_vec();
    args.extend(LOCAL.map(OsStr::new));
    args.extend(["-i".as_ref(), path.as_os_str()]);
    let rest = "-frames:v 1 -vf crop=2:2:0:0,format=gray -f rawvideo pipe:1";
    args.extend(rest.split(' ').map(OsStr::new));
    let pixels = run(&ffmpeg(), args, 15, flags)?;
    require(pixels.len() == 4, "A frame did not decode")
}

/// Check every packet of a recording and decode its first and last frame.
pub fn validate(path: &Path, frames: i64, fps: i64, names: &[&str], flags: u32) -> Done {
    let streams = mp4::read(path)?;
    let (video, sounds) = streams.split_first().ok_or(Fail::Bad("No streams"))?;
    require(
        video.video
            && video.codec == "avc1"
            && video.recorded()
            && video.fps() == Some(fps)
            && video.packets.len() as i64 == frames
            && video.length * fps == frames * video.scale
            && video.start == 0.
            && !video.reordered
            && video.packets.first().is_some_and(|p| p.key),
        "Unexpected replay stream or timeline",
    )?;
    let limit = fs::metadata(path)?.len();
    let mut end = 0;
    for packet in &video.packets {
        require(
            packet.at >= end && packet.size > 0 && packet.at + u64::from(packet.size) <= limit,
            "Invalid packet",
        )?;
        end = packet.at + u64::from(packet.size);
    }
    sound_streams(sounds, names, frames as f64 / fps as f64)?;
    decodes(path, 0, fps, flags)?;
    if frames > 1 {
        decodes(path, frames - 1, fps, flags)?;
    }
    Ok(())
}
pub fn sound_streams(sounds: &[mp4::Stream], names: &[&str], seconds: f64) -> Done {
    require(sounds.len() == names.len(), "Missing sound")?;
    for (stream, name) in sounds.iter().zip(names) {
        require(
            !stream.video
                && stream.codec == "mp4a"
                && stream.rate == 48000
                && stream.channels == if *name == "Mic" { 1 } else { 2 }
                && stream.name == *name
                && (stream.seconds - seconds).abs() <= 0.022
                && stream.start.abs() <= 0.002,
            "Invalid sound track",
        )?;
    }
    Ok(())
}

/// `Vesper-123-456` and `Recording-123-0-456`: files that can be recovered.
pub fn live_name(stem: &str) -> bool {
    let mut parts = stem.split('-');
    let wanted = match parts.next() {
        Some("Vesper") => 2,
        Some("Recording") => 3,
        _ => return false,
    };
    let numbers: Vec<_> = parts.collect();
    numbers.len() == wanted
        && numbers
            .iter()
            .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}
pub fn partial(path: &Path, frames: i64, fps: i64, names: &[&str]) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let mask: u32 = (0..sound::ROUTES.len())
        .filter(|i| names.contains(&sound::ROUTES[*i]))
        .map(|i| 1 << i)
        .sum();
    let about = if live_name(&stem) {
        format!("-v1-{frames}-{fps}-{mask}")
    } else {
        String::new()
    };
    path.with_file_name(format!(".{stem}{about}-{}.partial", unique()))
}

/// Ends a process that runs past its time, or whose job was cancelled, while
/// its owner is busy with it.
pub fn guarded<T>(
    child: &mut Child,
    limit: Duration,
    work: impl FnOnce(&mut Child) -> Done<T>,
) -> Done<T> {
    use windows_sys::Win32::System::Threading::TerminateProcess;
    let handle = child.as_raw_handle() as usize;
    let done = session::Gate::default();
    let late = AtomicBool::new(false);
    let result = thread::scope(|scope| {
        scope.spawn(|| {
            let until = Instant::now() + limit;
            while !done.wait(Duration::from_millis(200)) {
                let over = Instant::now() > until;
                if over || checkpoint().is_err() {
                    late.store(over, Ordering::Relaxed);
                    // The owner still holds the process, so this is the one.
                    unsafe { TerminateProcess(handle as _, 1) };
                    return;
                }
            }
        });
        let result = work(child);
        done.open();
        result
    });
    checkpoint()?;
    if late.into_inner() {
        return Err(Fail::Bad("A media tool took too long"));
    }
    result
}

pub struct Saved {
    /// Clock readings: started, muxed, flushed, validated and published.
    pub stamps: [i64; 5],
}
/// Write `size` bytes of H.264 and the sound of each route to `path`.
pub fn mux(
    source: &mut impl Read,
    mut size: u64,
    path: &Path,
    frames: i64,
    fps: i64,
    sounds: Vec<(&'static str, Vec<u8>)>,
) -> Done<Saved> {
    let mut stamps = [ticks(); 5];
    if path.exists() {
        return Err(Fail::Exists);
    }
    let (names, data): (Vec<_>, Vec<_>) = sounds.into_iter().unzip();
    let temp = partial(path, frames, fps, &names);
    let mut feeds = data
        .into_iter()
        .map(sound::Feed::new)
        .collect::<io::Result<Vec<_>>>()?;
    let paths: Vec<&str> = feeds.iter().map(|f| f.path.as_str()).collect();
    let levels = std::env::var("VESPER_MIX").unwrap_or_default();
    let mut finish = sound::Finish::chosen();
    if path
        .file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with("Recording-"))
    {
        // Parts are joined later. A filter that starts again in each of them
        // would be heard at every seam.
        finish.clean = 0;
    }
    let (inputs, maps, names) = sound::mixing(&names, &paths, &levels, finish);
    let mut muxed = false;
    let mut work = || {
        let mut child = Command::new(ffmpeg())
            .args([
                "-v", "error", "-xerror", "-nostdin", "-n", "-f", "h264", "-r",
            ])
            .args([&fps.to_string(), "-i", "pipe:0"])
            .args(&inputs)
            .args(["-map", "0:v:0"])
            .args(&maps)
            .args(["-c:v", "copy", "-video_track_timescale"])
            .args([&(fps * 1000).to_string(), "-f", "mp4"])
            .arg(&temp)
            .creation_flags(flags())
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        guarded(&mut child, Duration::from_secs(30), |child| -> Done {
            let mut pipe = child.stdin.take().unwrap();
            let mut block = vec![0; 1 << 18];
            let copied: io::Result<()> = (|| {
                while size > 0 {
                    let part = block.len().min(size as usize);
                    let read = source.read(&mut block[..part])?;
                    if read == 0 {
                        return Err(io::ErrorKind::UnexpectedEof.into());
                    }
                    pipe.write_all(&block[..read])?;
                    size -= read as u64;
                }
                Ok(())
            })();
            drop(pipe);
            if copied.is_err() {
                let _ = child.kill();
            }
            let status = child.wait()?;
            copied?;
            require(status.success(), "The clip could not be written")
        })?;
        let mut sent = true;
        for feed in &mut feeds {
            sent &= feed.finish();
        }
        require(sent, "Sound transfer failed")?;
        stamps[1] = ticks();
        muxed = true;
        fs::OpenOptions::new().write(true).open(&temp)?.sync_all()?;
        stamps[2] = ticks();
        validate(&temp, frames, fps, &names, flags())?;
        stamps[3] = ticks();
        // Never replaces a file that appeared in the meantime.
        publish(&temp, path)?;
        stamps[4] = ticks();
        Ok(())
    };
    let result = work();
    // A finished file may only need checking after a drive interruption, and
    // recovery can still do that. Anything else is of no use.
    let keep = muxed
        && path
            .file_stem()
            .is_some_and(|stem| live_name(&stem.to_string_lossy()));
    if result.is_err() && !keep {
        let _ = fs::remove_file(&temp);
    }
    result.map(|()| Saved { stamps })
}

/// Rename without replacing. `std::fs::rename` would replace the target.
pub fn publish(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    let wide = |path: &Path| -> Vec<u16> { path.as_os_str().encode_wide().chain([0]).collect() };
    let (from, wanted) = (wide(from), wide(to));
    // A virus scanner or a sync program can hold a new file for a moment.
    let until = Instant::now() + PATIENCE;
    loop {
        let ok = unsafe {
            windows_sys::Win32::Storage::FileSystem::MoveFileExW(from.as_ptr(), wanted.as_ptr(), 0)
        };
        if ok != 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        // Access denied, sharing violation and lock violation.
        let passing = matches!(error.raw_os_error(), Some(5 | 32 | 33)) && !to.exists();
        if !passing || Instant::now() >= until {
            return Err(error);
        }
        thread::sleep(Duration::from_millis(120));
    }
}
const PATIENCE: Duration = Duration::from_secs(6);

/// Reads at most one snapshot, so a failed save cannot lose the next one.
struct Payload<'a, R> {
    source: &'a mut R,
    left: u64,
}
impl<R: Read> Read for Payload<'_, R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let part = out.len().min(self.left as usize);
        if part == 0 {
            // A buffered pipe would wait for the next snapshot, even to read
            // nothing. A refused clip was then only reported with the next one.
            return Ok(0);
        }
        let read = self.source.read(&mut out[..part])?;
        if read == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.left -= read as u64;
        Ok(read)
    }
}
impl<R: Read> Payload<'_, R> {
    fn drain(&mut self) -> io::Result<()> {
        io::copy(self, &mut io::sink()).map(|_| ())
    }
}

/// Skip whole seconds at the start of a snapshot. Every second begins with a
/// sequence header, so nothing is decoded. Returns what was read too far.
fn skip_seconds(source: &mut impl Read, mut left: u64, seconds: i64) -> Done<Vec<u8>> {
    let mut found = 0;
    let mut held: Vec<u8> = vec![];
    let mut from = 0;
    let mut block = vec![0; 1 << 20];
    while left > 0 {
        let part = block.len().min(left as usize);
        source.read_exact(&mut block[..part])?;
        left -= part as u64;
        held.extend_from_slice(&block[..part]);
        while from + 4 <= held.len() {
            if held[from..from + 3] != [0, 0, 1] || held[from + 3] & 31 != 7 {
                from += 1;
                continue;
            }
            found += 1;
            if found <= seconds {
                from += 3;
                continue;
            }
            let zeros = |mut at: usize| {
                while at > 0 && held[at - 1] == 0 {
                    at -= 1;
                }
                at
            };
            // A start code can have one more zero, and a delimiter before it.
            let mut start = zeros(from);
            let near = start.saturating_sub(8);
            if let Some(mark) = held[near..start]
                .windows(4)
                .rposition(|w| w == [0, 0, 1, 9])
            {
                start = zeros(near + mark);
            }
            held.drain(..start);
            return Ok(held);
        }
        // A header or its delimiter can continue in the next block.
        let done = from.saturating_sub(16);
        held.drain(..done);
        from -= done;
    }
    Err(Fail::Bad("The snapshot has fewer seconds than expected"))
}

fn numbers<const N: usize>(text: &str) -> Option<[i64; N]> {
    let mut out = [0; N];
    let mut count = 0;
    for word in text.split(' ') {
        *out.get_mut(count)? = word.parse().ok().filter(|v| *v >= 0)?;
        count += 1;
    }
    // Only the last value may be left out.
    (count + 1 >= N).then_some(out)
}

/// Nothing at all, apart from the last bit that Windows likes to change. A
/// microphone in a quiet room is much louder than that.
fn soundless(data: &[u8]) -> bool {
    let samples = data.as_chunks::<2>().0;
    !samples.is_empty()
        && samples
            .iter()
            .all(|s| i16::from_le_bytes(*s).unsigned_abs() <= 2)
}
/// What a session needs from the outside while it saves.
pub struct Job<'a> {
    pub folder: &'a Path,
    pub id: &'a str,
    pub fps: i64,
    pub history: i64,
    pub audio: &'a sound::Audio,
    pub extras: &'a shortcuts::Extras,
    pub event: &'a dyn Fn(&str),
}

/// The most that `budgetFor` in lab/replay.h gives the longest and finest
/// replay. No clip can be larger than what is kept.
const MOST_MEMORY: i64 = 1_000_000_000;

/// Save every snapshot that the capture process sends, until it ends.
pub fn receive(source: impl Read, job: &Job) -> Done<Value> {
    use std::io::BufRead;
    let mut source = io::BufReader::with_capacity(1 << 18, source);
    let mut recent = std::collections::VecDeque::new();
    let (mut saved, mut failed) = (0u64, 0u64);
    let (mut previous, mut part_end) = (-1, -1);
    // Whether someone was told that the microphone records nothing.
    let mut told = false;
    // Parts in a row that could not be saved.
    let mut lost = 0;
    let fps = job.fps;
    loop {
        let mut line = vec![];
        (&mut source).take(192).read_until(b'\n', &mut line)?;
        let line = std::str::from_utf8(&line).unwrap_or("");
        let line = line
            .strip_suffix('\n')
            .ok_or(Fail::Bad("Invalid live replay stream"))?;
        if let Some(rest) = line.strip_prefix("END ") {
            let [allocated, live] = numbers(rest).ok_or(Fail::Bad("Invalid live replay stream"))?;
            let mut text = vec![];
            source.read_to_end(&mut text)?;
            let native: Value = serde_json::from_slice(&text)?;
            require(
                native["converted"].is_i64()
                    && native["converted"] == native["encoder"]["packets"]
                    && native["converted"] == native["slots"]
                    && live <= allocated
                    && allocated <= MOST_MEMORY,
                "Incomplete live session",
            )?;
            return Ok(
                json!({"clips": recent, "saved": saved, "failed": failed, "native": native,
                "allocated": allocated, "live": live, "mode": "continuous"}),
            );
        }
        let (part, rest) = match line.split_once(' ') {
            Some(("LIVE", rest)) => (false, rest),
            Some(("PART", rest)) => (true, rest),
            _ => return Err(Fail::Bad("Invalid live replay stream")),
        };
        // Replay can restart during a recording. Clips begin no earlier.
        let [first, last, size, mark, ready, origin, clock, floor] =
            numbers(rest).ok_or(Fail::Bad("Invalid live replay stream"))?;
        let extent = if part {
            let valid = part_end < first && first <= last && first % fps == 0;
            part_end = last;
            valid && last - first < 10 * fps
        } else {
            let start = floor.max((last + 1 - job.history * fps).max(0) / fps * fps);
            let valid = previous < last && floor % fps == 0 && floor <= last && first == start;
            previous = last;
            valid
        };
        let passed = i128::from(mark - origin) * i128::from(fps);
        require(
            extent
                && last < 1 << 31
                && (1..=MOST_MEMORY).contains(&size)
                && clock > 0
                && origin <= mark
                && mark <= ready
                && passed <= i128::from(last) * i128::from(clock)
                && passed > i128::from(last - 1) * i128::from(clock),
            "Invalid live replay timing or extent",
        )?;
        if part {
            job.audio.hold();
        }
        let kept = if part {
            first
        } else {
            let short = job.extras.is_short(last, mark, origin, clock, fps);
            job.extras.shorten(first, last, fps, short)
        };
        let name = if part {
            format!("Recording-{}-{first}-{last}.mp4", job.id)
        } else {
            format!("Vesper-{}-{last}.mp4", job.id)
        };
        let mut payload = Payload {
            source: &mut source,
            left: size as u64,
        };
        // An unplugged drive must not cost the clip.
        let spare = (!job.folder.is_dir()).then(crate::library::default_root);
        let folder = match &spare {
            Some(spare) if fs::create_dir_all(spare).is_ok() => spare,
            _ => job.folder,
        };
        let mut save = || -> Done<Value> {
            let mut ahead = vec![];
            if kept > first {
                ahead = skip_seconds(&mut payload, size as u64, (kept - first) / fps)?;
            }
            let bytes = payload.left + ahead.len() as u64;
            // Room for every sound track, including the mix.
            let routes = job.audio.tracks.len() as i64;
            let seconds = (last - kept + fps) / fps;
            let sound = (routes + i64::from(routes > 1)) * seconds * 32_000;
            if free_space(folder)? < bytes + 2_000_000 + sound as u64 {
                return Err(Fail::Space);
            }
            let (sounds, report) = job.audio.snapshot(kept, last, origin, clock, fps, part);
            let mute = job.extras.muted.load(Ordering::Relaxed);
            let long = last - kept >= 10 * fps;
            let dead = (sounds.iter())
                .any(|(name, data)| *name == "Mic" && long && !mute && soundless(data));
            let path = folder.join(&name);
            let mut video = (&ahead[..]).chain(&mut payload);
            let done = mux(&mut video, bytes, &path, last - kept + 1, fps, sounds)?;
            let took = |from: i64, to: i64| ((to - from) as f64 * 1e7 / clock as f64).round() / 1e4;
            let [started, muxed, flushed, validated, published] = done.stamps;
            Ok(json!({
                "file": name, "first": kept, "last": last, "bytes": bytes, "audio": report,
                "microphone_silent": dead,
                "timing_ms": {
                    "final_packet": took(mark, ready), "queue": took(ready, started),
                    "stream_copy": took(started, muxed), "flush": took(muxed, flushed),
                    "validation": took(flushed, validated), "publish": took(validated, published),
                    "dispatch_to_ready": took(mark, published),
                },
            }))
        };
        let clip = match save() {
            Ok(clip) => clip,
            Err(error) => {
                // Stay aligned with the stream without keeping a second copy.
                payload.drain()?;
                failed += 1;
                lost += i32::from(part);
                (job.event)(match error {
                    // One bad moment should not end a long recording.
                    Fail::Space if part => "part-failed",
                    _ if part && lost > 2 => "part-failed",
                    _ if part => "part-lost",
                    Fail::Space => "low-space",
                    _ => "save-failed",
                });
                continue;
            }
        };
        require(payload.left == 0, "The snapshot was not consumed")?;
        // Visible even if a disconnected source is back by now.
        let gaps: String = clip["audio"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, info)| {
                info["unavailable"] == true || info["padded"].as_i64().is_some_and(|v| v >= 4800)
            })
            .map(|(name, _)| format!(" {name}"))
            .collect();
        if part {
            lost = 0;
        }
        let dead = clip["microphone_silent"] == true;
        saved += 1;
        recent.push_back(clip);
        if recent.len() > 128 {
            recent.pop_front();
        }
        job.extras.note(&name, kept, last, origin, clock, fps);
        let clip = folder.join(&name);
        (job.extras).keep_beside(&clip, kept, last, origin, clock, fps);
        if !part {
            job.extras.covered(last);
        }
        (job.event)(&format!("ready {name}"));
        if folder != job.folder {
            (job.event)("elsewhere");
        }
        if dead && !std::mem::replace(&mut told, true) {
            (job.event)("mic-silent");
        }
        if !gaps.is_empty() {
            (job.event)(&format!("audio-gap{gaps}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_refused_clip_does_not_wait_for_the_next() {
        /// Gives one snapshot. Any further read would wait for a long time.
        struct Pipe(usize);
        impl Read for Pipe {
            fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
                assert!(self.0 > 0, "this would wait for the next clip");
                let part = out.len().min(self.0);
                self.0 -= part;
                Ok(part)
            }
        }
        for size in [1, 4096, 300_000] {
            let mut source = io::BufReader::with_capacity(1 << 12, Pipe(size));
            let mut payload = Payload {
                source: &mut source,
                left: size as u64,
            };
            payload.drain().unwrap();
            assert_eq!(payload.left, 0);
        }
    }
    #[test]
    fn a_dead_microphone_is_not_a_quiet_one() {
        let sound = |v: &[i16]| -> Vec<u8> { v.iter().flat_map(|s| s.to_le_bytes()).collect() };
        assert!(soundless(&sound(&[0, 1, -1, 2, 0])));
        assert!(!soundless(&sound(&[0, 1, -9, 2, 0])));
        assert!(!soundless(&sound(&[i16::MIN])) && !soundless(&[]));
    }
    #[test]
    fn a_file_that_is_held_for_a_moment_is_still_published() {
        use std::os::windows::fs::OpenOptionsExt;
        let folder = std::env::temp_dir().join(format!("vesper-publish-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let (from, to) = (folder.join("a.partial"), folder.join("a.mp4"));
        fs::write(&from, b"clip").unwrap();
        // Like a virus scanner: open without letting anyone rename.
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&from)
            .unwrap();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(700));
            drop(held);
        });
        let began = Instant::now();
        publish(&from, &to).unwrap();
        assert!(began.elapsed() >= Duration::from_millis(500));
        assert_eq!(fs::read(&to).unwrap(), b"clip");
        // Something that exists is never replaced, and that is known at once.
        fs::write(&from, b"other").unwrap();
        let began = Instant::now();
        assert!(publish(&from, &to).is_err() && began.elapsed() < Duration::from_secs(1));
        assert_eq!(fs::read(&to).unwrap(), b"clip");
        fs::remove_dir_all(folder).unwrap();
    }
    #[test]
    fn whole_seconds_are_skipped_at_any_block_boundary() {
        for pad in [100, (1 << 20) - 9, (1 << 20) - 5, (1 << 20) - 2, 1 << 20] {
            let mut data = vec![];
            let mut starts = vec![];
            for second in 0..4u8 {
                starts.push(data.len());
                data.extend([0, 0, 0, 1, 9, 0xf0, 0, 0, 0, 1, 0x67, second]);
                data.extend(vec![0x55; pad]);
            }
            for skip in 1..4 {
                let mut source = &data[..];
                let held = skip_seconds(&mut source, data.len() as u64, skip).unwrap();
                let rest = [held, source.to_vec()].concat();
                assert!(rest == data[starts[skip as usize]..], "{pad} {skip}");
            }
            assert!(skip_seconds(&mut &data[..], data.len() as u64, 4).is_err());
        }
    }
    #[test]
    fn headers_and_names_are_strict() {
        assert_eq!(numbers::<3>("1 2 3"), Some([1, 2, 3]));
        assert_eq!(numbers::<3>("1 2"), Some([1, 2, 0]));
        assert_eq!(numbers::<3>("1"), None);
        assert_eq!(numbers::<3>("1 2 3 4"), None);
        assert_eq!(numbers::<3>("1 -2 3"), None);
        assert!(live_name("Vesper-12-34") && live_name("Recording-1-2-3"));
        assert!(!live_name("Vesper-12") && !live_name("Vesper-1-x") && !live_name("Clip-1-2"));
        let name = partial(Path::new("Vesper-1-2.mp4"), 120, 60, &["Mic", "Media"]);
        assert!(
            name.to_string_lossy()
                .starts_with(".Vesper-1-2-v1-120-60-10-")
        );
    }
}
