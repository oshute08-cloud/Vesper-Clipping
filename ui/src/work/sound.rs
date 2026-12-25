//! Timestamped, bounded replay sound. Only routes that are switched on.
use super::*;
use std::{
    collections::VecDeque,
    io::BufReader,
    sync::atomic::{AtomicI64, AtomicU32},
};

pub const RATE: i64 = 48000;
/// New routes go last. Unfinished files name their routes by position.
pub const ROUTES: [&str; TRACKS.len()] = TRACKS;
/// Kept below the game in the default mix, so its sounds stay clear.
pub fn quieter(name: &str) -> bool {
    matches!(name, "Discord" | "Media")
}
/// A save can wait behind another one. Keep older sound only while it may.
const SAVE_DELAY: i64 = 40;
/// Covers keyframe alignment, the trailing packet and save admission.
const MARGIN: i64 = 4;

enum Pcm {
    /// Most routes are silent most of the time. That needs no memory.
    Quiet(i64),
    Heard(Box<[u8]>),
}
impl Pcm {
    fn frames(&self) -> i64 {
        match self {
            Self::Quiet(frames) => *frames,
            Self::Heard(data) => data.len() as i64 / 4,
        }
    }
    fn bytes(&self) -> i64 {
        match self {
            Self::Quiet(_) => 0,
            Self::Heard(data) => data.len() as i64,
        }
    }
}
#[derive(Default)]
struct Held {
    packets: VecDeque<(i64, u64, Pcm)>,
    bytes: i64,
    end: i64,
    missing: i64,
    discontinuities: u32,
    live: bool,
    opened: bool,
    retrying: bool,
    reconnects: u32,
    adjusted: i64,
    ppm: i64,
    peak: u64,
    /// The process that fills this track. Another one takes over once it is
    /// connected, so changing the source leaves no real gap.
    child: u32,
    next: u32,
    handover: bool,
    /// Sound of the whole PC, while no game is open. Never streamed.
    system: bool,
    private: i64,
}
impl Held {
    fn take(&mut self, child: u32, system: bool, now: i64) {
        if system {
            self.private = i64::MAX;
        } else if self.system {
            self.private = now;
        }
        self.handover = self.child != 0;
        self.child = child;
        self.system = system;
    }
    fn append(&mut self, stamp: u64, position: u64, flags: u32, pcm: Pcm, peak: u64, keep: i64) {
        let count = pcm.frames();
        // Ignore packets that Windows itself calls untrustworthy instead of
        // shifting time.
        if stamp == 0 || flags & 4 != 0 {
            self.missing += count;
            return;
        }
        let mut start = (stamp as i64 * 3 + 312) / 625;
        if std::mem::take(&mut self.handover) {
            // Nothing plays between two sources. That is not lost sound.
            let gap = start - self.end;
            if !self.packets.is_empty() && (1..5 * RATE).contains(&gap) {
                self.packets.push_back((self.end, 0, Pcm::Quiet(gap)));
                self.end = start;
            }
        }
        if let Some((previous, at, held)) = self.packets.back() {
            // Some process loopbacks return a fixed zero device position.
            if flags & 1 != 0
                || ((*at != 0 || position != 0) && at + held.frames() as u64 != position)
            {
                self.discontinuities += 1;
            } else if (start - self.end).abs() <= 2 {
                start = self.end;
            }
            if start < *previous {
                self.missing += count;
                return;
            }
        }
        self.end = start + count;
        self.bytes += pcm.bytes();
        self.packets.push_back((start, position, pcm));
        while self.packets.len() as i64 > keep * 200
            || self.bytes > keep * RATE * 4
            || self
                .packets
                .front()
                .is_some_and(|p| p.0 < start - keep * RATE)
        {
            let Some((_, _, old)) = self.packets.pop_front() else {
                break;
            };
            self.bytes -= old.bytes();
        }
        self.peak = self.peak.max(peak);
    }
}

