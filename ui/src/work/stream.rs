//! Sends the Live scene to a streaming service, a local receiver or a file.
//! It shares only read-only sound with the clips. The picture comes from
//! stream.exe, FFmpeg encodes it and `rtmp` sends it. The stream key is read
//! from Windows Credential Manager. It never reaches a command line, a log or
//! a file.
use super::{rtmp::Publisher, session::Gate, sound::RATE, *};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{BufRead, Write},
    process::{ChildStdin, ExitStatus},
};

/// 40 ms.
const CHUNK: i64 = RATE / 25;
type Source = (u32, Option<Arc<sound::Audio>>);

fn server(service: &str, custom: &str) -> Option<rtmp::Server> {
    rtmp::Server::parse(match service {
        "twitch" => "rtmps://ingest.global-contribute.live-video.net:443/app",
        "youtube" => "rtmps://a.rtmps.youtube.com:443/live2",
        "kick" | "custom" => custom,
        _ => return None,
    })
}
fn stream_key(service: &str) -> Option<String> {
    use windows_sys::Win32::Security::Credentials::*;
    let name: Vec<u16> = format!("Vesper/live/{service}\0").encode_utf16().collect();
    let mut found: *mut CREDENTIALW = std::ptr::null_mut();
    let key = unsafe {
        if CredReadW(name.as_ptr(), CRED_TYPE_GENERIC, 0, &mut found) == 0 {
            return None;
        }
        let size = (*found).CredentialBlobSize as usize;
        let data = std::slice::from_raw_parts((*found).CredentialBlob, size);
        let key = String::from_utf8_lossy(data).trim().to_owned();
        CredFree(found.cast());
        key
    };
    (!key.is_empty()).then_some(key)
}

/// The scene as stream.exe reads it. Line breaks cannot come through.
fn scene_text(scene: &Value, hide: bool) -> String {
    let camera = &scene["camera"];
    let on = |v: &Value, usual| u8::from(v.as_bool().unwrap_or(usual));
    let number = |v: &Value, usual| v.as_f64().unwrap_or(usual);
    let mut text = format!(
        "mode {}\ngame {}\nhide {}\ncamera {} {} {} {}\n",
        scene["mode"].as_i64().unwrap_or(1),
        on(&scene["game"], true),
        u8::from(hide),
        number(&camera["x"], 0.96),
        number(&camera["y"], 0.94),
        number(&camera["size"], 30.),
        on(&camera["mirror"], false),
    );
    for (label, value) in [("device", &camera["device"]), ("image", &scene["image"])] {
        if let Some(value) = value.as_str().filter(|v| !v.is_empty()) {
            let value = value.replace('\n', " ").replace('\r', "");
            text += &format!("{label} {value}\n");
        }
    }
    text
}

/// At most one stream in a capture session.
pub struct Air {
    folder: PathBuf,
    done: Gate,
    finished: Gate,
    source: Mutex<Source>,
    show: Mutex<Option<Arc<Show>>>,
}
impl Air {
    pub fn new(folder: &Path) -> Self {
        Self {
            folder: folder.into(),
            done: Gate::default(),
            finished: Gate::default(),
            source: Mutex::default(),
            show: Mutex::default(),
        }
    }
    /// A capture process started, or ended when `pid` is zero.
    pub fn attach(&self, pid: u32, audio: Option<Arc<sound::Audio>>) {
        *self.source.lock().unwrap() = (pid, audio);
        self.connect();
    }
    fn connect(&self) {
        let source = self.source.lock().unwrap().clone();
        if let Some(show) = &*self.show.lock().unwrap() {
            show.source(source);
        }
    }
    /// Follow the wishes of the app until `close`.
    pub fn watch(&self) {
        let file = self.folder.join("air.json");
        let mut seen = None;
        let mut last = Value::Null;
        while !self.done.wait(Duration::from_millis(150)) {
            let over = {
                let mut show = self.show.lock().unwrap();
                show.take_if(|show| show.over.is_open())
            };
            if let Some(show) = over {
                show.close();
            }
            let Ok(stamp) = fs::metadata(&file).and_then(|m| m.modified()) else {
                continue;
            };
            if seen == Some(stamp) {
                continue;
            }
            let Some(wish) = fs::read(&file)
                .ok()
                .and_then(|d| serde_json::from_slice::<Value>(&d).ok())
                .filter(Value::is_object)
            else {
                continue;
            };
            seen = Some(stamp);
            let current = self.show.lock().unwrap().clone();
            if wish["on"] != true {
                if let Some(show) = self.show.lock().unwrap().take() {
                    show.close();
                }
            } else if let Some(show) = current {
                show.adjust(&wish);
            } else if wish["start"] != last {
                // A change after the end never starts a new stream.
                last = wish["start"].clone();
                let source = self.source.lock().unwrap().clone();
                match Show::start(&self.folder, &wish, source) {
                    Ok(show) => {
                        *self.show.lock().unwrap() = Some(show);
                        // Capture may have started again in between.
                        self.connect();
                    }
                    Err(reason) => {
                        let state = json!({"start": last, "state": "failed", "reason": reason});
                        report(&self.folder, &state);
                    }
                }
            }
        }
        if let Some(show) = self.show.lock().unwrap().take() {
            show.close();
        }
        self.finished.open();
    }
    pub fn close(&self) {
        self.done.open();
        self.finished.wait(Duration::from_secs(15));
    }
}
fn report(folder: &Path, state: &Value) {
    let temp = folder.join("air.new");
    if fs::write(&temp, state.to_string()).is_ok() {
        let _ = fs::rename(temp, folder.join("air.state"));
    }
}

