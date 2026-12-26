//! One capture session: the desktop, one window, or whichever game is in
//! focus. It outlives the window, restarts the capture process after an
//! interruption, and tells the app what happened through small files.
use super::*;
use std::{env::var, io::BufRead, io::Write, process::ChildStdin, sync::Condvar};

/// A window of 0 is the desktop.
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Target {
    pub window: u64,
    pub pid: u32,
    pub born: u64,
}

/// Something that threads can wait for, for a limited time.
#[derive(Default)]
pub struct Gate(Mutex<bool>, Condvar);
impl Gate {
    pub fn open(&self) {
        *self.0.lock().unwrap() = true;
        self.1.notify_all();
    }
    pub fn wait(&self, limit: Duration) -> bool {
        let shut = self.0.lock().unwrap();
        *self
            .1
            .wait_timeout_while(shut, limit, |open| !*open)
            .unwrap()
            .0
    }
    pub fn is_open(&self) -> bool {
        *self.0.lock().unwrap()
    }
}

/// These conditions pass. Identity, shortcut and storage failures do not.
fn interruption(message: &str) -> Option<&'static str> {
    Some(match message {
        "Source resized" => "resize",
        "Source turned" => "turn",
        "Selected window unavailable" => "hidden",
        "Selected window too small" => "small",
        "Source frame timeout" => "frames",
        "Capture deadline missed" => "deadline",
        "Source stalled or encoder busy" => "gap",
        _ => return None,
    })
}

/// What the app shows about a session.
#[derive(Default)]
struct State {
    saved: u64,
    latest: String,
    phase: String,
    reason: String,
    recording: String,
    replay: String,
    preview: u32,
    view: String,
    game: String,
    window: String,
    mic: String,
    keys: String,
    /// The game gives no pictures, so the desktop is shown.
    silent: String,
    canvas: String,
    /// The newest snapshot, while the disk does not accept it.
    pending: Option<String>,
}
impl State {
    fn hear(&mut self, message: &str) {
        let set = |to: &mut String| *to = message.into();
        let recording = matches!(self.recording.as_str(), "part-on" | "part-paused");
        match message {
            "part-failed" | "part-on" | "part-paused" => set(&mut self.recording),
            "replay-on" | "replay-off" => set(&mut self.replay),
            "recovering" if recording || self.replay == "replay-off" => {
                self.recording = "part-interrupted".into();
            }
            "part-timed" if recording => set(&mut self.recording),
            "part-off" | "ended" if recording => self.recording = "part-off".into(),
            _ => {}
        }
        match message {
            "hotkey" | "source" | "gap" => set(&mut self.reason),
            "view-game" | "view-desktop" => {
                set(&mut self.view);
                if message == "view-game" {
                    self.silent.clear();
                }
            }
            "game-silent" => set(&mut self.silent),
            "mic-muted" | "mic-on" => set(&mut self.mic),
            "armed" | "stopping" | "recovering" => set(&mut self.phase),
            _ => match message.split_once(' ') {
                Some(("ready", file)) => {
                    self.saved += 1;
                    self.latest = file.into();
                }
                Some(("window", _)) => set(&mut self.window),
                Some(("game", _)) => {
                    set(&mut self.game);
                    self.window.clear();
                    self.silent.clear();
                }
                Some(("extra-keys", _)) => set(&mut self.keys),
                Some(("canvas", _)) => set(&mut self.canvas),
                _ => {}
            },
        }
        // A bounded snapshot. A long session never grows a log which the
        // window would have to read again on every refresh.
        self.pending = Some(format!(
            "live {} {}\n{}\n{}\n{message}\n{}\n{}\npreview {}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n",
            self.saved,
            self.latest,
            self.phase,
            self.reason,
            self.recording,
            self.replay,
            self.preview,
            self.view,
            self.game,
            self.window,
            self.mic,
            self.keys,
            self.silent,
            self.canvas
        ));
    }
    fn flush(&mut self, folder: &Path) {
        if let Some(text) = &self.pending
            && replace(folder, "events", text).is_ok()
        {
            self.pending = None;
        }
    }
}
/// Swap a small file in one step, so a reader never sees half of it.
pub fn replace(folder: &Path, name: &str, text: &str) -> io::Result<()> {
    let temp = folder.join(format!("{name}.new"));
    fs::write(&temp, text)?;
    fs::rename(temp, folder.join(name))
}