/// Copy the packets between two moments. Returns the frames that were found.
fn lay<'a>(
    packets: impl Iterator<Item = &'a (i64, u64, Pcm)>,
    start: i64,
    count: i64,
) -> (Vec<u8>, i64) {
    let mut out = vec![0; count as usize * 4];
    let (mut found, mut cursor) = (0, 0);
    for (stamp, _, pcm) in packets {
        let offset = stamp - start;
        if offset >= count {
            break;
        }
        let begin = cursor.max(offset);
        let end = count.min(offset + pcm.frames());
        if end > begin {
            if let Pcm::Heard(data) = pcm {
                out[begin as usize * 4..end as usize * 4].copy_from_slice(
                    &data[(begin - offset) as usize * 4..(end - offset) as usize * 4],
                );
            }
            found += end - begin;
            cursor = end;
        }
    }
    (out, found)
}

pub struct Track {
    pub name: &'static str,
    held: Mutex<Held>,
    /// Seconds to keep, and until when the longer time applies.
    keep: [i64; 2],
    extended: AtomicI64,
    muted: Option<Arc<AtomicBool>>,
}
impl Track {
    pub fn new(name: &'static str, keep: [i64; 2], muted: Option<Arc<AtomicBool>>) -> Self {
        Self {
            name,
            held: Mutex::default(),
            keep,
            extended: AtomicI64::new(i64::MIN),
            muted,
        }
    }
    fn read(&self, id: u32, system: bool, source: impl Read) {
        let mut source = BufReader::with_capacity(1 << 16, source);
        {
            let mut held = self.held.lock().unwrap();
            if held.child == 0 {
                held.take(id, system, now());
            }
        }
        self.follow(id, system, &mut source);
        let mut held = self.held.lock().unwrap();
        if held.child == id {
            held.live = false;
            held.retrying = false;
        }
    }
    fn follow(&self, id: u32, system: bool, source: &mut impl Read) -> Option<()> {
        let mut magic = [0; 4];
        source.read_exact(&mut magic).ok()?;
        if &magic != b"PCM3" {
            return None;
        }
        loop {
            let mut head = [0; 48];
            source.read_exact(&mut head).ok()?;
            let long = |i: usize| u64::from_le_bytes(head[i..i + 8].try_into().unwrap());
            let short = |i: usize| u32::from_le_bytes(head[i..i + 4].try_into().unwrap());
            let (stamp, frames, flags) = (long(0), i64::from(short(16)), short(20));
            let (level, raw, ppm) = (long(24), long(32) as i64, long(40) as i64);
            if frames == 0 {
                let mut held = self.held.lock().unwrap();
                if level != 0 && held.next == id && held.child != id {
                    held.take(id, system, now());
                }
                if held.child == id {
                    held.live = level != 0;
                    held.retrying = !held.live;
                    held.peak = 0;
                    if held.live {
                        held.reconnects += u32::from(held.opened);
                        held.opened = true;
                    }
                }
                continue;
            }
            if !(1..=RATE + 16).contains(&frames)
                || !(1..=RATE).contains(&raw)
                || (raw - frames).abs() > 16
                || level > 32768
            {
                return None;
            }
            let mut data = vec![0; frames as usize * 4].into_boxed_slice();
            source.read_exact(&mut data).ok()?;
            let muted = self
                .muted
                .as_ref()
                .is_some_and(|m| m.load(Ordering::Relaxed));
            let level = if muted { 0 } else { level };
            // The Windows mixer dithers a muted stream by one step (-90 dB).
            let pcm = if level <= 1 {
                Pcm::Quiet(frames)
            } else {
                Pcm::Heard(data)
            };
            let mut held = self.held.lock().unwrap();
            if held.child != id || !held.live {
                return None;
            }
            held.ppm = ppm;
            held.adjusted += frames - raw;
            let extended = ticks() < self.extended.load(Ordering::Relaxed);
            // The native position counts frames before clock correction.
            held.append(
                stamp,
                0,
                flags,
                pcm,
                level,
                self.keep[usize::from(extended)],
            );
        }
    }
    pub fn end(&self) -> (bool, i64) {
        let held = self.held.lock().unwrap();
        (held.live, held.end)
    }
    pub fn cut(&self, start: i64, count: i64) -> (Vec<u8>, i64) {
        let (data, found) = lay(self.held.lock().unwrap().packets.iter(), start, count);
        (data, count - found)
    }
    /// For a stream: the last moments, without looking at older packets.
    /// Silent while the track holds the sound of the PC.
    pub fn recent(&self, start: i64, count: i64) -> Vec<u8> {
        let held = self.held.lock().unwrap();
        if start < held.private {
            return vec![0; count as usize * 4];
        }
        let behind = held
            .packets
            .iter()
            .rev()
            .take_while(|p| p.0 + p.2.frames() > start)
            .count();
        lay(
            held.packets.range(held.packets.len() - behind..),
            start,
            count,
        )
        .0
    }
}
pub fn now() -> i64 {
    (i128::from(ticks()) * i128::from(RATE) / i128::from(frequency())) as i64
}

