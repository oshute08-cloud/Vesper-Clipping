//! Going live. The capture supervisor sends the stream (lab/live_stream.py),
//! so it goes on while this window is closed to the tray. This side writes one
//! request file and reads one state file. Neither ever holds the stream key.
use super::*;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use windows_sys::Win32::Security::Credentials::*;

const SERVICES: [(&str, &str); 4] = [
    ("Twitch", "twitch"),
    ("YouTube", "youtube"),
    ("Kick", "kick"),
    ("Custom", "custom"),
];
const RATES: [(&str, u32); 3] = [("4.5 Mbps", 4500), ("6 Mbps", 6000), ("8 Mbps", 8000)];
/// Time to change your mind after pressing Go live.
const COUNTDOWN: Duration = Duration::from_secs(5);
const MONITOR: [usize; 2] = [480, 270];
const RED: Color32 = Color32::from_rgb(255, 92, 92);

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}
fn target(service: &str) -> Vec<u16> {
    wide(&format!("Vesper/live/{service}"))
}
/// Whether Windows holds a stream key. The key itself is never read back here.
fn has_key(service: &str) -> bool {
    let mut found = std::ptr::null_mut();
    unsafe {
        let ok = CredReadW(target(service).as_ptr(), CRED_TYPE_GENERIC, 0, &mut found) != 0;
        if ok {
            CredFree(found.cast());
        }
        ok
    }
}
fn save_key(service: &str, key: &str) -> bool {
    let mut name = target(service);
    let mut user = wide("Vesper stream key");
    let mut blob = key.as_bytes().to_vec();
    let mut entry: CREDENTIALW = unsafe { std::mem::zeroed() };
    entry.Type = CRED_TYPE_GENERIC;
    entry.TargetName = name.as_mut_ptr();
    entry.UserName = user.as_mut_ptr();
    entry.CredentialBlobSize = blob.len() as u32;
    entry.CredentialBlob = blob.as_mut_ptr();
    // For this user on this PC. It does not roam.
    entry.Persist = CRED_PERSIST_LOCAL_MACHINE;
    let ok = unsafe { CredWriteW(&entry, 0) != 0 };
    blob.fill(0);
    ok
}
fn forget_key(service: &str) -> bool {
    unsafe { CredDeleteW(target(service).as_ptr(), CRED_TYPE_GENERIC, 0) != 0 }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Setup {
    service: usize,
    /// Servers for Kick and Custom, which differ for each account.
    servers: [String; 2],
    kilobits: u32,
    #[serde(deserialize_with = "per_track")]
    sounds: [bool; TRACKS.len()],
}
impl Default for Setup {
    fn default() -> Self {
        Self {
            service: 0,
            servers: Default::default(),
            kilobits: 6000,
            // Friends in a voice chat did not agree to be on a stream, and
            // music can get one muted.
            sounds: [true, true, false, false],
        }
    }
}
impl Setup {
    fn server(&self) -> &str {
        self.service
            .checked_sub(2)
            .and_then(|i| self.servers.get(i))
            .map_or("", |s| s.trim())
    }
    fn ready(&self) -> bool {
        self.service < 2
            || self
                .server()
                .strip_prefix("rtmps://")
                .or_else(|| self.server().strip_prefix("rtmp://"))
                .is_some_and(|rest| !rest.is_empty() && !rest.contains(char::is_whitespace))
    }
}
#[derive(Clone, Default, Deserialize)]
#[serde(default)]
struct State {
    state: String,
    reason: String,
    since: u64,
    reconnects: u32,
    dropped: u64,
    repeated: u64,
    kilobits: u32,
    view: String,
    camera: String,
}
/// What the current broadcast was started with, and its switches.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Wish {
    on: bool,
    /// A new number starts a new broadcast. Others only change a running one.
    start: u64,
    service: String,
    server: String,
    kilobits: u32,
    routes: std::collections::BTreeMap<String, u32>,
    scene: serde_json::Value,
    hide: bool,
    quiet: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    file: Option<PathBuf>,
}

