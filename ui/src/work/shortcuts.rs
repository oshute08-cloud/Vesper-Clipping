//! Optional helpers around a capture session: extra shortcuts, bookmarks,
//! shorter clips, microphone mute, save sounds and notes for the Library.
//! They keep working while the window is closed to the tray, and everything is
//! off unless the app asks for it.
use super::*;
use std::{
    collections::VecDeque,
    env::var,
    io::Write,
    sync::atomic::{AtomicI64, AtomicU32, AtomicU64},
};

const ACTIONS: [&str; 5] = ["short", "record", "mark", "mute", "shot"];
const NOTES_LIMIT: u64 = 4_000_000;

/// Read `short=2167,mark=...`. Values hold the key and its modifiers.
fn bindings(text: &str) -> Vec<(&'static str, u32)> {
    let mut keys: Vec<(&'static str, u32)> = vec![];
    for item in text.split(',') {
        let Some((name, value)) = item.split_once('=') else {
            continue;
        };
        let Some(name) = ACTIONS.into_iter().find(|a| *a == name) else {
            continue;
        };
        let Some(value) = value.parse().ok().filter(|v| *v < 2048) else {
            continue;
        };
        let new = keys.iter().all(|k| k.0 != name && k.1 != value);
        if new && crate::hotkey::Hotkey(value as u16).valid() {
            keys.push((name, value));
        }
    }
    keys
}

/// A short soft sound as a WAV file. `notes` are hertz and seconds.
fn tone(notes: &[(f64, f64)]) -> Vec<u8> {
    let rate = 48000.;
    let mut sound = vec![];
    for (hertz, seconds) in notes {
        let count = rate * seconds;
        for i in 0..count as usize {
            let i = i as f64;
            // Quick attack and a natural decay, without clicks.
            let shape = (i / 240.).min(1.) * (-5. * i / count).exp() * ((count - i) / 240.).min(1.);
            let wave = (2. * std::f64::consts::PI * hertz * i / rate).sin();
            sound.extend(((32767. * 0.16 * shape * wave) as i16).to_le_bytes());
        }
    }
    let mut out = b"RIFF".to_vec();
    out.extend((36 + sound.len() as u32).to_le_bytes());
    out.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    out.extend(48000u32.to_le_bytes());
    out.extend(96000u32.to_le_bytes());
    out.extend(b"\x02\0\x10\0data");
    out.extend((sound.len() as u32).to_le_bytes());
    out.extend(sound);
    out
}
fn notes(name: &str) -> &'static [(f64, f64)] {
    match name {
        "saved" => &[(784., 0.07), (1175., 0.16)],
        "record-on" => &[(587., 0.07), (880., 0.14)],
        "record-off" => &[(880., 0.07), (587., 0.14)],
        "mark" => &[(1319., 0.09)],
        "mute" => &[(440., 0.1)],
        "unmute" => &[(660., 0.1)],
        "shot" => &[(1568., 0.05), (1319., 0.05)],
        _ => &[(220., 0.12), (220., 0.12)],
    }
}

/// One of the capture process's named events.
struct Signal(windows_sys::Win32::Foundation::HANDLE);
impl Signal {
    fn open(session: &str, action: &str) -> Option<Self> {
        use windows_sys::Win32::System::Threading::{
            EVENT_MODIFY_STATE, OpenEventW, SYNCHRONIZATION_SYNCHRONIZE,
        };
        let name: Vec<u16> = format!("Local\\Vesper-{session}-{action}\0")
            .encode_utf16()
            .collect();
        let access = EVENT_MODIFY_STATE | SYNCHRONIZATION_SYNCHRONIZE;
        let handle = unsafe { OpenEventW(access, 0, name.as_ptr()) };
        (!handle.is_null()).then_some(Self(handle))
    }
    fn is_set(&self) -> bool {
        use windows_sys::Win32::System::Threading::WaitForSingleObject;
        unsafe { WaitForSingleObject(self.0, 0) == 0 }
    }
    fn set(&self, on: bool) -> bool {
        use windows_sys::Win32::System::Threading::{ResetEvent, SetEvent};
        let change = if on { SetEvent } else { ResetEvent };
        unsafe { change(self.0) != 0 }
    }
}
impl Drop for Signal {
    fn drop(&mut self) {
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
    }
}
pub fn signal(session: &str, action: &str, on: bool) -> bool {
    Signal::open(session, action).is_some_and(|s| s.set(on))
}