/// Wait for a process that several threads look at.
fn wait(child: &Mutex<Child>, limit: Duration) -> Option<ExitStatus> {
    let until = Instant::now() + limit;
    loop {
        if let Ok(Some(status)) = child.lock().unwrap().try_wait() {
            return Some(status);
        }
        if Instant::now() > until {
            return None;
        }
        thread::sleep(Duration::from_millis(20));
    }
}

/// One broadcast, from the first frame to the last.
struct Show {
    folder: PathBuf,
    pub over: Gate,
    stopping: AtomicBool,
    numbers: Mutex<Value>,
    /// Levels in percent. Nothing is heard while quiet.
    levels: Mutex<(bool, HashMap<String, i64>)>,
    source: Mutex<Source>,
    /// The clock at the first frame.
    began: Gate,
    start: std::sync::atomic::AtomicI64,
    control: Mutex<Option<ChildStdin>>,
    program: Mutex<Child>,
    sender: Mutex<Child>,
    publisher: Option<Arc<Publisher>>,
    measured: Mutex<(Instant, u64)>,
    pipes: Vec<String>,
    threads: Mutex<Vec<thread::JoinHandle<()>>>,
}
impl Show {
    fn start(folder: &Path, wish: &Value, source: Source) -> Result<Arc<Self>, &'static str> {
        let kilobits = wish["kilobits"].as_i64().unwrap_or(6000);
        if !(1000..=20000).contains(&kilobits) {
            return Err("bitrate");
        }
        let file = match wish["file"].as_str().map(Path::new) {
            Some(path)
                if !path.is_absolute()
                    || path.exists()
                    || path
                        .extension()
                        .is_none_or(|e| !e.eq_ignore_ascii_case("mp4")) =>
            {
                return Err("file");
            }
            other => other,
        };
        let mut target = None;
        if file.is_none() {
            let service = wish["service"].as_str().unwrap_or("");
            let custom = wish["server"].as_str().unwrap_or("");
            let server = server(service, custom).ok_or("address")?;
            target = Some((server, stream_key(service).ok_or("key")?));
        }
        let recorded = |name: &&'static str| {
            wish["routes"].get(*name).is_some()
                && source
                    .1
                    .as_ref()
                    .is_some_and(|a| a.tracks.iter().any(|t| t.name == *name))
        };
        let mut routes: Vec<&'static str> = sound::ROUTES
            .iter()
            .copied()
            .filter(|n| recorded(n))
            .collect();
        if routes.is_empty() {
            // Services expect sound. An unknown route is always silent.
            routes.push("Silence");
        }
        let args = |text: &str| text.split(' ').map(String::from).collect::<Vec<_>>();
        // Without a CUDA context the encoder needs 240 MB less memory.
        let card = if coder::nvenc() {
            ":,vendor_id=0x10de"
        } else {
            ""
        };
        let mut line = args(&format!(
            "-hide_banner -loglevel repeat+level+error -nostats \
             -init_hw_device d3d11va=gpu{card} -filter_hw_device gpu \
             -f rawvideo -pix_fmt nv12 -s 1920x1080 -r 60 -color_range tv -colorspace bt709 \
             -color_primaries bt709 -color_trc bt709 -i pipe:0"
        ));
        let voice = sound::Finish::chosen().voice();
        let mut pipes = vec![];
        for name in &routes {
            let label = name.to_ascii_lowercase();
            let (path, pipe) = sound::pipe(&label, 65536).map_err(|_| "start")?;
            line.extend(args(
                "-f s16le -ar 48000 -ch_layout stereo -probesize 32 -analyzeduration 0 -i",
            ));
            line.push(path.clone());
            pipes.push((*name, path, pipe));
        }
        if routes.len() > 1 {
            let mut before = String::new();
            let inputs: String = (1..=routes.len())
                .map(|i| match voice {
                    Some(filters) if routes[i - 1] == "Mic" => {
                        before = format!("[{i}:a]{filters}[mic];");
                        "[mic]".into()
                    }
                    _ => format!("[{i}:a]"),
                })
                .collect();
            line.push("-filter_complex".into());
            line.push(format!(
                "{before}{inputs}amix=inputs={}:normalize=0,alimiter=limit=0.95:latency=1[a]",
                routes.len()
            ));
            line.extend(args("-map 0:v -map [a]"));
        } else {
            line.extend(args("-map 0:v -map 1:a"));
            if let Some(filters) = voice.filter(|_| routes[0] == "Mic") {
                line.extend(["-af".into(), filters.into()]);
            }
        }
        line.extend(args(&format!(
            "-vf hwupload -c:v h264_nvenc -surfaces 8 -preset p4 -tune hq -profile:v high -rc cbr \
             -b:v {kilobits}k -maxrate {kilobits}k -bufsize {}k -g 120 -bf 2 -spatial-aq 1 \
             -fps_mode passthrough -c:a aac -b:a 160k -ar 48000",
            kilobits * 2
        )));
        if let Some(file) = file {
            // A rehearsal never touches the network.
            let seconds = wish["seconds"].as_i64().unwrap_or(20).clamp(5, 300);
            line.extend(args(&format!("-t {seconds} -movflags +faststart")));
            line.push(file.to_str().ok_or("file")?.into());
        } else {
            line.extend(args("-flvflags no_duration_filesize -f flv pipe:1"));
        }
        let levels = Self::read_levels(wish);
        Self::write_scene(folder, wish).map_err(|_| "start")?;
        let session = folder.file_name().unwrap_or_default().to_string_lossy();
        let (picture, frames) = link().map_err(|_| "start")?;
        let mut program = Command::new(tool("stream.exe"))
            .arg(format!("Local\\Vesper-{session}-air"))
            .arg(folder.join("air.scene"))
            .creation_flags(HIDDEN)
            .stdin(Stdio::piped())
            .stdout(frames)
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| "start")?;
        let sender = Command::new(ffmpeg())
            .args(coder::suited(line))
            .creation_flags(HIDDEN | BELOW_NORMAL)
            .stdin(picture)
            .stdout(if file.is_some() {
                Stdio::null()
            } else {
                Stdio::piped()
            })
            .stderr(Stdio::piped())
            .spawn();
        let mut sender = match sender {
            Ok(sender) => sender,
            Err(_) => {
                let _ = program.kill();
                let _ = program.wait();
                return Err("start");
            }
        };
        let messages = program.stderr.take().unwrap();
        let errors = sender.stderr.take().unwrap();
        let encoded = sender.stdout.take();
        let numbers = json!({"start": wish["start"], "state": "connecting", "reason": "",
            "since": 0, "reconnects": 0, "dropped": 0, "repeated": 0, "frames": 0, "kilobits": 0,
            "view": "", "camera": ""});
        let show = Arc::new_cyclic(|me: &std::sync::Weak<Self>| {
            let me = me.clone();
            let publisher = target.map(|(server, key)| {
                Publisher::start(server, key, move |event| {
                    // Not there yet, or gone: nobody to tell.
                    for _ in 0..100 {
                        if let Some(show) = me.upgrade() {
                            return show.network(event);
                        }
                        thread::sleep(Duration::from_millis(10));
                    }
                })
            });
            Self {
                folder: folder.into(),
                over: Gate::default(),
                stopping: AtomicBool::new(false),
                numbers: Mutex::new(numbers),
                levels: Mutex::new(levels),
                source: Mutex::default(),
                began: Gate::default(),
                start: Default::default(),
                control: Mutex::new(program.stdin.take()),
                program: Mutex::new(program),
                sender: Mutex::new(sender),
                publisher,
                measured: Mutex::new((Instant::now(), 0)),
                pipes: pipes.iter().map(|p| p.1.clone()).collect(),
                threads: Mutex::default(),
            }
        });
        show.source(source);
        show.publish(json!({}));
        if let (Some(publisher), Some(encoded)) = (show.publisher.clone(), encoded) {
            show.run(move |_| publisher.read(encoded));
        }
        show.run(|show| show.follow_program(messages));
        show.run(|show| show.follow_sender(errors));
        for (name, _, pipe) in pipes {
            show.run(move |show| show.speak(name, pipe));
        }
        Ok(show)
    }
    fn run(self: &Arc<Self>, work: impl FnOnce(&Self) + Send + 'static) {
        let me = self.clone();
        let thread = thread::spawn(move || work(&me));
        self.threads.lock().unwrap().push(thread);
    }
    fn source(&self, source: Source) {
        let line = format!("source {}\n", source.0);
        *self.source.lock().unwrap() = source;
        if let Some(control) = &mut *self.control.lock().unwrap() {
            let _ = control.write_all(line.as_bytes());
        }
    }
    fn read_levels(wish: &Value) -> (bool, HashMap<String, i64>) {
        let quiet = wish["quiet"] == true || wish["hide"] == true;
        let levels = wish["routes"].as_object().into_iter().flatten();
        let level = |v: &Value| v.as_f64().unwrap_or(0.).clamp(0., 200.) as i64;
        (quiet, levels.map(|(k, v)| (k.clone(), level(v))).collect())
    }
    fn write_scene(folder: &Path, wish: &Value) -> io::Result<()> {
        let text = scene_text(&wish["scene"], wish["hide"] == true);
        session::replace(folder, "air.scene", &text)
    }
    /// Scene, levels, mute and the away card can change while on air.
    fn adjust(&self, wish: &Value) {
        *self.levels.lock().unwrap() = Self::read_levels(wish);
        let _ = Self::write_scene(&self.folder, wish);
    }
    fn publish(&self, values: Value) {
        let mut numbers = self.numbers.lock().unwrap();
        for (key, value) in values.as_object().into_iter().flatten() {
            numbers[key] = value.clone();
        }
        report(&self.folder, &numbers);
    }
    fn number(&self, name: &str) -> Value {
        self.numbers.lock().unwrap()[name].clone()
    }

    fn follow_program(&self, messages: impl Read) {
        for line in io::BufReader::new(messages).lines().map_while(Result::ok) {
            let words: Vec<_> = line.split_whitespace().collect();
            let number = |i: usize| words.get(i).and_then(|v| v.parse::<i64>().ok());
            match words[..] {
                ["start", ..] => {
                    self.start.store(number(1).unwrap_or(0), Ordering::SeqCst);
                    self.began.open();
                }
                ["view", view, ..] => self.publish(json!({"view": view})),
                ["camera", camera, ..] => self.publish(json!({"camera": camera})),
                ["stats", ..] => {
                    self.publish(json!({"frames": number(1), "repeated": number(2)}));
                    self.settle();
                }
                _ => {}
            }
        }
        self.began.open();
    }
    fn now() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |t| t.as_secs())
    }
    /// Once a second: what the network did, or that a rehearsal runs.
    fn settle(&self) {
        let Some(sender) = &self.publisher else {
            if self.number("state") == "connecting" {
                self.publish(json!({"state": "live", "since": Self::now()}));
            }
            return;
        };
        let sent = sender.sent.load(Ordering::Relaxed);
        let (then, before) =
            std::mem::replace(&mut *self.measured.lock().unwrap(), (Instant::now(), sent));
        let passed = then.elapsed().as_secs_f64().max(0.1);
        let started = self.number("since") != 0;
        self.publish(json!({
            "dropped": if started { sender.dropped() } else { 0 },
            "kilobits": ((sent - before) as f64 * 8. / 1000. / passed).round() as u64,
        }));
    }
    fn network(&self, event: &str) {
        if self.stopping.load(Ordering::SeqCst) {
            return;
        }
        let since = self.number("since");
        let before = since != 0;
        match event {
            "live" => {
                let reconnects = self.number("reconnects").as_u64().unwrap_or(0);
                self.publish(json!({
                    "state": "live", "reason": "",
                    "since": if before { since } else { Self::now().into() },
                    "reconnects": reconnects + u64::from(before),
                }));
            }
            "lost" => {
                let state = if before { "reconnecting" } else { "connecting" };
                self.publish(json!({"state": state, "reason": "network"}));
            }
            _ => {
                self.publish(json!({"state": "failed", "reason": event}));
                self.over.open();
            }
        }
    }
    /// The encoder only writes when something is wrong.
    fn follow_sender(&self, errors: impl Read) {
        let mut tail = String::new();
        for line in io::BufReader::new(errors)
            .split(b'\n')
            .map_while(Result::ok)
        {
            tail = String::from_utf8_lossy(&line)
                .trim()
                .chars()
                .take(200)
                .collect();
        }
        let status = wait(&self.sender, Duration::from_secs(600));
        if !self.stopping.load(Ordering::SeqCst) && self.number("state") != "failed" {
            if self.publisher.is_none() && status.is_some_and(|s| s.success()) {
                self.publish(json!({"state": "ended"}));
            } else {
                self.publish(json!({"state": "failed", "reason": "encoder", "detail": tail}));
            }
        }
        self.over.open();
    }
    /// Send one route in real time on the clock of the first frame.
    fn speak(&self, name: &str, mut pipe: fs::File) {
        if !sound::accept(&pipe) {
            return;
        }
        self.began.wait(Duration::from_secs(10));
        let start = self.start.load(Ordering::SeqCst);
        if start == 0 {
            return;
        }
        let wide = i128::from(start) * i128::from(RATE) / i128::from(frequency());
        let mut cursor = wide as i64;
        while !self.over.is_open() {
            let track = loop {
                let audio = self.source.lock().unwrap().1.clone();
                let track = audio.and_then(|a| a.tracks.iter().find(|t| t.name == name).cloned());
                let late = sound::now() - cursor - CHUNK;
                // Packets arrive up to 20 ms late. A silent source sends none.
                let here = || {
                    track.as_ref().is_some_and(|t| {
                        let (live, end) = t.end();
                        live && end >= cursor + CHUNK
                    })
                };
                if late > RATE / 5 || (late >= 0 && here()) {
                    break track;
                }
                let pause = (-late as f64 / RATE as f64).clamp(0.004, 0.04);
                thread::sleep(Duration::from_secs_f64(pause));
            };
            let level = {
                let (quiet, levels) = &*self.levels.lock().unwrap();
                if *quiet {
                    0
                } else {
                    levels.get(name).copied().unwrap_or(0)
                }
            };
            let mut data = match track {
                Some(track) if level > 0 => track.recent(cursor, CHUNK),
                _ => vec![0; CHUNK as usize * 4],
            };
            if level != 100 && level > 0 {
                louder(&mut data, level);
            }
            if pipe.write_all(&data).is_err() {
                return;
            }
            cursor += CHUNK;
        }
    }

    /// Stop sending first, then wait for the last bytes to leave.
    fn close(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        self.control.lock().unwrap().take();
        self.over.open();
        if let Some(publisher) = &self.publisher {
            publisher.close();
        }
        for (child, limit) in [(&self.sender, 6), (&self.program, 3)] {
            if wait(child, Duration::from_secs(limit)).is_none() {
                let mut child = child.lock().unwrap();
                let _ = child.kill();
                let _ = child.wait();
            }
        }
        let threads = std::mem::take(&mut *self.threads.lock().unwrap());
        for _ in 0..50 {
            if threads.iter().all(|t| t.is_finished()) {
                break;
            }
            // Wake a thread that still waits for FFmpeg to open its pipe.
            for path in &self.pipes {
                drop(fs::File::open(path));
            }
            thread::sleep(Duration::from_millis(20));
        }
        if self.number("state") != "failed" {
            self.publish(json!({"state": "ended"}));
        }
    }
}