#[derive(Default)]
pub struct Air {
    setup: Setup,
    loaded: bool,
    key: String,
    saved: Option<bool>,
    counting: Option<Instant>,
    seen: Option<Instant>,
    wish: Wish,
    state: State,
    folder: PathBuf,
    read: Option<Instant>,
    /// A request was sent and the supervisor has not answered yet.
    asked: Option<Instant>,
    sure: Option<Instant>,
    note: String,
    monitor: Option<Monitor>,
    /// The camera of a broadcast that this window found already running.
    found: Option<String>,
}
/// What the page wants from the scene around it.
pub enum Ask {
    Nothing,
    /// Release the camera, then start with the scene.
    Start {
        rehearse: bool,
    },
}
fn epoch() -> Duration {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
}
fn clock(seconds: u64) -> String {
    format!(
        "{}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}
fn explain(reason: &str) -> &'static str {
    match reason {
        "key" => "Save a stream key first",
        "refused" => "The service refused this stream key",
        "certificate" => "The server could not prove its identity",
        "address" => "Check the server address",
        "encoder" => "The stream encoder stopped",
        "network" | "connect" => "Could not reach the server",
        _ => "The stream could not start",
    }
}

impl Air {
    fn load(&mut self) {
        if !std::mem::replace(&mut self.loaded, true) {
            self.setup = library::read::<Setup>(&library::settings().join("live-service.json"))
                .filter(|s| s.service < SERVICES.len() && (1000..=20000).contains(&s.kilobits))
                .unwrap_or_default();
        }
    }
    fn store(&mut self) {
        if library::store(&library::settings().join("live-service.json"), &self.setup).is_err() {
            self.note = "Stream settings apply to this session only".into();
        }
    }
    /// Whether a broadcast or rehearsal runs or is starting.
    pub fn on(&self) -> bool {
        self.asked.is_some()
            || (self.wish.on
                && matches!(
                    self.state.state.as_str(),
                    "connecting" | "live" | "reconnecting"
                ))
    }
    fn rehearsing(&self) -> bool {
        self.wish.file.is_some()
    }
    /// A few words for every page while something is on air.
    pub fn badge(&self) -> Option<String> {
        if !self.on() {
            return None;
        }
        if self.rehearsing() {
            return Some("REHEARSAL".into());
        }
        Some(match self.state.state.as_str() {
            "live" if self.wish.hide => "ON AIR · HIDDEN".into(),
            "live" => format!("ON AIR {}", self.time()),
            "reconnecting" => "RECONNECTING".into(),
            _ => "CONNECTING".into(),
        })
    }
    fn time(&self) -> String {
        match self.state.since {
            0 => clock(0),
            since => clock(epoch().as_secs().saturating_sub(since)),
        }
    }
    /// Follow the state file. Cheap enough for every page.
    pub fn tick(&mut self, ctx: &Context, folder: Option<PathBuf>) {
        let Some(folder) = folder else {
            if self.on() {
                self.note = "Capture ended, and the stream with it".into();
            }
            if self.wish.on {
                *self = Self {
                    setup: self.setup.clone(),
                    loaded: self.loaded,
                    note: std::mem::take(&mut self.note),
                    ..Self::default()
                };
            }
            return;
        };
        if self.folder != folder {
            // Also finds a broadcast that went on while the window was closed.
            self.wish = library::read(&folder.join("air.json")).unwrap_or_default();
            self.state = State::default();
            self.found = self.wish.scene["camera"]["device"]
                .as_str()
                .map(str::to_owned);
            self.folder = folder;
            self.read = None;
        }
        if !self.wish.on {
            return;
        }
        if self
            .read
            .is_none_or(|t| t.elapsed() > Duration::from_millis(300))
        {
            self.read = Some(Instant::now());
            #[derive(Default, Deserialize)]
            #[serde(default)]
            struct Found {
                start: u64,
                #[serde(flatten)]
                state: State,
            }
            if let Some(found) = library::read::<Found>(&self.folder.join("air.state"))
                .filter(|f| f.start == self.wish.start)
            {
                self.asked = None;
                self.state = found.state;
                match self.state.state.as_str() {
                    "failed" => {
                        self.note = explain(&self.state.reason).into();
                        self.wish.on = false;
                    }
                    "ended" => {
                        self.note = if self.rehearsing() {
                            "Rehearsal saved in Library".into()
                        } else {
                            "Stream ended".into()
                        };
                        self.wish.on = false;
                    }
                    _ => {}
                }
            }
            if self
                .asked
                .is_some_and(|t| t.elapsed() > Duration::from_secs(8))
            {
                self.asked = None;
                self.note = "Capture did not answer. Try again.".into();
                self.end();
            }
        }
        if !self.on() {
            self.monitor = None;
        }
        ctx.request_repaint_after(Duration::from_millis(500));
    }
    fn send(&mut self) -> bool {
        let temp = self.folder.join("air.json.new");
        let ok = serde_json::to_vec(&self.wish).is_ok_and(|data| {
            std::fs::write(&temp, data)
                .and_then(|_| std::fs::rename(&temp, self.folder.join("air.json")))
                .is_ok()
        });
        if !ok {
            self.note = "Could not reach the capture session".into();
        }
        ok
    }
    fn end(&mut self) {
        self.counting = None;
        self.asked = None;
        self.sure = None;
        self.wish.on = false;
        self.send();
        self.monitor = None;
    }
    pub fn start(&mut self, scene: serde_json::Value, clips: &Path, rehearse: bool) {
        let (_, service) = SERVICES[self.setup.service];
        let now = epoch();
        self.wish = Wish {
            on: true,
            start: now.as_millis() as u64,
            service: service.into(),
            server: self.setup.server().into(),
            kilobits: self.setup.kilobits,
            routes: TRACKS
                .iter()
                .zip(self.setup.sounds)
                .filter(|(_, on)| *on)
                .map(|(name, _)| {
                    (
                        (*name).into(),
                        if matches!(*name, "Discord" | "Media") {
                            60
                        } else {
                            100
                        },
                    )
                })
                .collect(),
            scene,
            hide: false,
            quiet: false,
            file: rehearse.then(|| clips.join(format!("Vesper rehearsal {}.mp4", now.as_secs()))),
        };
        self.state = State::default();
        self.note.clear();
        self.read = None;
        if self.send() {
            self.asked = Some(Instant::now());
        } else {
            self.wish.on = false;
        }
    }
    pub fn camera(&mut self) -> Option<String> {
        self.found.take()
    }
    /// Put a changed scene on air.
    pub fn take(&mut self, scene: serde_json::Value) {
        if self.on() {
            self.wish.scene = scene;
            self.send();
        }
    }
    /// The monitor, clock and switches while on air.
    fn control(&mut self, u: &mut Ui, x: f32) {
        let frame = rect(x, 154., 400., 225.);
        surface(u, frame.expand(4.), 14, Surface::Well);
        let monitor = self.monitor.get_or_insert_with(Monitor::default);
        if let Some(id) = monitor.update(u.ctx(), &self.folder) {
            let all = Rect::from_min_max(Pos2::ZERO, pos2(1., 1.));
            let picture = epaint::RectShape::filled(frame, 10, Color32::WHITE);
            u.painter().add(picture.with_texture(id, all));
        } else {
            let p = u.painter();
            let font = FontId::proportional(16.);
            p.text(
                frame.center(),
                Align2::CENTER_CENTER,
                "Starting…",
                font,
                MUTED,
            );
        }
        let live = self.state.state == "live";
        let color = if live && !self.rehearsing() {
            RED
        } else {
            MUTED
        };
        u.painter().circle_filled(pos2(x + 7., 408.), 6., color);
        let title = if self.rehearsing() {
            "Rehearsal · Not on the internet".into()
        } else {
            match self.state.state.as_str() {
                "live" => format!("On air   {}", self.time()),
                "reconnecting" => "Connection lost · Trying again".into(),
                _ => "Connecting…".into(),
            }
        };
        text(u, x + 24., 408., title, 20., WHITE);
        let s = &self.state;
        let mut facts = vec![];
        if !self.rehearsing() {
            facts.push(format!("{:.1} Mbps", s.kilobits as f32 / 1000.));
            facts.push(format!("{} dropped", s.dropped));
            if s.reconnects > 0 {
                facts.push(format!("{} reconnected", s.reconnects));
            }
        }
        if s.repeated > 60 {
            facts.push(format!("{} late", s.repeated));
        }
        if s.camera == "lost" {
            facts.push("Camera lost".into());
        }
        text(u, x, 442., facts.join("   ·   "), 16., MUTED);
        let view = match s.view.as_str() {
            "hidden" => "Viewers see “Be right back” and hear nothing.",
            "waiting" => "Game not in view. Viewers see “Be right back”.",
            _ => "This is what viewers see. Your clips stay clean.",
        };
        text(u, x, 468., view, 15., MUTED);
        let label = if self.wish.hide {
            "Show picture and sound"
        } else {
            "Hide picture and sound"
        };
        if button(u, rect(x, 492., 254., 46.), label, self.wish.hide) {
            self.wish.hide = !self.wish.hide;
            self.send();
        }
        let label = if self.wish.quiet {
            "Unmute"
        } else {
            "Mute sound"
        };
        if button(u, rect(x + 264., 492., 136., 46.), label, self.wish.quiet) {
            self.wish.quiet = !self.wish.quiet;
            self.send();
        }
        let sure = self
            .sure
            .is_some_and(|t| t.elapsed() < Duration::from_secs(4));
        let label = match (self.rehearsing(), sure) {
            (true, _) => "Stop rehearsal",
            (_, true) => "Press again to end the stream",
            _ => "End stream",
        };
        if button(u, rect(x, 550., 400., 50.), label, sure) {
            if sure || self.rehearsing() {
                self.end();
                self.note = "Stream ended".into();
            } else {
                self.sure = Some(Instant::now());
            }
        }
        u.ctx().request_repaint_after(Duration::from_millis(100));
    }
    /// The page was left during the countdown. Coming back must not go live.
    fn away(&mut self) -> bool {
        let gap = self.seen.replace(Instant::now());
        gap.is_none_or(|t| t.elapsed() > Duration::from_secs(1))
    }
    /// The Stream page of Live. `ready` says why it cannot start yet.
    pub fn show(&mut self, u: &mut Ui, x: f32, ready: Result<(), &str>, blocked: bool) -> Ask {
        self.load();
        if self.on() {
            self.control(u, x);
            return Ask::Nothing;
        }
        let before = self.setup.clone();
        let service = SERVICES[self.setup.service].1;
        for (i, (name, _)) in SERVICES.iter().enumerate() {
            let r = rect(x + i as f32 * 101.5, 158., 95., 38.);
            if button(u, r, *name, self.setup.service == i) {
                self.setup.service = i;
                self.saved = None;
                self.key.clear();
                self.note.clear();
            }
        }
        let field = |u: &mut Ui, r: Rect, value: &mut String, hint: &str, secret: bool| {
            surface(u, r, 20, Surface::Well);
            u.add_enabled_ui(!blocked, |u| {
                u.put(
                    r,
                    TextEdit::singleline(value)
                        .id_salt(("live-field", secret))
                        .password(secret)
                        .frame(false)
                        .char_limit(400)
                        .margin(Margin::symmetric(16, 10))
                        .hint_text(RichText::new(hint).color(MUTED))
                        .font(FontId::proportional(16.)),
                )
            })
            .inner
        };
        if let Some(i) = self.setup.service.checked_sub(2) {
            let r = rect(x, 208., 400., 40.);
            let hint = "Server, starting with rtmps://";
            field(u, r, &mut self.setup.servers[i], hint, false);
        } else {
            let line = "Encrypted connection to the nearest server";
            text(u, x, 228., line, 16., MUTED);
        }
        let saved = *self.saved.get_or_insert_with(|| has_key(service));
        if saved {
            text(u, x, 280., "Stream key saved in Windows", 17., WHITE);
            if button(u, rect(x + 290., 260., 110., 40.), "Forget", false) {
                forget_key(service);
                self.saved = None;
            }
        } else {
            let r = rect(x, 260., 280., 40.);
            let entry = field(u, r, &mut self.key, "Stream key", true);
            let enter = entry.lost_focus() && u.input(|i| i.key_pressed(Key::Enter));
            if button(u, rect(x + 290., 260., 110., 40.), "Save key", false) || enter {
                let key = self.key.trim();
                if key.is_empty() || key.chars().any(char::is_control) {
                    self.note = "Paste the key from your streaming service".into();
                } else if save_key(service, key) {
                    self.key.clear();
                    self.saved = None;
                    self.note.clear();
                } else {
                    self.note = "Windows could not store the key".into();
                }
            }
        }
        text(u, x, 331., "Quality", 17., MUTED);
        for (i, (name, rate)) in RATES.iter().enumerate() {
            let r = rect(x + 92. + i as f32 * 104.5, 313., 99., 36.);
            if button(u, r, *name, self.setup.kilobits == *rate) {
                self.setup.kilobits = *rate;
            }
        }
        text(u, x, 377., "Sound", 17., MUTED);
        for (i, name) in TRACKS.iter().enumerate() {
            let r = rect(x + 76. + i as f32 * 82., 359., 78., 36.);
            if button(u, r, *name, self.setup.sounds[i]) {
                self.setup.sounds[i] = !self.setup.sounds[i];
            }
        }
        let line = "1080p 60. Only sounds that Capture records can go live.";
        text(u, x, 416., line, 15., MUTED);
        if self.setup != before {
            self.store();
        }
        let mut ask = Ask::Nothing;
        if self.away() || ready.is_err() {
            self.counting = None;
        }
        let left = self.counting.map(|t| COUNTDOWN.saturating_sub(t.elapsed()));
        if let Some(left) = left {
            let line = format!("Going live in {}", left.as_secs_f32().ceil());
            text(u, x, 470., line, 26., WHITE);
            u.ctx().request_repaint_after(Duration::from_millis(50));
            if button(u, rect(x, 500., 400., 54.), "Cancel", true) {
                self.counting = None;
            } else if left.is_zero() {
                self.counting = None;
                ask = Ask::Start { rehearse: false };
            }
            return ask;
        }
        let problem = match ready {
            Err(problem) => problem,
            Ok(()) if !self.setup.ready() => "Enter the server of your account",
            Ok(()) if !saved => "Save a stream key to go live",
            _ => "",
        };
        let line = if self.note.is_empty() {
            problem
        } else {
            &self.note
        };
        text(u, x, 452., recorder::short(line, 46), 16., MUTED);
        u.add_enabled_ui(ready.is_ok(), |u| {
            if button(
                u,
                rect(x, 476., 400., 46.),
                "Rehearse to a file · 20 s",
                false,
            ) {
                ask = Ask::Start { rehearse: true };
            }
        });
        u.add_enabled_ui(problem.is_empty(), |u| {
            if button(u, rect(x, 534., 400., 54.), "Go live", true) {
                self.note.clear();
                self.counting = Some(Instant::now());
            }
        });
        ask
    }
    /// An example for review images. Never contacts anything.
    pub fn pose(&mut self, on: bool) {
        self.loaded = true;
        self.saved = Some(true);
        self.setup = Setup::default();
        self.wish.on = on;
        self.state = State {
            state: "live".into(),
            since: epoch().as_secs() - 754,
            kilobits: 6012,
            view: "game".into(),
            ..State::default()
        };
    }
}

/// The small copy of the program that stream.exe shares.
#[derive(Default)]
struct Monitor {
    data: Option<View>,
    count: u64,
    texture: Option<TextureHandle>,
    tried: Option<Instant>,
}
struct View(windows_sys::Win32::System::Memory::MEMORY_MAPPED_VIEW_ADDRESS);
impl Drop for View {
    fn drop(&mut self) {
        unsafe { windows_sys::Win32::System::Memory::UnmapViewOfFile(self.0) };
    }
}
impl Monitor {
    fn open(folder: &Path) -> Option<View> {
        use windows_sys::Win32::{Foundation::CloseHandle, System::Memory::*};
        let name = folder.file_name()?.to_str()?;
        let name = wide(&format!("Local\\Vesper-{name}-air-program"));
        unsafe {
            let file = OpenFileMappingW(FILE_MAP_READ, 0, name.as_ptr());
            if file.is_null() {
                return None;
            }
            let size = 16 + MONITOR[0] * MONITOR[1] * 4;
            let view = MapViewOfFile(file, FILE_MAP_READ, 0, 0, size);
            CloseHandle(file);
            (!view.Value.is_null()).then_some(View(view))
        }
    }
    fn update(&mut self, ctx: &Context, folder: &Path) -> Option<TextureId> {
        if self.data.is_none()
            && self
                .tried
                .is_none_or(|t| t.elapsed() > Duration::from_millis(500))
        {
            self.tried = Some(Instant::now());
            self.data = Self::open(folder);
        }
        if let Some(View(view)) = &self.data {
            let base = view.Value.cast::<u8>();
            let count = || unsafe { base.cast::<u64>().read_volatile() };
            let now = count();
            if now != self.count && now % 2 == 0 {
                let size = MONITOR[0] * MONITOR[1] * 4;
                let bytes = unsafe { std::slice::from_raw_parts(base.add(16), size) };
                let pixels = bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|p| Color32::from_rgb(p[2], p[1], p[0]))
                    .collect();
                // Another picture may have arrived halfway through the copy.
                if count() == now {
                    self.count = now;
                    let image = ColorImage {
                        size: MONITOR,
                        pixels,
                    };
                    if let Some(t) = &mut self.texture {
                        t.set(image, TextureOptions::LINEAR);
                    } else {
                        self.texture =
                            Some(ctx.load_texture("on-air", image, TextureOptions::LINEAR));
                    }
                }
            }
        }
        self.texture.as_ref().map(|t| t.id())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn servers_are_checked_before_going_live() {
        let mut s = Setup::default();
        assert!(s.ready());
        s.service = 3;
        assert!(!s.ready());
        for (server, good) in [
            ("rtmps://live.example.com/app", true),
            (" rtmp://127.0.0.1:1935/live ", true),
            ("https://example.com", false),
            ("rtmps://", false),
            ("rtmps://a b", false),
        ] {
            s.servers[1] = server.into();
            assert_eq!(s.ready(), good, "{server}");
        }
    }
    #[test]
    fn a_broadcast_is_followed_and_ends_with_its_session() {
        let dir = std::env::temp_dir().join(format!("vesper-air-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ctx = Context::default();
        let mut air = Air {
            loaded: true,
            ..Air::default()
        };
        air.tick(&ctx, Some(dir.clone()));
        air.start(
            serde_json::json!({"game": true, "camera": {"device": "cam"}}),
            &dir,
            false,
        );
        assert!(air.on() && air.badge().unwrap() == "CONNECTING");
        let sent = std::fs::read_to_string(dir.join("air.json")).unwrap();
        assert!(sent.contains("\"twitch\"") && !sent.contains("\"file\""));
        assert!(!sent.contains("Discord"));
        let say = |air: &mut Air, state: &str, start: u64| {
            let line = serde_json::json!({"start": start, "state": state, "reason": "refused",
                "since": epoch().as_secs() - 61, "detail": "x"});
            std::fs::write(dir.join("air.state"), line.to_string()).unwrap();
            air.read = None;
            air.tick(&ctx, Some(dir.clone()));
        };
        let start = air.wish.start;
        // The end of an older stream says nothing about this one.
        say(&mut air, "ended", start - 1);
        assert!(air.on());
        say(&mut air, "live", start);
        assert!(air.badge().unwrap().starts_with("ON AIR 0:01:0"));
        // A window opened again finds the same broadcast.
        let mut again = Air::default();
        again.tick(&ctx, Some(dir.clone()));
        assert!(again.on());
        assert_eq!(again.camera().as_deref(), Some("cam"));
        assert!(again.camera().is_none());
        say(&mut air, "failed", start);
        assert!(!air.on() && air.note.contains("refused"));
        again.tick(&ctx, None);
        assert!(!again.on() && again.badge().is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn leaving_the_page_ends_the_countdown() {
        let mut air = Air::default();
        assert!(air.away());
        assert!(!air.away());
        air.seen = Instant::now().checked_sub(Duration::from_secs(3));
        assert!(air.away() && !air.away());
    }
    #[test]
    fn keys_go_to_windows_and_back_out() {
        let service = format!("test-{}", std::process::id());
        assert!(!has_key(&service));
        assert!(save_key(&service, "not a real key"));
        assert!(has_key(&service));
        assert!(forget_key(&service) && !has_key(&service));
    }
}