struct Offer {
    target: Target,
    relaxed: bool,
    name: String,
}
struct Session {
    folder: PathBuf,
    clips: PathBuf,
    name: String,
    owner: u32,
    fps: i64,
    mbps: i64,
    history: i64,
    routes: String,
    /// Follow the game in focus, and find games that come into it.
    switching: bool,
    detect: bool,
    state: Mutex<State>,
    target: Mutex<Target>,
    /// A game that the capture process has not accepted yet.
    offer: Mutex<Option<Offer>>,
    interrupted: Mutex<Option<&'static str>>,
    /// When AMD's own encoder failed while it ran. Capture goes on through
    /// Windows, and a later reconnection tries it again.
    amf_failed: Mutex<Option<Instant>>,
    tuning: Mutex<()>,
    extras: shortcuts::Extras,
    air: stream::Air,
}

pub fn main(args: &[std::ffi::OsString]) -> Done {
    let text: Vec<&str> = args.iter().filter_map(|a| a.to_str()).collect();
    let [name, window, pid, born, "--owner", owner] = text[..] else {
        return Err(Fail::Bad("Invalid selection"));
    };
    let bad = |_| Fail::Bad("Invalid selection");
    let target = Target {
        window: window.parse().map_err(bad)?,
        pid: pid.parse().map_err(bad)?,
        born: born.parse().map_err(bad)?,
    };
    let switching = var("VESPER_AUTO_SWITCH").is_ok_and(|v| v == "1");
    let digits = name.strip_prefix("window-").unwrap_or("");
    let whole = target.window != 0 && target.pid != 0 && target.born != 0;
    require(
        !digits.is_empty()
            && digits.bytes().all(|b| b.is_ascii_digit())
            && (whole || (switching && target == Target::default())),
        "Invalid selection",
    )?;
    let folder = recorder::root().join("runs").join(name);
    let result = prepare(
        &folder,
        name,
        target,
        switching,
        owner.parse().map_err(bad)?,
    )
    .and_then(|session| {
        let result = session.record(digits);
        if result.is_err() {
            failed(&folder);
            // Someone in a game only learns about it from here.
            session.extras.hear("failed");
            thread::sleep(Duration::from_millis(2600));
        }
        result
    });
    if result.is_err() {
        failed(&folder);
    }
    if var("VESPER_CLIP_IMAGE").is_ok_and(|v| v == "1") {
        let _ = fs::remove_file(folder.join("overlay.rgba"));
    }
    result
}
/// Tell the window that this session is over, once.
fn failed(folder: &Path) {
    let path = folder.join("events");
    let told = fs::read_to_string(&path).is_ok_and(|t| t.ends_with("\nfailed\n"));
    if !told && let Ok(mut out) = fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = out.write_all(b"\nfailed\n");
    }
}
fn prepare(
    folder: &Path,
    name: &str,
    target: Target,
    switching: bool,
    owner: u32,
) -> Done<Session> {
    let profile = var("VESPER_PROFILE").unwrap_or_else(|_| "120,40,60".into());
    let profile: Vec<i64> = profile.split(',').filter_map(|v| v.parse().ok()).collect();
    let [fps, mbps, history] = profile[..] else {
        return Err(Fail::Bad("Unsupported replay profile"));
    };
    require(
        RATES.contains(&fps)
            && [25, 40, 60, 90, 120].contains(&mbps)
            && [15, 30, 60, 120].contains(&history)
            && history * mbps <= 7200,
        "Unsupported replay profile",
    )?;
    let routes = var("VESPER_AUDIO").unwrap_or_default();
    sound::pin_microphone(&routes);
    save::GENTLE.store(
        var("VESPER_GAME_FIRST").is_ok_and(|v| v == "1"),
        Ordering::Relaxed,
    );
    let quiet = var("VESPER_START").is_ok_and(|v| v == "record");
    Ok(Session {
        folder: folder.into(),
        clips: std::env::var_os("VESPER_CLIP_DIR").map_or(folder.into(), PathBuf::from),
        name: name.into(),
        owner,
        fps,
        mbps,
        history,
        routes,
        switching,
        detect: switching && var("VESPER_DETECT").is_ok_and(|v| v == "1"),
        state: Mutex::new(State {
            recording: "part-off".into(),
            replay: if quiet { "replay-off" } else { "replay-on" }.into(),
            ..Default::default()
        }),
        target: Mutex::new(target),
        offer: Mutex::default(),
        interrupted: Mutex::default(),
        amf_failed: Mutex::default(),
        tuning: Mutex::default(),
        extras: shortcuts::Extras::new(name),
        air: stream::Air::new(folder),
    })
}