/// The sound of one route for the length of a clip.
pub type Clip = (&'static str, Vec<u8>);
struct Helper {
    child: Child,
    reader: thread::JoinHandle<()>,
    route: &'static str,
}
pub struct Audio {
    pub tracks: Vec<Arc<Track>>,
    helpers: Mutex<Vec<Helper>>,
    closed: AtomicBool,
    owner: AtomicU32,
}
impl Audio {
    pub fn new(history: i64, routes: &str, muted: &Arc<AtomicBool>) -> Self {
        let keep = [history + MARGIN, history + SAVE_DELAY];
        let tracks = ROUTES
            .into_iter()
            .filter(|name| routes.split(',').any(|r| r == *name))
            .map(|name| {
                Arc::new(Track::new(
                    name,
                    keep,
                    (name == "Mic").then(|| muted.clone()),
                ))
            })
            .collect();
        Self {
            tracks,
            helpers: Mutex::default(),
            closed: AtomicBool::new(false),
            owner: AtomicU32::new(0),
        }
    }
    /// Keep sound for a queued save. Every new save or part extends this.
    pub fn hold(&self) {
        let until = ticks() + SAVE_DELAY * frequency();
        for track in &self.tracks {
            track.extended.store(until, Ordering::Relaxed);
        }
    }
    pub fn start(&self, target: session::Target, owner: u32) {
        self.owner.store(owner, Ordering::Relaxed);
        for track in &self.tracks {
            if track.name == "Mic" && std::env::var("VESPER_MIC_ID").is_ok_and(|id| !id.is_empty())
                || track.name != "Mic"
            {
                self.launch(track, target);
            }
        }
    }
    fn launch(&self, track: &Arc<Track>, target: session::Target) {
        let Ok(mut child) = Command::new(tool("audio.exe"))
            .arg(track.name)
            .args([target.pid.to_string(), target.born.to_string()])
            .arg(self.owner.load(Ordering::Relaxed).to_string())
            .arg(std::process::id().to_string())
            .creation_flags(HIDDEN)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            return;
        };
        let (id, source) = (child.id(), child.stdout.take().unwrap());
        track.held.lock().unwrap().next = id;
        let filled = track.clone();
        let system = track.name == "Game" && target.pid == 0;
        let reader = thread::spawn(move || filled.read(id, system, source));
        self.helpers.lock().unwrap().push(Helper {
            child,
            reader,
            route: track.name,
        });
    }
    /// Fill the Game track from another game, or from the PC without one.
    pub fn follow(&self, target: session::Target) {
        let Some(track) = self.tracks.iter().find(|t| t.name == "Game") else {
            return;
        };
        if self.closed.load(Ordering::Relaxed) {
            return;
        }
        let mut old = vec![];
        {
            let mut helpers = self.helpers.lock().unwrap();
            let mut i = 0;
            while i < helpers.len() {
                if helpers[i].route == "Game" {
                    old.push(helpers.remove(i));
                } else {
                    i += 1;
                }
            }
        }
        let before = track.held.lock().unwrap().child;
        self.launch(track, target);
        // Keep the old source until the new one is connected.
        let until = Instant::now() + Duration::from_secs(3);
        while track.held.lock().unwrap().child == before
            && Instant::now() < until
            && !self.closed.load(Ordering::Relaxed)
        {
            thread::sleep(Duration::from_millis(10));
        }
        for helper in old {
            helper.finish(Duration::ZERO);
        }
    }
    pub fn close(&self) {
        self.closed.store(true, Ordering::Relaxed);
        for helper in std::mem::take(&mut *self.helpers.lock().unwrap()) {
            helper.finish(Duration::from_secs(1));
        }
    }
    /// One level for each route: 0 to 100, -1 unavailable, -2 off, -3 retrying.
    pub fn meters(&self) -> String {
        ROUTES
            .map(|name| {
                match self.tracks.iter().find(|t| t.name == name) {
                    None => -2,
                    Some(track) => {
                        let mut held = track.held.lock().unwrap();
                        let peak = std::mem::take(&mut held.peak);
                        match (held.live, held.retrying) {
                            (true, _) => (peak * 100 / 32768).min(100) as i32,
                            (false, true) => -3,
                            (false, false) => -1,
                        }
                    }
                }
                .to_string()
            })
            .join(" ")
    }
    /// The sound of a clip, and what is known about each route.
    pub fn snapshot(
        &self,
        first: i64,
        last: i64,
        origin: i64,
        clock: i64,
        fps: i64,
        // Parts of one recording need the same tracks, also while a program
        // that fills one of them is not open yet.
        every: bool,
    ) -> (Vec<Clip>, serde_json::Map<String, serde_json::Value>) {
        let at = |slot: i64| (slot as f64 * RATE as f64 / fps as f64).round_ties_even() as i64;
        let wide = i128::from(origin) * i128::from(RATE) + i128::from(clock / 2);
        let start = (wide / i128::from(clock)) as i64 + at(first);
        let samples = at(last + 1) - at(first);
        // Let the trailing packet arrive, without delaying the GPU thread.
        let limit = Instant::now() + Duration::from_millis(85);
        while Instant::now() < limit
            && self.tracks.iter().any(|t| {
                let (live, end) = t.end();
                live && end < start + samples
            })
        {
            thread::sleep(Duration::from_millis(4));
        }
        let mut sounds = vec![];
        let mut report = serde_json::Map::new();
        for track in &self.tracks {
            let opened = track.held.lock().unwrap().opened;
            if !opened {
                report.insert(track.name.into(), serde_json::json!({"unavailable": true}));
                if every {
                    sounds.push((track.name, track.cut(start, samples).0));
                }
                continue;
            }
            let (data, gap) = track.cut(start, samples);
            let held = track.held.lock().unwrap();
            report.insert(
                track.name.into(),
                serde_json::json!({
                    "samples": samples, "padded": gap, "discontinuities": held.discontinuities,
                    "rejected_samples": held.missing, "reconnects": held.reconnects,
                    "clock_ppm": held.ppm, "corrected_frames": held.adjusted, "connected": held.live,
                }),
            );
            sounds.push((track.name, data));
        }
        (sounds, report)
    }
}
impl Helper {
    fn finish(mut self, patience: Duration) {
        if !ended(&self.child, patience) {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
        let _ = self.reader.join();
    }
}

/// Resolve the default microphone once per session, also for reconnects.
pub fn pin_microphone(routes: &str) {
    if !routes.split(',').any(|r| r == "Mic")
        || std::env::var("VESPER_MIC_ID").is_ok_and(|id| !id.is_empty())
    {
        return;
    }
    let found = run(&tool("audio.exe"), ["--default"], 3, HIDDEN).unwrap_or_default();
    let words: Vec<u16> = found
        .as_chunks::<2>()
        .0
        .iter()
        .map(|v| u16::from_le_bytes(*v))
        .take_while(|v| *v != 0)
        .collect();
    // Before any other thread of this process reads its environment.
    unsafe { std::env::set_var("VESPER_MIC_ID", String::from_utf16_lossy(&words)) };
}

/// A private one-way pipe that one program on this computer can read. It keeps
/// voices out of temporary files.
pub fn pipe(label: &str, size: u32) -> io::Result<(String, fs::File)> {
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::{Foundation::*, Storage::FileSystem::*, System::Pipes::*};
    let path = format!(r"\\.\pipe\vesper-{label}-{}", unique());
    let name: Vec<u16> = path.encode_utf16().chain([0]).collect();
    let handle = unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            PIPE_ACCESS_OUTBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            size,
            0,
            0,
            std::ptr::null(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    Ok((path, unsafe { fs::File::from_raw_handle(handle) }))
}
/// Wait until the reader has opened the pipe.
pub fn accept(pipe: &fs::File) -> bool {
    use windows_sys::Win32::{Foundation::*, System::Pipes::ConnectNamedPipe};
    unsafe {
        ConnectNamedPipe(pipe.as_raw_handle(), std::ptr::null_mut()) != 0
            || GetLastError() == ERROR_PIPE_CONNECTED
    }
}

/// Hands one track to FFmpeg.
pub struct Feed {
    pub path: String,
    writer: Option<thread::JoinHandle<bool>>,
}
impl Feed {
    pub fn new(data: Vec<u8>) -> io::Result<Self> {
        use std::io::Write;
        let (path, mut pipe) = pipe("clip", 262_144)?;
        let writer = thread::spawn(move || {
            accept(&pipe) && pipe.write_all(&data).is_ok() && pipe.sync_all().is_ok()
        });
        Ok(Self {
            path,
            writer: Some(writer),
        })
    }
    /// Whether everything was read. Never waits for a reader that is gone.
    pub fn finish(&mut self) -> bool {
        let Some(writer) = self.writer.take() else {
            return false;
        };
        // Release a pipe that nobody opened.
        drop(fs::File::open(&self.path));
        writer.join().unwrap_or(false)
    }
}
impl Drop for Feed {
    fn drop(&mut self) {
        self.finish();
    }
}

/// Details of the sound in finished clips.
#[derive(Clone, Copy)]
pub struct Finish {
    /// Kilobits per second for a stereo track.
    pub rate: u16,
    pub clean: u8,
}
impl Default for Finish {
    fn default() -> Self {
        Self {
            rate: 192,
            clean: 0,
        }
    }
}
impl Finish {
    pub fn chosen() -> Self {
        let read = |name: &str| std::env::var(name).ok()?.parse::<u16>().ok();
        let usual = Self::default();
        Self {
            rate: read("VESPER_SOUND")
                .filter(|v| matches!(v, 128 | 192 | 256 | 320))
                .unwrap_or(usual.rate),
            clean: read("VESPER_CLEAN").map_or(0, |v| v.min(2) as u8),
        }
    }
    /// Remove rumble, steady noise and what is left between words.
    pub fn voice(self) -> Option<&'static str> {
        match self.clean {
            0 => None,
            1 => Some(
                "highpass=f=85,afftdn=nr=12:nf=-45:tn=1,\
                 agate=threshold=0.01:ratio=3:range=0.1:attack=5:release=250",
            ),
            _ => Some(
                "highpass=f=85,afftdn=nr=24:nf=-40:tn=1,\
                 agate=threshold=0.02:ratio=4:range=0.03:attack=4:release=200",
            ),
        }
    }
}
/// The noise filter hands its sound on this many samples late.
const LATE: u32 = 1200;

/// FFmpeg arguments for the inputs and outputs of these tracks, in order.
pub fn mixing(
    names: &[&'static str],
    paths: &[&str],
    levels: &str,
    finish: Finish,
) -> (Vec<String>, Vec<String>, Vec<&'static str>) {
    let mut inputs = vec![];
    for path in paths {
        inputs.extend(["-f", "s16le", "-ar", "48000", "-ac", "2", "-i", path].map(String::from));
    }
    let mut maps = vec![];
    let mut out = names.to_vec();
    let mic = names.iter().position(|n| *n == "Mic");
    let voice = mic.and(finish.voice()).map(|filters| {
        let i = mic.unwrap() + 1;
        let both = if names.len() > 1 {
            ",asplit[mic][own]"
        } else {
            "[mic]"
        };
        format!(
            "[{i}:a]apad=pad_len={LATE},{filters},atrim=start_sample={LATE},\
             asetpts=PTS-STARTPTS{both}"
        )
    });
    if names.len() > 1 {
        // Keep isolated tracks untouched. Leave room for game sounds when
        // voices or music are present in the default mix.
        let game = names.contains(&"Game");
        let set: Vec<&str> = levels.split(',').collect();
        let weights: Vec<String> = names
            .iter()
            .map(|name| {
                let usual = if game && quieter(name) { 50 } else { 100 };
                let level = ROUTES
                    .iter()
                    .position(|r| r == name)
                    .filter(|_| set.len() == ROUTES.len())
                    .and_then(|i| set[i].parse::<u32>().ok())
                    .filter(|v| *v <= 200)
                    .unwrap_or(usual);
                (f64::from(level) / 100.).to_string()
            })
            .collect();
        let sources: String = (1..=names.len())
            .map(|i| match &voice {
                Some(_) if mic == Some(i - 1) => "[mic]".into(),
                _ => format!("[{i}:a]"),
            })
            .collect();
        let before = voice.as_ref().map_or(String::new(), |v| format!("{v};"));
        inputs.push("-filter_complex".into());
        inputs.push(format!(
            "{before}{sources}amix=inputs={}:weights='{}':normalize=0,alimiter=latency=1[mix]",
            names.len(),
            weights.join(" ")
        ));
        maps.extend(["-map".into(), "[mix]".into()]);
        out.insert(0, "Mix");
    } else if let Some(voice) = &voice {
        inputs.extend(["-filter_complex".into(), voice.clone()]);
    }
    for i in 1..=names.len() {
        let track = match &voice {
            Some(_) if mic != Some(i - 1) => format!("{i}:a:0"),
            Some(_) if names.len() > 1 => "[own]".into(),
            Some(_) => "[mic]".into(),
            None => format!("{i}:a:0"),
        };
        maps.extend(["-map".into(), track]);
    }
    maps.extend(describe_at(&out, finish.rate));
    if !out.is_empty() {
        maps.extend(["-c:a", "aac", "-ar", "48000"].map(String::from));
    }
    (inputs, maps, out)
}
/// Name, size and default flag of each sound track in a file.
pub fn describe(names: &[&str]) -> Vec<String> {
    describe_at(names, Finish::default().rate)
}
fn describe_at(names: &[&str], rate: u16) -> Vec<String> {
    let mut args = vec![];
    for (i, name) in names.iter().enumerate() {
        let voice = *name == "Mic";
        args.extend([
            format!("-metadata:s:a:{i}"),
            format!("handler_name={name}"),
            format!("-b:a:{i}"),
            format!("{}k", if voice { rate.min(256) * 2 / 3 } else { rate }),
            format!("-ac:a:{i}"),
            if voice { "1" } else { "2" }.into(),
            format!("-disposition:a:{i}"),
            if i == 0 { "default" } else { "0" }.into(),
        ]);
    }
    args
}

#[cfg(test)]
mod tests {
    use super::{
        super::media::{Scratch, words},
        *,
    };
    fn packet(stamp: i64, frames: u32, level: u64, value: u8) -> Vec<u8> {
        let mut out = vec![];
        out.extend(((stamp * 625 + 1) as u64 / 3).to_le_bytes());
        out.extend(0u64.to_le_bytes());
        out.extend(frames.to_le_bytes());
        out.extend(0u32.to_le_bytes());
        for v in [level, u64::from(frames), 0] {
            out.extend(v.to_le_bytes());
        }
        out.extend(vec![value; frames as usize * 4]);
        out
    }
    fn state(on: bool) -> Vec<u8> {
        let mut out = vec![0; 24];
        out.extend(u64::from(on).to_le_bytes());
        out.extend([0; 16]);
        out
    }
    #[test]
    fn parts_of_a_recording_always_have_the_same_tracks() {
        // Nothing is started, so no track has ever been connected.
        let audio = Audio::new(15, "Game,Discord", &Arc::default());
        let names = |every| -> Vec<_> {
            let (sounds, report) = audio.snapshot(0, 119, 0, 10_000_000, 120, every);
            assert!(report.values().all(|v| v["unavailable"] == true));
            assert!(sounds.iter().all(|(_, d)| d.len() == 48000 * 4));
            sounds.iter().map(|(name, _)| *name).collect()
        };
        assert!(names(false).is_empty());
        assert_eq!(names(true), ["Game", "Discord"]);
    }
    #[test]
    fn packets_line_up_and_old_ones_leave() {
        let track = Track::new("Game", [2, 4], None);
        let mut data = b"PCM3".to_vec();
        data.extend(state(true));
        for i in 0..400 {
            data.extend(packet(1_000_000 + i * 480, 480, 900, 7));
        }
        track.held.lock().unwrap().next = 5;
        track.read(5, false, &data[..]);
        let (live, end) = track.end();
        assert!(!live && end == 1_000_000 + 400 * 480);
        assert_eq!(track.cut(end - RATE, RATE), (vec![7; RATE as usize * 4], 0));
        // Four seconds were sent and two are kept.
        assert_eq!(track.cut(1_000_000, 480).1, 480);
        let held = track.held.lock().unwrap();
        assert!(held.bytes <= 2 * RATE * 4 + 1920 && held.opened);
    }
    #[test]
    fn the_sound_of_the_pc_never_reaches_a_stream() {
        let track = Track::new("Game", [10, 20], None);
        let add = |at: i64| {
            let mut held = track.held.lock().unwrap();
            held.live = true;
            let data = Pcm::Heard(vec![9; 1920].into());
            held.append((at * 625 + 1) as u64 / 3, 0, 0, data, 900, 10);
        };
        track.held.lock().unwrap().take(1, true, now());
        let at = now();
        add(at);
        assert!(track.recent(at, 480).iter().all(|v| *v == 0));
        assert!(track.cut(at, 480).0.iter().any(|v| *v != 0));
        thread::sleep(Duration::from_millis(2));
        track.held.lock().unwrap().take(2, false, now());
        // What was heard before the game stays private.
        assert!(track.recent(at, 480).iter().all(|v| *v == 0));
        let later = now() + RATE / 10;
        add(later);
        assert!(track.recent(later, 480).iter().any(|v| *v != 0));
        // The silence between two sources is not missing sound.
        assert_eq!(track.cut(later - 4000, 4480).1, 0);
    }
    #[test]
    fn a_muted_or_silent_route_uses_no_memory() {
        let muted = Arc::new(AtomicBool::new(true));
        let track = Track::new("Mic", [2, 4], Some(muted));
        let mut data = b"PCM3".to_vec();
        data.extend(state(true));
        data.extend(packet(96_000, 480, 5000, 3));
        track.held.lock().unwrap().next = 1;
        track.read(1, false, &data[..]);
        assert_eq!(track.held.lock().unwrap().bytes, 0);
        assert_eq!(track.cut(96_000, 480), (vec![0; 1920], 0));
    }
    #[test]
    fn the_mix_follows_the_mixer() {
        let names = ["Game", "Discord", "Media"];
        let usual = Finish::default();
        let mix = |levels| {
            mixing(&names, &["a", "b", "c"], levels, usual)
                .0
                .pop()
                .unwrap()
        };
        assert!(mix("auto,auto,auto,auto").contains("weights='1 0.5 0.5'"));
        assert!(mix("80,100,auto,0").contains("weights='0.8 0.5 0'"));
        assert_eq!(mixing(&names[..1], &["a"], "", usual).2, ["Game"]);
        assert_eq!(mixing(&names, &["a", "b", "c"], "", usual).2[0], "Mix");
    }
    #[test]
    fn a_cleaned_voice_keeps_its_place() {
        // A fresh checkout has no FFmpeg yet.
        if !ffmpeg().is_file() {
            eprintln!("Skipped: FFmpeg is not in .tools");
            return;
        }
        use std::io::Write;
        let folder = Scratch::new(&std::env::temp_dir(), "voice").unwrap();
        // Quiet noise with a loud burst from 1.0 to 1.4 seconds.
        let mut seed = 1u32;
        let mut noise = |level: i32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            ((seed >> 16) as i32 % (2 * level) - level) as i16
        };
        let sound: Vec<i16> = (0..96000)
            .flat_map(|i| {
                let v = noise(if (48000..67200).contains(&i) {
                    9000
                } else {
                    60
                });
                [v, v]
            })
            .collect();
        let raw = folder.0.join("mic.raw");
        let bytes: Vec<u8> = sound.iter().flat_map(|v| v.to_le_bytes()).collect();
        fs::File::create(&raw).unwrap().write_all(&bytes).unwrap();
        let path = raw.to_str().unwrap();
        let finish = Finish {
            clean: 1,
            rate: 192,
        };
        for names in [&["Mic"][..], &["Game", "Mic"]] {
            let paths = vec![path; names.len()];
            let (inputs, maps, out) = mixing(names, &paths, "", finish);
            // The plan counts the video as the first input.
            let mut args = words("-v error -nostdin -f lavfi -i color=s=16x16:d=2");
            args.extend(inputs.into_iter().map(Into::into));
            let own = maps.iter().rposition(|m| m == "-map").unwrap();
            for map in &maps[..own + 2] {
                if map == "-map" {
                    continue;
                }
                args.extend(words("-map"));
                args.push(map.into());
                args.extend(words("-f s16le -y"));
                args.push(
                    folder
                        .0
                        .join(if *map == maps[own + 1] { "own" } else { "x" })
                        .into(),
                );
            }
            run(&ffmpeg(), args, 20, HIDDEN).unwrap();
            assert_eq!(out.len(), if names.len() > 1 { 3 } else { 1 });
            let made = fs::read(folder.0.join("own")).unwrap();
            let made: Vec<i16> = made
                .as_chunks::<4>()
                .0
                .iter()
                .map(|v| i16::from_le_bytes([v[0], v[1]]))
                .collect();
            assert_eq!(made.len(), 96000);
            let likeness = |shift: i64| -> f64 {
                (55000..60000)
                    .map(|i| {
                        f64::from(made[(i + shift) as usize]) * f64::from(sound[i as usize * 2])
                    })
                    .sum()
            };
            let best = (-1500..=1500)
                .max_by(|a, b| likeness(*a).total_cmp(&likeness(*b)))
                .unwrap();
            assert!(best.abs() <= 1, "{best} samples late");
            let loud = |range: std::ops::Range<usize>| -> i64 {
                made[range]
                    .iter()
                    .map(|v| i64::from(v.unsigned_abs()))
                    .max()
                    .unwrap()
            };
            let (rest, voice) = (loud(20000..40000), loud(50000..60000));
            assert!(rest < 25 && voice > 6000, "{rest} {voice}");
        }
    }
}