/// Sound at a percentage of its level, without wrapping around.
fn louder(data: &mut [u8], level: i64) {
    for sample in data.as_chunks_mut::<2>().0 {
        let value = i64::from(i16::from_le_bytes(*sample)) * level / 100;
        *sample = (value.clamp(-32768, 32767) as i16).to_le_bytes();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_scene_cannot_add_lines() {
        let scene = json!({"mode": 2, "game": false,
            "camera": {"x": 0.5, "mirror": true, "device": "a\r\nhide 0"}});
        assert_eq!(
            scene_text(&scene, true),
            "mode 2\ngame 0\nhide 1\ncamera 0.5 0.94 30 1\ndevice a hide 0\n"
        );
    }
    #[test]
    fn levels_never_wrap() {
        let mut data = [30000i16, -30000, 100].map(i16::to_le_bytes).concat();
        louder(&mut data, 200);
        assert_eq!(data, [32767i16, -32768, 200].map(i16::to_le_bytes).concat());
    }
    #[test]
    fn only_known_services_have_an_address() {
        assert!(server("twitch", "").is_some() && server("youtube", "x").is_some());
        assert!(server("kick", "").is_none() && server("other", "rtmp://a/b").is_none());
        assert!(server("custom", "rtmp://127.0.0.1:1935/live").is_some());
    }
}