/// Give the pipe back a closed end once the capture process is gone.
type Control = Mutex<Option<ChildStdin>>;
fn send(pipe: &Control, data: &[u8]) -> bool {
    let mut pipe = pipe.lock().unwrap();
    pipe.as_mut()
        .is_some_and(|p| p.write_all(data).and_then(|()| p.flush()).is_ok())
}

impl Session {
    /// One line in the session's own log of switches.
    fn log(&self, line: &str) {
        let file = self.folder.join("switches.txt");
        // A session of days stays small too.
        if fs::metadata(&file).is_ok_and(|m| m.len() > 1 << 18) {
            return;
        }
        let file = fs::OpenOptions::new().create(true).append(true).open(file);
        let _ = file.and_then(|mut f| writeln!(f, "{line}"));
    }
    fn event(&self, message: &str) {
        self.extras.hear(message);
        if message == "part-failed" {
            shortcuts::signal(&self.name, "record", false);
        }
        let mut state = self.state.lock().unwrap();
        state.hear(message);
        state.flush(&self.folder);
    }
    fn stopped(&self) -> bool {
        self.folder.join("stop").exists()
    }
    fn choose(&self, target: Target, relaxed: bool, name: String) {
        *self.target.lock().unwrap() = target;
        save::GENTLE.store(relaxed, Ordering::Relaxed);
        self.extras.play_game(name);
        self.event(&if target.pid == 0 {
            "game none".into()
        } else {
            format!("game {} {} {}", target.window, target.pid, target.born)
        });
    }