/// Seconds that a clip has at least.
const LEAST: i64 = 5;

/// A queue that forgets its oldest entry, so a long session stays small.
fn push<T>(queue: &mut VecDeque<T>, value: T) {
    if queue.len() >= 512 {
        queue.pop_front();
    }
    queue.push_back(value);
}

/// Which clips were asked for with the short key. A clip can wait behind
/// another one, so each press is matched with the answer to its own request.
#[derive(Default)]
struct Wishes {
    /// When the short key was pressed.
    asked: VecDeque<i64>,
    /// The frame of every request, short or not, that capture turned down.
    refused: VecDeque<i64>,
}
impl Wishes {
    /// Whether the clip of the request made at `mark` should be short. Clips
    /// arrive in the order of their requests, and `last` is their frame.
    fn take(&mut self, last: i64, mark: i64, origin: i64, clock: i64, fps: i64) -> bool {
        // The frame that capture picks for this moment, as in `coveringSlot`.
        let slot = |at: i64| {
            let passed = i128::from(at - origin) * i128::from(fps);
            if passed < 0 {
                return -1;
            }
            ((passed + i128::from(clock) - 1) / i128::from(clock)) as i64
        };
        let mut short = false;
        let refused = &self.refused;
        self.asked.retain(|at| {
            let turned_down = |end: i64| refused.iter().any(|r| (slot(*at)..end).contains(r));
            if *at <= mark {
                short |= !turned_down(last);
                return false;
            }
            // A second press within the same frame gets no clip of its own.
            !turned_down(last + 1)
        });
        self.refused.retain(|r| *r > last);
        short
    }
}

pub struct Extras {
    session: String,
    keys: Vec<(&'static str, u32)>,
    short_seconds: i64,
    /// Which two controller buttons save a clip. Zero for none.
    pad: usize,
    over: session::Gate,
    chime: bool,
    /// Tells on screen what happened.
    notice: Option<notice::Notice>,
    /// Whether a clip leaves out what the last one already has.
    fresh: bool,
    /// Whether the replay is saved when a recording starts.
    lead: bool,
    covered: AtomicI64,
    /// Each game with the time it came into focus. Empty for the desktop.
    games: Mutex<VecDeque<(i64, String)>>,
    notes: Option<PathBuf>,
    marks: Mutex<VecDeque<i64>>,
    pub muted: Arc<AtomicBool>,
    /// For the input overlay, when it was asked for.
    inputs: Option<pressed::Pressed>,
    webcam: Option<webcam::Webcam>,
    light: Option<webcam::Webcam>,
    wishes: Mutex<Wishes>,
    listener: AtomicU32,
    /// Counts sounds. Only the newest one that waits is played.
    sounds: AtomicU64,
}
pub fn tidy(name: &str) -> String {
    let words: Vec<_> = name.split_whitespace().collect();
    words.join(" ").chars().take(80).collect()
}
impl Extras {
    pub fn new(session: &str) -> Self {
        let read = |name| var(name).unwrap_or_default();
        let profile = read("VESPER_PROFILE");
        let history = profile.split(',').nth(2).and_then(|v| v.parse().ok());
        let history = history.unwrap_or(60);
        Self {
            session: session.into(),
            keys: bindings(&read("VESPER_KEYS")),
            short_seconds: match read("VESPER_SHORT").as_str() {
                "10" => 10,
                "20" => 20,
                "30" => 30,
                _ => 15,
            },
            pad: read("VESPER_PAD").parse().unwrap_or(0),
            over: session::Gate::default(),
            chime: read("VESPER_CHIME") == "1",
            notice: (read("VESPER_NOTICE") == "1").then(Default::default),
            fresh: read("VESPER_NO_OVERLAP") == "1",
            lead: read("VESPER_LEAD") == "1",
            covered: AtomicI64::new(-1),
            games: Mutex::new([(i64::MIN, tidy(&read("VESPER_GAME")))].into()),
            notes: std::env::var_os("VESPER_NOTES").map(PathBuf::from),
            marks: Mutex::default(),
            muted: Arc::default(),
            inputs: (read("VESPER_INPUTS") == "1").then(Default::default),
            webcam: (!read("VESPER_WEBCAM").is_empty())
                .then(|| webcam::Webcam::new(read("VESPER_WEBCAM"), history)),
            light: (read("VESPER_LIGHT") == "1")
                .then(|| webcam::Webcam::light(read("VESPER_FRAMING"), history)),
            wishes: Mutex::default(),
            listener: AtomicU32::new(0),
            sounds: AtomicU64::new(0),
        }
    }
    pub fn play_game(&self, name: String) {
        self.play_game_at(ticks(), name);
    }
    fn play_game_at(&self, at: i64, name: String) {
        let mut games = self.games.lock().unwrap();
        if games.back().is_some_and(|(_, last)| *last == name) {
            return;
        }
        if games.len() >= 512 {
            games.pop_front();
        }
        games.push_back((at, name));
    }
    /// The game that was in focus longest between two times. The desktop only
    /// counts when no game was.
    fn game_between(&self, from: i64, to: i64) -> String {
        let games = self.games.lock().unwrap();
        let mut best: Vec<(&str, i64)> = vec![];
        for (i, (start, name)) in games.iter().enumerate() {
            let end = games.get(i + 1).map_or(i64::MAX, |g| g.0);
            let time = end.min(to).saturating_sub((*start).max(from));
            if name.is_empty() || time <= 0 {
                continue;
            }
            match best.iter_mut().find(|(n, _)| n == name) {
                Some((_, sum)) => *sum += time,
                None => best.push((name, time)),
            }
        }
        best.into_iter()
            .max_by_key(|(_, time)| *time)
            .map_or(String::new(), |(name, _)| name.into())
    }