    fn record(&self, digits: &str) -> Done {
        if self.stopped() {
            self.event("ended");
            return Ok(());
        }
        // Shortcuts stay registered while the capture process reconnects, and
        // a stream goes on.
        thread::scope(|scope| {
            let event = |message: &str| self.event(message);
            scope.spawn(move || self.extras.listen(&event));
            scope.spawn(|| self.extras.hold_pad());
            scope.spawn(|| {
                let game = || self.target.lock().unwrap().pid;
                self.extras.hold_inputs(game);
            });
            scope.spawn(|| self.extras.hold_webcam());
            scope.spawn(|| {
                self.extras.hold_light(|| {
                    let target = self.target.lock().unwrap();
                    (target.window, target.pid)
                });
            });
            scope.spawn(|| self.air.watch());
            let result = self.attempts(digits);
            self.extras.close();
            self.air.close();
            result
        })
    }
    fn attempts(&self, digits: &str) -> Done {
        let (mut attempts, mut close, mut odd) = (0, 0, 0);
        let mut id = digits.to_owned();
        let mut start = var("VESPER_START").unwrap_or_default();
        let mut told = false;
        loop {
            *self.interrupted.lock().unwrap() = None;
            let began = Instant::now();
            let error = match self.once(&id, &start) {
                Ok(mut report) => {
                    report["reconnections"] = attempts.into();
                    fs::write(self.folder.join("replay.json"), report.to_string())?;
                    self.event("ended");
                    return Ok(());
                }
                Err(error) => error,
            };
            let mut reason = *self.interrupted.lock().unwrap();
            // A driver reset or an encoder fault has no name here. Capture ran
            // before, so it may again. A few tries, then give up.
            if reason.is_none() && !self.stopped() {
                let state = self.state.lock().unwrap();
                let known = matches!(state.reason.as_str(), "hotkey" | "source");
                let ran = state.phase == "armed" || odd > 0 && state.phase == "recovering";
                drop(state);
                if began.elapsed().as_secs() > 60 {
                    odd = 0;
                }
                if !known && ran && odd < 3 {
                    odd += 1;
                    reason = Some("failed");
                    self.event("recovering");
                }
            }
            let (phase, replay, saved, recording) = {
                let state = self.state.lock().unwrap();
                let recording = state.recording.clone();
                (
                    state.phase.clone(),
                    state.replay.clone(),
                    state.saved,
                    recording,
                )
            };
            if recording == "part-interrupted" && !std::mem::replace(&mut told, true) {
                self.extras.hear("part-interrupted");
            }
            let Some(reason) = reason.filter(|_| phase != "stopping") else {
                return Err(error);
            };
            if replay == "replay-off" {
                // The recording has ended and there is no replay to refill.
                self.event("ended");
                return Ok(());
            }
            // Reconnect for replay only. Never restart a recording by itself.
            start.clear();
            attempts += 1;
            close = if began.elapsed().as_secs() > 15 {
                1
            } else {
                5.min(close + 1)
            };
            let about = serde_json::json!({"count": attempts, "last": reason, "saved": saved});
            let _ = fs::write(self.folder.join("recovery.json"), about.to_string());
            self.event("recovering");
            let delay = Duration::from_millis(400 << (close - 1));
            let target = *self.target.lock().unwrap();
            let resume = match self.wait_for(target, delay) {
                Some(resume) => resume,
                None if self.switching => {
                    // The game has closed. Go on with the desktop.
                    self.choose(Target::default(), false, String::new());
                    self.wait_for(Target::default(), delay).unwrap_or(false)
                }
                None => {
                    self.event("source");
                    return Err(error);
                }
            };
            if !resume || self.stopped() {
                self.event("ended");
                return Ok(());
            }
            // Frame numbers start again. Use a fresh number for the files.
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
            id = now.map_or(0, |t| t.as_nanos()).to_string();
        }
    }
    /// Whether to go on, once the window can be captured. None when it closed.
    /// The capture process checks the identity again on every attempt.
    fn wait_for(&self, target: Target, delay: Duration) -> Option<bool> {
        use windows_sys::Win32::{Foundation::*, System::Threading::*, UI::WindowsAndMessaging::*};
        // A stopped tray must never restart recording.
        let owner = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, self.owner) };
        if owner.is_null() {
            return Some(false);
        }
        let until = Instant::now() + delay;
        let window = target.window as HWND;
        let result = loop {
            if self.stopped() || unsafe { WaitForSingleObject(owner, 0) } != WAIT_TIMEOUT {
                break Some(false);
            }
            let mut pid = 0;
            unsafe { GetWindowThreadProcessId(window, &mut pid) };
            if target.pid != 0 && pid != target.pid {
                break None;
            }
            let shown =
                self.switching || unsafe { IsWindowVisible(window) != 0 && IsIconic(window) == 0 };
            if shown && Instant::now() >= until {
                break Some(true);
            }
            thread::sleep(Duration::from_millis(200));
        };
        unsafe { CloseHandle(owner) };
        result
    }

    /// Run the capture process until it ends.
    fn once(&self, id: &str, start: &str) -> Done<serde_json::Value> {
        let target = *self.target.lock().unwrap();
        let relaxed = save::GENTLE.load(Ordering::Relaxed);
        self.extras.restart();
        let mut capture = Command::new(tool("wgc.exe"));
        if avoids_amf(*self.amf_failed.lock().unwrap(), Instant::now()) {
            capture.env("VESPER_ENCODER", "windows");
        }
        let mut child = capture
            .args([target.window.to_string(), target.pid.to_string()])
            .args(["0", "2", "20000"])
            .arg(self.folder.join("wgc.csv"))
            .args(["--continuous", "6", &effort(), "0", "cs16", "f8"])
            .args([target.born.to_string(), self.owner.to_string()])
            .args([self.fps, self.mbps, self.history].map(|v| v.to_string()))
            .env("VESPER_GAME_FIRST", if relaxed { "1" } else { "0" })
            .env("VESPER_START", start)
            .creation_flags(HIDDEN)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let id_of_child = child.id();
        self.state.lock().unwrap().preview = id_of_child;
        let pipe: Control = Mutex::new(child.stdin.take());
        let messages = child.stderr.take().unwrap();
        let source = child.stdout.take().unwrap();
        let audio = Arc::new(sound::Audio::new(
            self.history,
            &self.routes,
            &self.extras.muted,
        ));
        let done = Gate::default();
        let (audio, done, pipe) = (&audio, &done, &pipe);
        thread::scope(|scope| {
            scope.spawn(move || {
                // Lossy lines, so an odd byte never ends the thread.
                for line in io::BufReader::new(messages)
                    .split(b'\n')
                    .map_while(Result::ok)
                {
                    let line = String::from_utf8_lossy(&line);
                    if self.listen(line.trim(), audio) {
                        // Games can come and go faster than sound opens.
                        scope.spawn(move || {
                            let _one = self.tuning.lock().unwrap();
                            if !done.is_open() {
                                audio.follow(*self.target.lock().unwrap());
                            }
                        });
                    }
                }
            });
            scope.spawn(move || self.control(pipe, done, audio));
            if self.detect {
                scope.spawn(move || self.watch(pipe, done));
            }
            audio.start(target, id_of_child);
            self.air.attach(id_of_child, Some(audio.clone()));
            let event = |message: &str| self.event(message);
            let result = save::receive(
                source,
                &save::Job {
                    folder: &self.clips,
                    id,
                    fps: self.fps,
                    history: self.history,
                    audio,
                    extras: &self.extras,
                    event: &event,
                },
            );
            let ended_well = result.is_ok() && ended(&child, Duration::from_secs(10));
            done.open();
            self.air.attach(0, None);
            audio.close();
            // Without a reader or a controller it ends by itself.
            pipe.lock().unwrap().take();
            if !ended(&child, Duration::from_secs(10)) {
                let _ = child.kill();
            }
            let status = child.wait()?;
            let mut report = result?;
            require(ended_well && status.success(), "Capture failed")?;
            report["fps"] = self.fps.into();
            report["mbps"] = self.mbps.into();
            report["history"] = self.history.into();
            Ok(report)
        })
    }

    /// Act on a message of the capture process. True when the Game sound has
    /// to come from somewhere else now.
    fn listen(&self, message: &str, audio: &sound::Audio) -> bool {
        if message.starts_with("PART_")
            || (message.starts_with("F8 #") && message.contains(" accepted "))
        {
            audio.hold();
        }
        if message.starts_with("AMF ") {
            *self.amf_failed.lock().unwrap() = Some(Instant::now());
        }
        match message {
            "PART_ON" | "PART_PAUSED" | "PART_TIMED" | "PART_OFF" | "PART_FAILED" | "REPLAY_ON"
            | "REPLAY_OFF" | "VIEW_GAME" | "VIEW_DESKTOP" | "SHOT" | "SHOT_FAILED" | "ARMED"
            | "STOPPING" => self.event(&message.to_ascii_lowercase().replace('_', "-")),
            "GAME_SILENT" => self.event("game-silent"),
            "GAME_LEFT" => {
                self.choose(Target::default(), false, String::new());
                return true;
            }
            "Window identity lost" | "Selected process changed" | "Source identity unavailable"
                if self.switching =>
            {
                // The game closed while capture was starting.
                *self.interrupted.lock().unwrap() = Some("hidden");
                self.event("recovering");
            }
            "Window identity lost" | "Selected process changed" => self.event("source"),
            _ => {
                if let Some(reason) = interruption(message) {
                    *self.interrupted.lock().unwrap() = Some(reason);
                    self.event("recovering");
                } else if let Some(window) =
                    message.strip_prefix("WINDOW ").and_then(|v| v.parse().ok())
                {
                    // The same game replaced its window.
                    self.target.lock().unwrap().window = window;
                    self.event(&format!("window {window}"));
                } else if let Some(size) = message.strip_prefix("CANVAS ") {
                    let sides = size.split(' ').filter_map(|v| v.parse::<u32>().ok());
                    if let [w, h] = sides.collect::<Vec<_>>()[..] {
                        webcam::UPRIGHT.store(h > w, Ordering::Relaxed);
                        self.event(&format!("canvas {w} {h}"));
                    }
                } else if let Some(switch) = message.strip_prefix("SWITCH ") {
                    // How long it took until the other view was there.
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |t| t.as_secs());
                    self.log(&format!("{now} {switch}"));
                } else if let Some(pid) = message.strip_prefix("GAME_ADOPTED ") {
                    let pid = pid.parse().ok();
                    let mut offer = self.offer.lock().unwrap();
                    let taken = offer.take_if(|o| Some(o.target.pid) == pid);
                    drop(offer);
                    if let Some(offer) = taken {
                        self.choose(offer.target, offer.relaxed, offer.name);
                        return true;
                    }
                } else if message.starts_with("F8 #") {
                    let answer = message.split_whitespace().nth(2).unwrap_or("");
                    if let Some(slot) = refused(message) {
                        self.extras.refuse(slot);
                    }
                    self.event(&format!("request {answer}"));
                } else if message.starts_with("F8 unavailable")
                    || message.starts_with("Shortcut unavailable")
                {
                    self.event("hotkey");
                }
            }
        }
        false
    }

    /// Passes on a stop, and publishes the sound levels.
    fn control(&self, pipe: &Control, done: &Gate, audio: &sound::Audio) {
        use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
        let mut polls = 0;
        let mut previous = String::new();
        while !done.wait(Duration::from_millis(160)) {
            if self.stopped() {
                send(pipe, b"Q");
                return;
            }
            polls += 1;
            // Levels replace a file. Do that once a second during a game.
            // Sound and control go on as before.
            let playing = || {
                save::GENTLE.load(Ordering::Relaxed)
                    && unsafe { GetForegroundWindow() } as u64 == self.target.lock().unwrap().window
            };
            let shown = || self.folder.join(crate::news::WANTED).exists();
            if !audio.tracks.is_empty() && (polls % 6 == 0 || !playing()) && shown() {
                let levels = audio.meters();
                if levels != previous && replace(&self.folder, "levels", &levels).is_ok() {
                    previous = levels;
                }
            }
            if polls % 6 == 0 {
                self.state.lock().unwrap().flush(&self.folder);
            }
        }
    }

    /// Offer each game that comes into focus to the capture process.
    fn watch(&self, pipe: &Control, done: &Gate) {
        let priority = match var("VESPER_PRIORITY").as_deref() {
            Ok("game") => Some(true),
            Ok("standard") => Some(false),
            _ => None,
        };
        detect::watch(done, priority, |target, relaxed, name| {
            // A new window of the same game is followed by capture itself.
            let now = *self.target.lock().unwrap();
            if (now.pid, now.born) == (target.pid, target.born) {
                return true;
            }
            *self.offer.lock().unwrap() = Some(Offer {
                target,
                relaxed,
                name: shortcuts::tidy(&name),
            });
            let mut data = b"G".to_vec();
            data.extend(target.window.to_le_bytes());
            data.extend(target.born.to_le_bytes());
            data.extend(target.pid.to_le_bytes());
            data.extend(u32::from(relaxed).to_le_bytes());
            send(pipe, &data)
        });
    }
}