    /// Registers the shortcuts and acts on them until `close`. Returns at once
    /// without any. `event` tells the session what happened.
    pub fn listen(&self, event: &(dyn Fn(&str) + Sync)) {
        use windows_sys::Win32::{
            System::Threading::GetCurrentThreadId,
            UI::{
                Input::KeyboardAndMouse::{MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey},
                WindowsAndMessaging::{GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, WM_HOTKEY},
            },
        };
        if self.keys.is_empty() {
            return;
        }
        unsafe {
            let mut message: MSG = std::mem::zeroed();
            // Creates the message queue before anyone can post to it.
            PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
            let mut refused = String::new();
            for (i, (name, value)) in self.keys.iter().enumerate() {
                let (id, mods) = (i as i32 + 1, MOD_NOREPEAT | (value >> 8));
                if RegisterHotKey(std::ptr::null_mut(), id, mods, value & 255) == 0 {
                    refused += " ";
                    refused += name;
                }
            }
            if !refused.is_empty() {
                event(&format!("extra-keys{refused}"));
            }
            self.listener.store(GetCurrentThreadId(), Ordering::SeqCst);
            while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
                if message.message == WM_HOTKEY
                    && let Some((name, _)) = self.keys.get(message.wParam.wrapping_sub(1))
                {
                    self.act(name, event);
                }
            }
            for i in 0..self.keys.len() {
                UnregisterHotKey(std::ptr::null_mut(), i as i32 + 1);
            }
        }
    }
    /// Save a clip whenever the chosen controller buttons are pressed.
    pub fn hold_pad(&self) {
        pad::watch(self.pad, &self.over, || {
            if !signal(&self.session, "save", true) {
                self.play("refused");
            }
        });
    }
    /// Remember what is pressed while this process is in front.
    pub fn hold_inputs(&self, game: impl Fn() -> u32) {
        if let (Some(inputs), Some(notes)) = (&self.inputs, &self.notes) {
            inputs.watch(&self.over, game);
            pressed::tidy(notes);
        }
    }
    /// Keep the webcam on until `close`, if one was chosen.
    pub fn hold_webcam(&self) {
        if let (Some(camera), Some(notes)) = (&self.webcam, &self.notes) {
            camera.watch(&self.over, || (0, 0));
            webcam::tidy(notes, crate::webcam::Kind::Webcam);
        }
    }
    /// Remember how bright the game is while it is in HDR, if that was chosen.
    pub fn hold_light(&self, game: impl Fn() -> webcam::Seen + Sync) {
        if let (Some(light), Some(notes)) = (&self.light, &self.notes) {
            light.watch(&self.over, game);
            webcam::tidy(notes, crate::webcam::Kind::Light);
        }
    }
    pub fn close(&self) {
        self.over.open();
        use windows_sys::Win32::UI::WindowsAndMessaging::{PostThreadMessageW, WM_QUIT};
        if self.keys.is_empty() {
            return;
        }
        // The listener may still be registering.
        for _ in 0..200 {
            let thread = self.listener.load(Ordering::SeqCst);
            if thread != 0 {
                unsafe { PostThreadMessageW(thread, WM_QUIT, 0, 0) };
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
    fn act(&self, name: &str, event: &dyn Fn(&str)) {
        match name {
            "mark" => {
                push(&mut self.marks.lock().unwrap(), ticks());
                event("mark");
                self.play("mark");
            }
            "mute" => {
                let muted = !self.muted.fetch_xor(true, Ordering::Relaxed);
                event(if muted { "mic-muted" } else { "mic-on" });
                self.play(if muted { "mute" } else { "unmute" });
            }
            "short" => {
                // Before the signal, so the request is never the older one.
                let at = ticks();
                push(&mut self.wishes.lock().unwrap().asked, at);
                if !signal(&self.session, "save", true) {
                    self.wishes.lock().unwrap().asked.retain(|a| *a != at);
                    self.play("refused");
                }
            }
            "shot" => {
                if !signal(&self.session, "shot", true) {
                    self.play("refused");
                }
            }
            _ => {
                // The capture process answers with its own event.
                if !Signal::open(&self.session, "record").is_some_and(|s| s.set(!s.is_set())) {
                    self.play("refused");
                }
            }
        }
    }

    fn play(&self, name: &'static str) {
        use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_MEMORY, SND_NODEFAULT};
        if !self.chime {
            return;
        }
        self.sounds.fetch_add(1, Ordering::Relaxed);
        thread::spawn(move || {
            let data = tone(notes(name));
            // Plays to the end, so the sound outlives the call.
            let flags = SND_MEMORY | SND_NODEFAULT;
            unsafe { PlaySoundW(data.as_ptr().cast(), std::ptr::null_mut(), flags) };
        });
    }
    /// The words on screen for an event of the session.
    fn words(message: &str) -> Option<(&'static str, notice::Mark)> {
        use notice::Mark::*;
        Some(match message {
            "part-on" => ("Recording", Live),
            "part-off" | "part-timed" => ("Recording saved", Good),
            "shot" => ("Screenshot saved", Good),
            "mark" => ("Moment marked", Good),
            "mic-muted" => ("Microphone off", Bad),
            "mic-on" => ("Microphone on", Good),
            "save-failed" => ("Could not save the clip", Bad),
            "low-space" => ("Not enough space", Bad),
            "part-failed" => ("Could not save the recording", Bad),
            "part-lost" => ("Part of the recording is missing", Bad),
            "part-interrupted" => ("Recording interrupted", Bad),
            "elsewhere" => ("Clip folder missing, saved in Videos", Bad),
            "failed" => ("Capture has stopped", Bad),
            "mic-silent" => ("Your microphone is silent", Bad),
            "shot-failed" => ("Could not save the screenshot", Bad),
            m if m.starts_with("ready Vesper-") => ("Clip saved", Good),
            _ => return None,
        })
    }
    /// Follow the session's own events.
    pub fn hear(&self, message: &str) {
        if let (Some(notice), Some((text, mark))) = (&self.notice, Self::words(message)) {
            notice.show(text, mark);
        }
        if self.lead && message == "part-on" {
            signal(&self.session, "save", true);
        }
        match message {
            "request accepted" => self.play("saved"),
            "shot" => self.play("shot"),
            "part-on" => self.play("record-on"),
            "part-off" | "part-timed" => self.play("record-off"),
            "save-failed" | "low-space" | "part-failed" | "part-lost" | "part-interrupted"
            | "elsewhere" | "failed" | "shot-failed" => self.play("refused"),
            other if other.starts_with("request ") => self.play("refused"),
            _ => {}
        }
    }

    /// Capture turned down a request for a clip that would end at this frame.
    pub fn refuse(&self, slot: i64) {
        push(&mut self.wishes.lock().unwrap().refused, slot);
    }
    /// Frame numbers begin again with every capture process, and requests to
    /// the last one get no answer any more.
    pub fn restart(&self) {
        self.covered(-1);
        *self.wishes.lock().unwrap() = Wishes::default();
    }
    /// Whether the clip requested at `mark` was asked for with the short key.
    pub fn is_short(&self, last: i64, mark: i64, origin: i64, clock: i64, fps: i64) -> bool {
        let mut wishes = self.wishes.lock().unwrap();
        wishes.take(last, mark, origin, clock, fps)
    }
    /// The first frame of a clip to keep.
    pub fn shorten(&self, first: i64, last: i64, fps: i64, short: bool) -> i64 {
        // The last whole second that begins at least this long before the end.
        let back = |seconds: i64| (last + 1 - seconds * fps).max(0) / fps * fps;
        let mut from = first;
        if short {
            from = from.max(back(self.short_seconds));
        }
        if self.fresh {
            let covered = self.covered.load(Ordering::Relaxed);
            // Two presses in a row still give a clip that is worth keeping.
            from = from
                .max((covered + 1).div_euclid(fps) * fps)
                .min(back(LEAST));
        }
        from.max(first)
    }
    /// A clip up to this frame is safe on disk.
    pub fn covered(&self, last: i64) {
        self.covered.store(last, Ordering::Relaxed);
    }
    /// Keep what was pressed during a saved clip, and its webcam.
    pub fn keep_beside(
        &self,
        clip: &Path,
        first: i64,
        last: i64,
        origin: i64,
        clock: i64,
        fps: i64,
    ) {
        let Some(notes) = &self.notes else {
            return;
        };
        let when =
            |slot: i64| origin + (i128::from(slot) * i128::from(clock) / i128::from(fps)) as i64;
        if let Some(inputs) = &self.inputs {
            inputs.save(notes, clip, when(first), when(last + 1));
        }
        for videos in [&self.webcam, &self.light].into_iter().flatten() {
            videos.save(notes, clip, when(first), when(last + 1));
        }
    }
    /// Remember the game and the bookmarks of a saved file.
    pub fn note(&self, file: &str, first: i64, last: i64, origin: i64, clock: i64, fps: i64) {
        let Some(path) = &self.notes else {
            return;
        };
        let marks: Vec<f64> = self
            .marks
            .lock()
            .unwrap()
            .iter()
            .map(|at| ((i128::from(at - origin) * i128::from(fps)).div_euclid(clock.into())) as i64)
            .filter(|slot| (first..=last).contains(slot))
            .map(|slot| ((slot - first) as f64 / fps as f64 * 1000.).round() / 1000.)
            .collect();
        let when =
            |slot: i64| origin + (i128::from(slot) * i128::from(clock) / i128::from(fps)) as i64;
        let game = self.game_between(when(first), when(last + 1));
        write_note(path, file, &game, &marks);
    }
}
/// Add one line about a saved file. Notes are a convenience: the file is
/// already safe, so a failure here is not reported.
pub fn write_note(path: &Path, file: &str, game: &str, marks: &[f64]) {
    if game.is_empty() && marks.is_empty() {
        return;
    }
    let at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |t| t.as_secs());
    let mut line = serde_json::json!({"file": file, "at": at});
    if !game.is_empty() {
        line["game"] = game.into();
    }
    if !marks.is_empty() {
        line["marks"] = marks.into();
    }
    if fs::metadata(path).is_ok_and(|m| m.len() > NOTES_LIMIT) {
        return;
    }
    let _ = path.parent().map(fs::create_dir_all);
    if let Ok(mut out) = fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = out.write_all(format!("{line}\n").as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_known_unique_keys_are_used() {
        let keys = bindings("short=2167,mark=119,nope=120,mute=119,shot=9999,record=,shot=1");
        assert_eq!(keys, [("mark", 119)]);
        assert_eq!(bindings("short=2000,shot=1144").len(), 1);
    }
    #[test]
    fn a_short_clip_starts_on_a_whole_second() {
        let extras = Extras::new("none");
        assert_eq!(extras.shorten(0, 7205, 120, false), 0);
        assert_eq!(extras.shorten(0, 7205, 120, true), 5400);
        assert_eq!(extras.shorten(0, 500, 120, true), 0);
    }
    /// Frames of ten ticks each, from a start at tick 1000.
    fn short(extras: &Extras, mark: i64) -> bool {
        extras.is_short((mark - 1000 + 9) / 10, mark, 1000, 1000, 100)
    }
    fn press(extras: &Extras, at: i64) {
        extras.wishes.lock().unwrap().asked.push_back(at);
    }
    #[test]
    fn only_the_clip_of_the_short_key_is_short() {
        let extras = Extras::new("none");
        // A full clip and then a short one, before either of them is read.
        press(&extras, 1500);
        assert_eq!([1200, 1503].map(|mark| short(&extras, mark)), [false, true]);
        // The other way round, and then nothing is left over.
        press(&extras, 2000);
        assert_eq!(
            [2002, 2300, 2600].map(|mark| short(&extras, mark)),
            [true, false, false]
        );
        // Two short ones.
        press(&extras, 3000);
        press(&extras, 3100);
        assert_eq!([3001, 3101].map(|mark| short(&extras, mark)), [true, true]);
    }
    #[test]
    fn a_refused_request_only_ends_its_own_wish() {
        let extras = Extras::new("none");
        press(&extras, 1500);
        extras.refuse(51);
        assert!(!short(&extras, 1700));
        // Refused before the start, where every frame is -1.
        press(&extras, 990);
        extras.refuse(-1);
        assert!(!short(&extras, 1800));
        // A full one is refused while the short one is still being written.
        press(&extras, 2000);
        extras.refuse(130);
        assert!(short(&extras, 2005) && !short(&extras, 2500));
        // Both within one frame give a single clip, the first. Its refusal
        // can be heard before or after that clip.
        press(&extras, 3005);
        extras.refuse(201);
        assert!(!short(&extras, 3002) && !short(&extras, 3500));
        press(&extras, 4005);
        assert!(!short(&extras, 4002));
        extras.refuse(301);
        assert!(!short(&extras, 4500));
        press(&extras, 5000);
        extras.restart();
        assert!(!short(&extras, 5002));
        // Without a session there is no request.
        extras.act("short", &|_| {});
        assert!(extras.wishes.lock().unwrap().asked.is_empty());
    }
    #[test]
    fn clips_do_not_repeat_the_last_one_unless_they_get_too_short() {
        let mut extras = Extras::new("test");
        extras.covered(1199);
        assert_eq!(extras.shorten(0, 3599, 60, false), 0);
        extras.fresh = true;
        assert_eq!(extras.shorten(0, 3599, 60, false), 1200);
        extras.covered(3500);
        assert_eq!(extras.shorten(0, 3599, 60, false), 3300);
        // The replay may have started again since.
        assert_eq!(extras.shorten(3420, 3599, 60, false), 3420);
        // A new capture process counts from zero again.
        extras.covered(-1);
        assert_eq!(extras.shorten(0, 1799, 60, false), 0);
    }
    #[test]
    fn bookmarks_become_notes() {
        let path = std::env::temp_dir().join(format!("vesper-{}.jsonl", unique()));
        let mut extras = Extras::new("none");
        extras.notes = Some(path.clone());
        extras.note("a.mp4", 0, 119, 0, 1000, 120);
        assert!(!path.exists());
        extras.play_game_at(-50, tidy(" Été   Game "));
        extras.play_game_at(400, String::new());
        extras.play_game_at(950, "Other".into());
        extras.marks.lock().unwrap().extend([500, 5000]);
        extras.note("b.mp4", 0, 119, 0, 1000, 120);
        let line: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        fs::remove_file(path).unwrap();
        assert_eq!(line["game"], "Été Game");
        assert_eq!(line["marks"], serde_json::json!([0.5]));
        assert_eq!(extras.game_between(500, 900), "");
        assert_eq!(extras.game_between(300, 2000), "Other");
    }
    #[test]
    fn sounds_are_valid_and_quiet() {
        let data = tone(notes("saved"));
        assert_eq!(data.len(), 44 + 2 * (3360 + 7680));
        let peak = data[44..].as_chunks::<2>().0;
        let peak = peak.iter().map(|v| i16::from_le_bytes(*v).unsigned_abs());
        assert!((2000..6000).contains(&peak.max().unwrap()));
    }
}