/// The frame of a clip that was turned down, from `F8 #3 busy (slot 1200)`.
fn refused(message: &str) -> Option<i64> {
    let (answer, slot) = message.split_once(" (slot ")?;
    let slot = slot.strip_suffix(')')?.parse().ok()?;
    (!answer.ends_with(" accepted")).then_some(slot)
}

/// A replay is never interrupted to go back to AMD's encoder, because that
/// would empty it. This is asked only when capture starts again anyway.
fn avoids_amf(failed: Option<Instant>, now: Instant) -> bool {
    failed.is_some_and(|at| now.saturating_duration_since(at) < Duration::from_secs(600))
}
/// The encoder preset for this session. See `advanced.rs`.
fn effort() -> String {
    var("VESPER_EFFORT")
        .ok()
        .filter(|v| matches!(v.as_str(), "1" | "3" | "5"))
        .unwrap_or("1".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn amd_gets_another_chance_later() {
        let now = Instant::now();
        assert!(!avoids_amf(None, now));
        assert!(avoids_amf(Some(now), now + Duration::from_secs(5)));
        assert!(avoids_amf(Some(now), now + Duration::from_secs(599)));
        assert!(!avoids_amf(Some(now), now + Duration::from_secs(600)));
    }
    #[test]
    fn a_refusal_names_its_frame() {
        assert_eq!(refused("F8 #3 busy (slot 1200)"), Some(1200));
        assert_eq!(refused("F8 #1 warming (slot -1)"), Some(-1));
        assert_eq!(refused("F8 #4 accepted (slot 1300)"), None);
        assert_eq!(refused("F8 #4"), None);
    }
    #[test]
    fn the_snapshot_keeps_what_matters() {
        let mut state = State {
            replay: "replay-on".into(),
            recording: "part-off".into(),
            preview: 7,
            ..Default::default()
        };
        let mut lines = |message: &str| -> Vec<String> {
            state.hear(message);
            let text = state.pending.clone().unwrap();
            text.lines().map(String::from).collect()
        };
        lines("armed");
        lines("part-on");
        lines("ready Vesper-1-2.mp4");
        lines("window 5");
        let now = lines("game 1 2 3");
        assert_eq!(now[0], "live 1 Vesper-1-2.mp4");
        assert_eq!(
            now[1..7],
            [
                "armed",
                "",
                "game 1 2 3",
                "part-on",
                "replay-on",
                "preview 7"
            ]
        );
        assert_eq!(now[8..12], ["game 1 2 3", "", "", ""]);
        assert_eq!(lines("recovering")[4], "part-interrupted");
        assert_eq!(lines("part-off")[4], "part-interrupted");
        lines("part-on");
        assert_eq!(lines("ended")[4], "part-off");
    }
}
