use super::*;
use std::{
    fs, io,
    os::windows::process::CommandExt,
    path::PathBuf,
    process::{Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, FILETIME, HWND, LPARAM},
    System::Threading::*,
    UI::WindowsAndMessaging::*,
};

const SCAN: Duration = Duration::from_secs(2);

// Interpolate between existing readings. No extra audio polls or idle repaints.
fn smooth_meter(ui: &Ui, id: Id, target: f32, animate: bool) -> f32 {
    let now = ui.input(|i| i.time);
    let (from, last, start, shown) = ui
        .ctx()
        .data(|d| d.get_temp::<(f32, f32, f64, f32)>(id))
        .unwrap_or((target, target, now, target));
    let (from, start) = if target != last {
        (shown, now)
    } else {
        (from, start)
    };
    let duration = if target > from { 0.095 } else { 0.19 };
    let t = ((now - start) / duration).clamp(0., 1.) as f32;
    let value = if animate && from != target && t < 1. {
        ui.ctx().request_repaint_after(Duration::from_millis(16));
        target + (from - target) * (1. - t).powi(2)
    } else {
        target
    };
    ui.ctx().data_mut(|d| {
        d.insert_temp(
            id,
            (if animate { from } else { target }, target, start, value),
        )
    });
    value
}

#[derive(Clone, PartialEq)]
struct Window {
    handle: usize,
    pid: u32,
    born: u64,
    label: String,
    title: String,
    minimized: bool,
}
pub(super) struct Found {
    window: Window,
    pub path: String,
}
impl Found {
    /// What the window calls itself.
    pub fn title(&self) -> &str {
        &self.window.title
    }
    pub fn handle(&self) -> usize {
        self.window.handle
    }
    pub fn minimized(&self) -> bool {
        self.window.minimized
    }
    /// Window, process and the moment the process started.
    pub fn identity(&self) -> (usize, u32, u64) {
        (self.window.handle, self.window.pid, self.window.born)
    }
    pub fn exe(&self) -> &str {
        self.path.rsplit('\\').next().unwrap_or_default()
    }
}

/// Exclusive fullscreen games minimise when they lose focus. Only automatic
/// capture can do anything useful with a minimised window.
pub(super) fn inspect_window(hwnd: HWND, hidden: bool) -> Option<Found> {
    unsafe {
        let mut pid = 0;
        if IsWindowVisible(hwnd) == 0
            || (!hidden && IsIconic(hwnd) != 0)
            || hwnd == GetShellWindow()
            || GetWindowThreadProcessId(hwnd, &mut pid) == 0
            || pid == std::process::id()
        {
            return None;
        }
        let mut title = [0u16; 256];
        let len = GetWindowTextW(hwnd, title.as_mut_ptr(), 256);
        if len <= 0 {
            return None;
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let mut times: [FILETIME; 4] = std::mem::zeroed();
        let mut path = [0u16; 1024];
        let mut size = 1024;
        let ok = GetProcessTimes(
            process,
            &mut times[0],
            &mut times[1],
            &mut times[2],
            &mut times[3],
        ) != 0
            && QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut size) != 0;
        CloseHandle(process);
        if !ok {
            return None;
        }
        let path = String::from_utf16_lossy(&path[..size as usize]);
        let exe = path.rsplit('\\').next()?;
        if [
            "explorer.exe",
            "vesper.exe",
            "shellexperiencehost.exe",
            "startmenuexperiencehost.exe",
        ]
        .iter()
        .any(|x| exe.eq_ignore_ascii_case(x))
        {
            return None;
        }
        let born = (u64::from(times[0].dwHighDateTime) << 32) | u64::from(times[0].dwLowDateTime);
        let title = String::from_utf16_lossy(&title[..len as usize]);
        let label = format!(
            "{}  ·  {}  ·  {}",
            pid,
            exe,
            title.replace(['\n', '\r'], " ")
        );
        Some(Found {
            window: Window {
                handle: hwnd as usize,
                pid,
                born,
                label,
                title: title.replace(['\n', '\r'], " "),
                minimized: IsIconic(hwnd) != 0,
            },
            path,
        })
    }
}

pub(super) fn windows(hidden: bool) -> Vec<Found> {
    unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> i32 {
        unsafe {
            let (hidden, list) = &mut *(data as *mut (bool, Vec<Found>));
            list.extend(inspect_window(hwnd, *hidden));
        }
        1
    }
    let mut result: (bool, Vec<Found>) = (hidden, vec![]);
    unsafe {
        EnumWindows(Some(visit), (&raw mut result) as LPARAM);
    }
    result.1
}

/// The folder with the helpers: the program's own, or the source folder of a
/// development build.
pub(super) fn root() -> PathBuf {
    static ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    ROOT.get_or_init(|| {
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap();
        std::env::current_exe()
            .ok()
            .and_then(|exe| Some(exe.parent()?.to_owned()))
            .filter(|dir| dir.join(".tools/ffmpeg.exe").is_file())
            .unwrap_or_else(|| source.to_owned())
    })
    .clone()
}
fn nonce() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Routes(#[serde(deserialize_with = "per_track")] [bool; TRACKS.len()]);
impl Routes {
    fn file() -> PathBuf {
        library::settings().join("sounds.json")
    }
}
impl Default for Routes {
    fn default() -> Self {
        Self([true, true, true, false])
    }
}

#[derive(Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct Profile {
    pub fps: u16,
    pub mbps: u16,
    pub seconds: u16,
    preview: bool,
    /// Lines of the picture. A smaller screen gives fewer.
    #[serde(default = "usual")]
    pub lines: u16,
}
fn usual() -> u16 {
    1080
}
/// Megabits a second that a picture of this many lines should have.
pub(super) fn suited(lines: u16) -> u16 {
    match lines {
        ..=720 => 25,
        721..=1080 => 40,
        1081..=1440 => 60,
        _ => 120,
    }
}
/// The most that a replay may hold, in megabits.
const MOST: u32 = 7200;
pub(super) const BITRATES: [u16; 5] = [25, 40, 60, 90, 120];
impl Default for Profile {
    fn default() -> Self {
        Self {
            fps: 120,
            mbps: 40,
            seconds: 60,
            preview: true,
            lines: 1080,
        }
    }
}
impl Profile {
    fn path() -> PathBuf {
        library::settings().join("recording.json")
    }
    pub fn load() -> Self {
        library::read(&Self::path())
            .filter(Self::valid)
            .unwrap_or_default()
    }
    pub fn valid(&self) -> bool {
        RATES.contains(&self.fps)
            && BITRATES.contains(&self.mbps)
            && [15, 30, 60, 120].contains(&self.seconds)
            && edit::LINES.contains(&self.lines.into())
            && self.megabits() <= MOST
            && (self.lines < 2160 || self.fps <= 120)
    }
    fn megabits(&self) -> u32 {
        u32::from(self.seconds) * u32::from(self.mbps)
    }
    /// Megabytes of memory for the replay, at most.
    pub fn memory(&self) -> u32 {
        self.megabits() / 8
    }
    /// Keep a replay that fits, by making it shorter. No encoder makes 240
    /// pictures a second in 4K.
    pub fn fitted(mut self) -> Self {
        if self.lines >= 2160 {
            self.fps = self.fps.min(120);
        }
        while self.megabits() > MOST {
            self.seconds /= 2;
        }
        self
    }
    pub fn name(&self) -> String {
        match self.lines {
            2160 => "4K".into(),
            lines => format!("{lines}p"),
        }
    }
}
fn next(options: &[u16], value: u16) -> u16 {
    options
        .iter()
        .copied()
        .find(|v| *v > value)
        .unwrap_or(options[0])
}
#[derive(Default, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) enum Priority {
    #[default]
    Auto,
    Game,
    Standard,
}
impl Priority {
    fn file() -> PathBuf {
        library::settings().join("capture-priority.json")
    }
    pub fn load() -> Self {
        library::read(&Self::file()).unwrap_or_default()
    }
    fn next(self) -> Self {
        match self {
            Self::Auto => Self::Game,
            Self::Game => Self::Standard,
            Self::Standard => Self::Auto,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Game => "Game first",
            Self::Standard => "Standard",
        }
    }
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct Recorder {
    pub profile: Profile,
    pub priority: Priority,
    pub automation: detect::Automation,
    /// The person chose this window, so detection leaves it alone.
    picked: bool,
    /// The running session shows the desktop because the game lost focus.
    desktop: bool,
    /// This session was started with automatic switching.
    follows: bool,
    #[serde(skip)]
    scanned: Option<Instant>,
    #[serde(skip)]
    known: detect::Known,
    /// When the window in front was checked, and whether it is a game.
    #[serde(skip)]
    front: Option<(Instant, bool)>,
    game_first: bool,
    #[serde(skip)]
    preview: Option<preview::Preview>,
    #[serde(skip)]
    pub preview_full: bool,
    #[serde(skip)]
    was_full: bool,
    #[serde(skip)]
    moved: Option<Instant>,
    #[serde(skip)]
    covered: bool,
    routes: Routes,
    pub mix: mixer::Mix,
    #[serde(default)]
    pub advanced: advanced::Advanced,
    pub layouts: framing::Layouts,
    #[serde(skip)]
    pub framing_draft: Option<framing::Layouts>,
    #[serde(skip)]
    pub mixer: mixer::Editor,
    #[serde(skip)]
    levels: [i16; TRACKS.len()],
    pub hotkey: hotkey::Hotkey,
    #[serde(default)]
    pub extras: extras::Extras,
    #[serde(skip)]
    muted: bool,
    #[serde(skip)]
    pub editor: hotkey::Editor,
    identity: Option<(usize, u32, u64)>,
    pub open: bool,
    pub active: bool,
    pub armed: bool,
    pub recording: bool,
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub limit_minutes: u16,
    #[serde(skip)]
    recording_request: Option<(Instant, bool)>,
    /// The session only records to disk. No replay history is kept.
    #[serde(default)]
    pub replay_off: bool,
    #[serde(skip)]
    replay_request: Option<(Instant, bool)>,
    pub status: String,
    #[serde(skip)]
    pub controls: bool,
    #[serde(skip)]
    feedback: Option<(Instant, String)>,
    #[serde(skip)]
    pub play: Option<PathBuf>,
    #[serde(skip)]
    pub destination: Option<PathBuf>,
    output: Option<PathBuf>,
    id: u128,
    worker: u32,
    #[serde(default)]
    preview_pid: u32,
    saved: usize,
    latest: String,
    #[serde(skip)]
    targets: Vec<Window>,
    #[serde(skip)]
    chosen: Option<Window>,
    #[serde(skip)]
    page: usize,
    #[serde(skip)]
    last_read: Option<Instant>,
    #[serde(skip)]
    watch: Option<news::Watch>,
    /// The game gives no pictures. The desktop is recorded instead.
    #[serde(skip)]
    silent: bool,
    /// The picture of the running session.
    canvas: (u32, u32),
}

/// Show a folder in Explorer.
pub fn open_folder(folder: &std::path::Path) -> Result<(), isize> {
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
    let result = unsafe {
        windows_sys::Win32::UI::Shell::ShellExecuteW(
            std::ptr::null_mut(),
            windows_sys::w!("open"),
            wide.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    } as isize;
    if result > 32 { Ok(()) } else { Err(result) }
}

impl Recorder {
    /// Take a changed profile from Settings.
    pub fn adopt(&mut self, profile: Profile) {
        let old = std::mem::replace(&mut self.profile, profile);
        if !cfg!(test) {
            self.persist(old);
        }
    }
    pub fn prefer(&mut self, priority: Priority) {
        self.priority = priority;
        if !cfg!(test) && library::store(&Priority::file(), &priority).is_err() {
            self.feedback = Some((Instant::now(), "Could not save capture priority".into()));
        }
    }
    pub fn automate(&mut self, automation: detect::Automation) {
        self.automation = automation;
        // Turning detection on hands the choice back to Vesper.
        self.picked &= !automation.detect;
        self.scanned = None;
        if !cfg!(test) && !automation.store() {
            self.feedback = Some((Instant::now(), "Could not save capture preferences".into()));
        }
    }
    /// The process that runs the capture, or 0.
    pub fn process(&self) -> u32 {
        if self.active { self.worker } else { 0 }
    }
    pub fn route(&self, i: usize) -> bool {
        self.routes.0[i]
    }
    pub fn set_route(&mut self, i: usize, on: bool) {
        self.routes.0[i] = on;
        if !cfg!(test) && library::store(&Routes::file(), &self.routes).is_err() {
            self.feedback = Some((Instant::now(), "Could not save audio preferences".into()));
        }
    }
    pub fn load_sounds(&mut self) {
        self.routes = library::read(&Routes::file()).unwrap_or_default();
    }
    pub fn audio_label(&self) -> String {
        let names: Vec<_> = TRACKS
            .iter()
            .enumerate()
            .filter_map(|(i, name)| self.routes.0[i].then_some(*name))
            .collect();
        if names.is_empty() {
            "Video only".into()
        } else {
            names.join(" + ")
        }
    }
    pub fn audio_panel(&mut self, ui: &mut Ui, area: Rect) {
        let count = TRACKS.len() as f32;
        let width = (area.width() - 8. * (count - 1.)) / count;
        for (i, name) in TRACKS.iter().enumerate() {
            let x = area.left() + (width + 8.) * i as f32;
            let enabled = self.routes.0[i];
            let level = self.levels[i];
            if self.active {
                let state = if !enabled {
                    "Off"
                } else if level == -3 {
                    "Reconnecting"
                } else if level == -1 {
                    "Unavailable"
                } else if level < 0 {
                    "Connecting"
                } else {
                    "On"
                };
                text(
                    ui,
                    x,
                    area.top() + 16.,
                    format!("{name}   ·   {state}"),
                    18.,
                    if enabled && level == -1 {
                        Color32::LIGHT_RED
                    } else {
                        WHITE
                    },
                );
                let target = if enabled && level >= 0 {
                    (level as f32 / 100.).sqrt()
                } else {
                    0.
                };
                let track = rect(x, area.top() + 39., width - 6., 14.);
                let animate = enabled
                    && level >= 0
                    && !self.covered
                    && !self.preview_full
                    && !optics::Frame::get(ui.ctx()).light
                    && ui.style().animation_time > 0.
                    // Beside a game it only shows where the sound is.
                    && ui.input(|i| i.focused)
                    && ui.is_rect_visible(track);
                let amount = smooth_meter(ui, ui.id().with(("audio-level", i)), target, animate);
                glass::meter(ui, track, amount);
            } else if button(
                ui,
                rect(x, area.top(), width, 39.),
                format!("{name}  {}", if enabled { "On" } else { "Off" }),
                enabled,
            ) {
                self.set_route(i, !enabled);
            }
        }
    }
    pub fn live_source(&self, owner: usize) -> Option<(usize, usize, u128, u32)> {
        let source = self.chosen.as_ref()?.handle;
        (self.active && self.armed && self.preview_pid != 0 && owner != 0).then_some((
            owner,
            source,
            self.id,
            self.preview_pid,
        ))
    }
    /// Whether heavy work should wait: capture is on, or a game is in front.
    pub fn playing(&mut self) -> bool {
        if self.active {
            return true;
        }
        if self
            .front
            .is_none_or(|(at, _)| at.elapsed() > Duration::from_secs(2))
        {
            let front =
                unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
            let game = inspect_window(front, false)
                .is_some_and(|found| self.known.best(vec![found], None).is_some());
            self.front = Some((Instant::now(), game));
        }
        self.front.is_some_and(|(_, game)| game)
    }
    /// The running session's folder, where a stream is asked for.
    pub fn session(&self) -> Option<PathBuf> {
        (self.active && self.id != 0).then(|| self.folder())
    }
    /// What is being recorded now, in a few words for the top of the window.
    pub fn showing(&self) -> String {
        if self.on_desktop() || self.desktop {
            return "DESKTOP".into();
        }
        // Some titles go on about the graphics interface.
        let name = self.title().split(['(', '[']).next().unwrap_or_default();
        short(name.trim(), 24).to_uppercase()
    }
    /// No game is open or selected, and the desktop is recorded instead.
    pub fn on_desktop(&self) -> bool {
        self.identity.is_none()
            && if self.active {
                self.follows
            } else {
                self.automation.follow
            }
    }
    pub fn title(&self) -> &str {
        self.chosen.as_ref().map_or("", |w| w.title.trim())
    }
    pub fn latest_path(&self) -> Option<PathBuf> {
        (self.saved > 0 && valid_clip(&self.latest)).then(|| self.clip_folder().join(&self.latest))
    }
    /// Where this session saves its clips.
    pub fn clips(&self) -> PathBuf {
        self.clip_folder()
    }
    fn clip_folder(&self) -> PathBuf {
        self.output.clone().unwrap_or_else(|| self.folder())
    }
    fn folder(&self) -> PathBuf {
        root().join("runs").join(format!("window-{}", self.id))
    }
    pub fn refresh(&mut self) {
        self.targets = windows(self.automation.follow)
            .into_iter()
            .map(|f| f.window)
            .collect();
        self.page = 0;
    }
    /// Select a running game unless the person already picked a window.
    fn detect(&mut self) {
        self.scanned = Some(Instant::now());
        if self.active || self.open || !self.automation.detect {
            return;
        }
        if self.identity.is_none() {
            self.picked = false;
        }
        if self.picked {
            return;
        }
        let held = self.identity.map(|(hwnd, _, _)| hwnd);
        let Some(game) = self.known.best(windows(self.automation.follow), held) else {
            return;
        };
        let w = game.window;
        let identity = Some((w.handle, w.pid, w.born));
        if self.identity != identity {
            self.identity = identity;
            self.status = "Game detected · Ready to start".into();
        }
        self.chosen = Some(w);
    }
    fn pick(&mut self, w: Window) {
        if let Some(found) = inspect_window(w.handle as HWND, true)
            && !self.known.remember(&found.path)
        {
            self.feedback = Some((Instant::now(), "Could not remember this game".into()));
        }
        self.identity = Some((w.handle, w.pid, w.born));
        self.chosen = Some(w);
        self.picked = true;
        self.open = false;
        self.status = "Window selected".into();
    }
    /// What the preview shows: the selected window, or the recorded desktop,
    /// which has no window of its own.
    fn source(&self) -> Option<usize> {
        match &self.chosen {
            Some(w) => Some(w.handle),
            None => (self.active && self.armed && self.follows && self.preview_pid != 0)
                .then_some(preview::DESKTOP),
        }
    }
    /// A window is selected and nothing is being edited or captured.
    pub fn ready(&self) -> bool {
        !self.active
            && !self.open
            && (self.chosen.is_some() || self.automation.follow)
            && self.profile.valid()
    }
    pub fn begin(&mut self, record_only: bool) {
        if let Err(error) = self.start(record_only) {
            self.status = if error.kind() == io::ErrorKind::Other {
                error.to_string()
            } else {
                "Cannot start. Check capture tools.".into()
            };
        }
    }
    fn start(&mut self, record_only: bool) -> io::Result<()> {
        if self.active {
            return Err(io::Error::other("Already running"));
        }
        if !self.profile.valid() {
            return Err(io::Error::other("Invalid replay profile"));
        }
        // Without a game the session starts on the desktop and waits for one.
        let found = match &self.chosen {
            Some(target) => Some(
                inspect_window(target.handle as HWND, self.automation.follow)
                    .filter(|f| f.window.pid == target.pid && f.window.born == target.born)
                    .ok_or_else(|| io::Error::other("Window changed"))?,
            ),
            None if self.automation.follow => None,
            None => return Err(io::Error::other("Select a window")),
        };
        let exe = found.as_ref().map_or("", |f| f.exe());
        let target = found
            .as_ref()
            .map(|f| (f.window.handle, f.window.pid, f.window.born));
        let (handle, pid, born) = target.unwrap_or_default();
        self.game_first = match self.priority {
            Priority::Game => true,
            Priority::Standard => false,
            Priority::Auto => detect::lighter(exe),
        };
        let base = root();
        let id = nonce();
        let name = format!("window-{id}");
        let mut command = Command::new(std::env::current_exe()?);
        self.mix.configure(&mut command);
        self.advanced.configure(&mut command);
        self.extras.configure(&mut command, self.hotkey, exe);
        self.muted = false;
        command.env("VESPER_GAME_FIRST", if self.game_first { "1" } else { "0" });
        command.env(
            "VESPER_AUTO_SWITCH",
            if self.automation.follow { "1" } else { "0" },
        );
        command.env("VESPER_LINES", self.profile.lines.to_string());
        command.env("VESPER_SCREEN", self.automation.screen.to_string());
        let detect = self.automation.follow && self.automation.detect;
        command.env("VESPER_DETECT", if detect { "1" } else { "0" });
        command.env(
            "VESPER_PRIORITY",
            match self.priority {
                Priority::Auto => "auto",
                Priority::Game => "game",
                Priority::Standard => "standard",
            },
        );
        command.env("VESPER_FRAMING", self.layouts.current().profile());
        command.env(
            "VESPER_START",
            if record_only { "record" } else { "replay" },
        );
        command.env("VESPER_LIMIT", self.limit_minutes.to_string());
        command.env_remove("VESPER_CLIP_DIR");
        if let Some(dir) = &self.destination {
            super::library::check_folder(dir)
                .map_err(|_| io::Error::other("Check the folder in Library."))?;
            command.env("VESPER_CLIP_DIR", dir);
        }
        fs::create_dir_all(base.join("runs"))?;
        let session_dir = base.join("runs").join(&name);
        fs::create_dir(&session_dir)?;
        let has_logo = self.layouts.logo().prepare(&session_dir)?;
        command.env("VESPER_CLIP_IMAGE", if has_logo { "1" } else { "0" });
        let mut child = command
            .env(
                "VESPER_PROFILE",
                format!(
                    "{},{},{}",
                    self.profile.fps, self.profile.mbps, self.profile.seconds
                ),
            )
            .env("VESPER_AUDIO", self.audio_label().replace(" + ", ","))
            .env("VESPER_CLIP_KEY", self.hotkey.0.to_string())
            .current_dir(&base)
            .creation_flags(DETACHED_PROCESS)
            .args([
                "--work",
                "session",
                &name,
                &handle.to_string(),
                &pid.to_string(),
                &born.to_string(),
                "--owner",
                &std::env::var("VESPER_TRAY_PID")
                    .unwrap_or_else(|_| std::process::id().to_string()),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .inspect_err(|_| {
                if has_logo {
                    let _ = fs::remove_file(session_dir.join("overlay.rgba"));
                }
            })?;
        self.identity = target;
        self.output = self.destination.clone();
        self.worker = child.id();
        self.preview_pid = 0;
        self.follows = self.automation.follow;
        self.desktop = false;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        self.id = id;
        self.mixer.open = false;
        self.recording = false;
        self.paused = false;
        self.recording_request = None;
        self.replay_request = None;
        self.replay_off = record_only;
        self.status = if record_only {
            "Starting recording…"
        } else {
            "Starting replay…"
        }
        .into();
        self.active = true;
        self.levels = [-2; TRACKS.len()];
        self.armed = false;
        self.saved = 0;
        self.latest.clear();
        self.targets.clear();
        Ok(())
    }
    pub fn set_recording(&mut self, on: bool) {
        if on && (!self.active || !self.armed || self.recording) {
            return;
        }
        if on && !self.prepare_timer() {
            self.feedback = Some((
                Instant::now(),
                "Could not set stop timer · Recording cancelled".into(),
            ));
            return;
        }
        if self.file_signal("record", on) {
            self.recording_request = Some((Instant::now(), on));
        }
    }
    /// Replay and recording switch separately. The worker ends the session
    /// once both are off, so replay can only stop here during a recording.
    pub fn set_replay(&mut self, on: bool) {
        if on != self.replay_off || (!on && !self.recording) {
            return;
        }
        if self.file_signal("replay", on) {
            self.replay_request = Some((Instant::now(), on));
        }
    }
    /// Clips can be saved now.
    pub fn buffering(&self) -> bool {
        self.armed && !self.replay_off
    }
    fn stop_file_label(&self) -> &'static str {
        if self.replay_off {
            "Stop recording · End session"
        } else {
            "Stop recording · Keep replay"
        }
    }
    // The worker owns the timer so closing the UI to tray cannot lose a deadline.
    fn prepare_timer(&self) -> bool {
        let name: Vec<u16> = format!("Local\\Vesper-window-{}-timer\0", self.id)
            .encode_utf16()
            .collect();
        unsafe {
            let timer = OpenWaitableTimerW(
                TIMER_MODIFY_STATE | SYNCHRONIZATION_SYNCHRONIZE,
                0,
                name.as_ptr(),
            );
            if timer.is_null() {
                return false;
            }
            let ok = if self.limit_minutes == 0 {
                // Cancellation alone leaves an already-signalled timer set.
                let cancelled = CancelWaitableTimer(timer) != 0;
                WaitForSingleObject(timer, 0);
                cancelled
            } else {
                let due = -i64::from(self.limit_minutes) * 60 * 10_000_000;
                SetWaitableTimer(timer, &due, 0, None, std::ptr::null(), 0) != 0
            };
            CloseHandle(timer);
            ok
        }
    }
    fn next_limit(&mut self) {
        self.limit_minutes = match self.limit_minutes {
            0 => 5,
            5 => 15,
            15 => 30,
            30 => 60,
            60 => 120,
            _ => 0,
        };
    }
    pub fn timer_label(&self) -> String {
        if self.limit_minutes == 0 {
            "Auto-stop off".into()
        } else {
            format!("Stop after {} min", self.limit_minutes)
        }
    }
    pub fn toggle_pause(&mut self) {
        if self.recording
            && self.recording_request.is_none()
            && self.file_signal("pause", !self.paused)
        {
            self.feedback = Some((
                Instant::now(),
                if self.paused {
                    "Resume requested"
                } else {
                    "Pause requested"
                }
                .into(),
            ));
        }
    }
    pub fn split_file(&mut self) {
        if self.recording
            && !self.paused
            && self.recording_request.is_none()
            && self.file_signal("split", true)
        {
            self.feedback = Some((Instant::now(), "Split requested at next keyframe".into()));
        }
    }
    fn file_signal(&mut self, action: &str, on: bool) -> bool {
        if !self.active || !self.armed {
            return false;
        }
        let name: Vec<u16> = format!("Local\\Vesper-window-{}-{action}\0", self.id)
            .encode_utf16()
            .collect();
        let sent = unsafe {
            let handle = OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr());
            if handle.is_null() {
                false
            } else {
                let result = if on {
                    SetEvent(handle)
                } else {
                    ResetEvent(handle)
                };
                CloseHandle(handle);
                result != 0
            }
        };
        if !sent {
            self.feedback = Some((Instant::now(), "Recording control unavailable".into()));
        }
        sent
    }
    pub fn command(&mut self, stop: bool) {
        if !self.active || (!stop && !self.armed) {
            return;
        }
        if !stop && self.replay_off {
            self.feedback = Some((
                Instant::now(),
                "Replay is off · Start replay to save clips".into(),
            ));
            return;
        }
        // A native event only reaches a running worker. Persist Stop across
        // the gap between a failed capture and its replacement.
        let cancelled = stop && fs::write(self.folder().join("stop"), []).is_ok();
        let action = if stop { "stop" } else { "save" };
        let name: Vec<u16> = format!("Local\\Vesper-window-{}-{action}\0", self.id)
            .encode_utf16()
            .collect();
        let sent = unsafe {
            let handle = OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr());
            if handle.is_null() {
                false
            } else {
                let ok = SetEvent(handle) != 0;
                CloseHandle(handle);
                ok
            }
        };
        self.status = if !sent && !cancelled {
            "Command unavailable. Check capture."
        } else if stop {
            "Stopping…"
        } else {
            "Save requested…"
        }
        .into();
    }
    pub fn poll(&mut self) {
        self.refresh_state(false);
    }
    fn refresh_state(&mut self, meters: bool) {
        if let Some((hwnd, pid, born)) = self.identity {
            let hidden = if self.active {
                self.follows
            } else {
                self.automation.follow
            };
            self.chosen = inspect_window(hwnd as HWND, hidden)
                .map(|f| f.window)
                .filter(|w| w.pid == pid && w.born == born);
            if self.chosen.is_none() {
                if !(self.active && self.follows) {
                    self.hide_preview();
                }
                if !self.active {
                    self.identity = None;
                    if self.automation.detect {
                        // Keep the result of the last session on screen.
                        if !self.status.starts_with("Session ended") {
                            self.status = "Waiting for a game".into();
                        }
                    } else {
                        self.status = "Window unavailable. Select a game.".into();
                    }
                }
            }
        }
        if !self.active {
            return;
        }
        let folder = self.folder();
        if meters {
            for (level, value) in self.levels.iter_mut().zip(news::levels(&folder)) {
                if news::moved(*level, value) || value == 0 {
                    *level = value;
                }
            }
        }
        if let Ok(log) = fs::read_to_string(folder.join("events")) {
            self.apply(&log);
        }
        if self.active && folder.join("stop").exists() {
            self.armed = false;
            self.status = "Stopping…".into();
        }
        if self.active && self.worker != 0 {
            let exited = unsafe {
                let process = OpenProcess(PROCESS_SYNCHRONIZE, 0, self.worker);
                if process.is_null() {
                    std::io::Error::last_os_error().raw_os_error() == Some(87)
                } else {
                    let ended = WaitForSingleObject(process, 0) == 0;
                    CloseHandle(process);
                    ended
                }
            };
            if exited {
                if let Ok(log) = fs::read_to_string(folder.join("events")) {
                    self.apply(&log);
                }
                if self.active {
                    self.active = false;
                    self.armed = false;
                    self.chosen = None;
                    self.status = "Recorder exited unexpectedly".into();
                }
            }
        }
    }
    fn apply(&mut self, log: &str) {
        let mut count = 0;
        self.silent = false;
        let mut refused = String::new();
        let conflict = format!("{} unavailable. Change clip shortcut.", self.hotkey.label());
        let mut reason = "Capture failed. Check GPU and source.";
        for event in log.lines() {
            match event {
                s if s.starts_with("live ") => {
                    let mut parts = s.split_whitespace().skip(1);
                    count = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
                    if let Some(name) = parts.next().filter(|v| valid_clip(v)) {
                        self.latest = name.into();
                    } else {
                        count = 0;
                    }
                }
                s if s.starts_with("preview ") => self.preview_pid = s[8..].parse().unwrap_or(0),
                "view-game" => (self.desktop, self.silent) = (false, false),
                "view-desktop" => self.desktop = true,
                "game-silent" => self.silent = true,
                s if s.starts_with("canvas ") => {
                    let mut sides = s[7..].split(' ').map(str::parse);
                    if let (Some(Ok(w)), Some(Ok(h))) = (sides.next(), sides.next()) {
                        self.canvas = (w, h);
                    }
                }
                "game none" => {
                    self.identity = None;
                    self.chosen = None;
                }
                s if s.starts_with("game ") => {
                    let mut parts = s[5..].split(' ');
                    let mut next = || parts.next();
                    if let (Some(Ok(hwnd)), Some(Ok(pid)), Some(Ok(born))) = (
                        next().map(str::parse),
                        next().map(str::parse),
                        next().map(str::parse),
                    ) && self.identity.is_none_or(|(_, p, b)| (p, b) != (pid, born))
                    {
                        self.identity = Some((hwnd, pid, born));
                        self.last_read = None;
                    }
                }
                s if s.starts_with("window ") => {
                    if let (Some(id), Ok(hwnd)) = (&mut self.identity, s[7..].parse()) {
                        id.0 = hwnd;
                    }
                }
                "recovering" => {
                    self.armed = false;
                    self.levels = [-2; TRACKS.len()];
                    self.status = "Reconnecting to game · Replay will refill".into();
                }
                "armed" => {
                    self.armed = true;
                    self.status = if self.follows {
                        "Buffering · Follows your focus"
                    } else if self.game_first {
                        "Buffering · Game first"
                    } else {
                        "Buffering selected window"
                    }
                    .into();
                }
                "stopping" => {
                    self.armed = false;
                    self.status = "Finishing saves…".into();
                }
                "hotkey" => reason = &conflict,
                "source" => reason = "Window changed or unavailable",
                "gap" => reason = "Capture interrupted. Check frame rate.",
                "ended" | "failed" => {
                    self.armed = false;
                    self.active = false;
                    self.status = if event == "ended" {
                        "Session ended"
                    } else {
                        reason
                    }
                    .into();
                }
                "part-on" | "part-paused" => {
                    self.recording = true;
                    self.paused = event == "part-paused";
                }
                "replay-on" => self.replay_off = false,
                "replay-off" => self.replay_off = true,
                "part-timed" => {
                    if self.recording {
                        self.feedback = Some((
                            Instant::now(),
                            if self.replay_off {
                                "Timer ended recording"
                            } else {
                                "Timer ended recording · Replay still on"
                            }
                            .into(),
                        ));
                    }
                    self.recording = false;
                }
                "part-off" => self.recording = false,
                "shot" => self.status = "Screenshot saved in the Screenshots folder".into(),
                "shot-failed" => self.status = "The screenshot could not be saved".into(),
                "mic-muted" => self.muted = true,
                "mic-on" => self.muted = false,
                s if s.starts_with("extra-keys ") => {
                    let names: Vec<_> = extras::ACTIONS
                        .iter()
                        .zip(self.extras.keys)
                        .filter(|((_, id, _), _)| s[11..].split(' ').any(|v| v == *id))
                        .filter_map(|(_, key)| Some(key?.label()))
                        .collect();
                    refused = format!("Another program uses {}", names.join(", "));
                }
                "part-failed" | "part-interrupted" => {
                    self.recording = false;
                    self.status = if event == "part-failed" {
                        "Recording part failed · Check disk space or writer load"
                    } else {
                        "Recording interrupted · Earlier parts kept"
                    }
                    .into();
                }
                "mic-silent" => {
                    self.status = "Saved · Your microphone recorded only silence".into();
                }
                "part-lost" => {
                    self.status = "A recording part could not be saved · Still recording".into();
                }
                "elsewhere" => {
                    self.status = "Clip folder missing · Saved in Videos\\Vesper instead".into();
                }
                "request accepted" => self.status = "Saving replay…".into(),
                "request busy" => self.status = "Writer busy. Try again.".into(),
                "save-failed" => self.status = "Save failed. Replay still running.".into(),
                s if s.starts_with("audio-gap ") => {
                    self.status = format!(
                        "Saved · Missing audio in {}",
                        s[10..].split_whitespace().collect::<Vec<_>>().join(" + ")
                    );
                }
                "low-space" => self.status = "Free up disk space, then save again.".into(),
                "request off" => self.status = "Replay is off · No clip saved".into(),
                s if s.starts_with("request ") => self.status = "Save declined. Try again.".into(),
                s if s.starts_with("ready ") => {
                    let file = &s[6..];
                    if valid_clip(file) {
                        if !log.starts_with("live ") {
                            count += 1;
                        }
                        self.latest = file.into();
                        self.status = if file.starts_with("Recording-") {
                            "Recording part saved"
                        } else {
                            "Replay saved to Library"
                        }
                        .into();
                    }
                }
                _ => {}
            }
        }
        if self.armed && self.silent && self.status.starts_with("Buffering") {
            self.status = "The game gives no picture · Recording the desktop".into();
        }
        if self.replay_off && self.status.starts_with("Buffering") {
            self.status = "Recording without replay".into();
        }
        if self.armed && self.status.starts_with("Buffering") {
            if self.muted {
                self.status = "Buffering · Microphone muted".into();
            } else if !refused.is_empty() {
                self.status = refused;
            }
        }
        if !self.active
            || !self.armed
            || self.replay_request.is_some_and(|(at, on)| {
                on != self.replay_off || at.elapsed() > Duration::from_secs(3)
            })
        {
            self.replay_request = None;
        }
        if !self.active || !self.armed {
            self.recording = false;
            self.recording_request = None;
        } else if self
            .recording_request
            .is_some_and(|(at, on)| on == self.recording || at.elapsed() > Duration::from_secs(3))
        {
            self.recording_request = None;
        }
        if !self.recording {
            self.paused = false;
        }
        self.saved = count;
    }
    pub fn tick(&mut self, ctx: &Context, capture_visible: bool, owner: usize) {
        self.covered = capture_visible
            && self
                .chosen
                .as_ref()
                .is_some_and(|w| preview::covered(owner, w.handle));
        if let Some((when, _)) = &self.feedback {
            if when.elapsed() > Duration::from_secs(5) {
                self.feedback = None;
            } else {
                ctx.request_repaint_after(Duration::from_millis(300));
            }
        }
        if self.automation.detect && !self.active {
            if self.scanned.is_none_or(|t| t.elapsed() >= SCAN) {
                self.detect();
            }
            draw_after(ctx, SCAN);
        }
        if self.active || self.identity.is_some() {
            let meters = capture_visible
                && !self.covered
                && self.active
                && self.routes.0.iter().any(|&enabled| enabled);
            if !self.active || self.worker == 0 {
                self.watch = None;
            } else if !self.watch.as_ref().is_some_and(|w| w.of(&self.folder())) {
                self.watch = Some(news::Watch::new(ctx, self.folder(), self.worker));
            }
            // Only the game's window is looked at now and then. Everything
            // else is reported when it changes.
            let watched = self.watch.as_ref();
            let news = watched.is_some_and(|w| w.any(meters));
            let interval = Duration::from_millis(match (watched.is_some(), self.active) {
                (true, _) if self.armed => 2000,
                (_, true) => 200,
                _ => 1000,
            });
            if news || self.last_read.is_none_or(|t| t.elapsed() >= interval) {
                self.refresh_state(meters);
                self.last_read = Some(Instant::now());
            }
            draw_after(
                ctx,
                interval.saturating_sub(self.last_read.unwrap().elapsed()),
            );
        } else {
            self.watch = None;
        }
    }
    fn zoom_preview(&mut self, ctx: &Context) {
        if !self.preview_full {
            self.was_full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        }
        self.preview_full = !self.preview_full;
        self.moved = Some(Instant::now());
        if let Some(preview) = &mut self.preview {
            preview.transition(ctx);
        }
        ctx.send_viewport_cmd(ViewportCommand::Fullscreen(
            self.preview_full || self.was_full,
        ));
        ctx.request_repaint();
    }
    pub fn immersive(&mut self, ctx: &Context, owner: usize) {
        if self.source().is_none()
            || ctx.input(|i| {
                i.key_pressed(Key::Escape) || i.key_pressed(Key::F) || i.key_pressed(Key::F11)
            })
        {
            self.zoom_preview(ctx);
            return;
        }
        if self.covered {
            self.hide_preview();
            ctx.request_repaint_after(Duration::from_millis(250));
            return;
        }
        if ctx.input(|i| i.pointer.delta() != Vec2::ZERO || i.pointer.any_down()) {
            self.moved = Some(Instant::now());
        }
        let reveal = self
            .moved
            .is_none_or(|t| t.elapsed() < Duration::from_secs(2));
        if reveal {
            ctx.request_repaint_after(Duration::from_millis(120));
        }
        let amount = if ctx.style().animation_time > 0. {
            ctx.animate_bool_with_time(Id::new("preview-tools"), reveal, 0.22)
        } else {
            f32::from(reveal)
        };
        CentralPanel::default()
            .frame(Frame::NONE.fill(Color32::BLACK))
            .show(ctx, |ui| {
                let mut area = ui.max_rect();
                let exit = rect(area.center().x - 105., area.bottom() - 58., 210., 44.);
                area.max.y -= 72. * amount;
                let source = self.source().unwrap();
                if !preview::Preview::show(
                    &mut self.preview,
                    owner,
                    source,
                    self.armed.then_some((self.id, self.preview_pid, true)),
                    ui,
                    area,
                    self.framing_draft
                        .as_ref()
                        .unwrap_or(&self.layouts)
                        .current(),
                ) {
                    self.zoom_preview(ctx);
                    return;
                }
                if amount > 0. {
                    ui.multiply_opacity(amount);
                } else {
                    ctx.set_cursor_icon(CursorIcon::None);
                }
                if (amount > 0. && button(ui, exit, "Exit fullscreen", false))
                    || ui
                        .interact(area, Id::new("exit-preview"), Sense::click())
                        .double_clicked()
                {
                    self.zoom_preview(ctx);
                }
            });
    }
    pub fn hide_preview(&mut self) {
        self.preview = None;
    }

    pub fn show(&mut self, ui: &mut Ui, lib: &mut library::Library, blocked: bool) {
        let x = 944. + extra(ui).0;
        {
            let (low_dx, low_dy) = widgets::room(ui, 4);
            let (dx, mut dy) = widgets::room(ui, 0);
            if self.open && !self.active && dx > extra(ui).0 {
                // Upright, the list of windows has only this section's height.
                dy -= 199.;
            }
            let mut audio = widgets::section(ui, 4);
            let mut zone = widgets::section(ui, 0);
            let ui = &mut zone;
            if !self.open || self.active {
                panel(ui, rect(24., 86., 872. + dx, 495. + dy));
            }
            if self.open && !self.active {
                let area = rect(24., 86., 872. + dx, 694. + dy);
                let ui = &mut bloom::unfold(ui, "windows", area);
                self.hide_preview();
                text(ui, 54., 134., "Choose a game window", 27., WHITE);
                if button(ui, rect(538. + dx, 112., 152., 42.), "Back", false) {
                    self.open = false;
                }
                if button(ui, rect(710. + dx, 112., 152., 42.), "Refresh", false) {
                    self.refresh();
                }
                text(
                    ui,
                    54.,
                    182.,
                    if self.automation.follow {
                        "Games are found for you. Pick one here if yours is not."
                    } else {
                        "Select a visible window, then start replay when ready."
                    },
                    19.,
                    MUTED,
                );
                if self.targets.is_empty() {
                    text(
                        ui,
                        54.,
                        260.,
                        "Open your game, then refresh this list.",
                        21.,
                        MUTED,
                    );
                }
                for (i, w) in self
                    .targets
                    .clone()
                    .iter()
                    .skip(self.page * 7)
                    .take(7)
                    .enumerate()
                {
                    let r = rect(52., 222. + i as f32 * 65., 814. + dx, 52.);
                    let selected = self.chosen.as_ref() == Some(w);
                    let label = short(&w.label, 44);
                    if button(
                        ui,
                        r,
                        if selected {
                            format!("✓   {label}")
                        } else {
                            label
                        },
                        selected,
                    ) {
                        self.pick(w.clone());
                        break;
                    }
                }
                let old = self.automation;
                if button(
                    ui,
                    rect(200. + dx * 0.5, 706. + dy, 250., 43.),
                    if old.detect {
                        "Find games   ·   On"
                    } else {
                        "Find games   ·   Off"
                    },
                    old.detect,
                ) {
                    self.automation.detect = !old.detect;
                    // Turning this on hands the choice back to Vesper.
                    self.picked = false;
                    self.scanned = None;
                }
                if button(
                    ui,
                    rect(462. + dx * 0.5, 706. + dy, 250., 43.),
                    if old.follow {
                        "Record desktop   ·   On"
                    } else {
                        "Record desktop   ·   Off"
                    },
                    old.follow,
                ) {
                    self.automation.follow = !old.follow;
                    self.refresh();
                }
                if self.automation != old && !self.automation.store() {
                    self.feedback =
                        Some((Instant::now(), "Could not save capture preferences".into()));
                }
                if self.page > 0 && button(ui, rect(52., 706. + dy, 135., 43.), "Previous", false) {
                    self.page -= 1;
                }
                if (self.page + 1) * 7 < self.targets.len()
                    && button(ui, rect(725. + dx, 706. + dy, 135., 43.), "Next", false)
                {
                    self.page += 1;
                }
            } else {
                let image_editor = self.framing_draft.as_ref().is_some_and(|d| d.editing_image);
                let title = if self.on_desktop() {
                    "Desktop".into()
                } else if self.active && self.desktop {
                    short(&format!("Desktop · {}", self.title()), 25)
                } else {
                    short(self.title(), 25)
                };
                if self.active {
                    let show_backend = self.armed
                        && self.profile.preview
                        && !self.covered
                        && self.preview.is_some();
                    let label = if title.is_empty() {
                        "Window unavailable"
                    } else {
                        &title
                    };
                    let available = 398. + dx - if show_backend { 145. } else { 0. };
                    let mut job = epaint::text::LayoutJob::simple_singleline(
                        label.to_owned(),
                        FontId::proportional(23.),
                        WHITE,
                    );
                    job.wrap.max_width = available;
                    job.wrap.max_rows = 1;
                    job.wrap.break_anywhere = true;
                    let galley = ui.fonts(|fonts| fonts.layout_job(job));
                    ui.painter()
                        .galley(pos2(54., 132. - galley.size().y * 0.5), galley, WHITE);
                    if show_backend {
                        right(
                            ui,
                            452. + dx,
                            132.,
                            if self.preview.as_ref().is_some_and(preview::Preview::shared) {
                                "GPU preview"
                            } else {
                                "Window preview"
                            },
                            16.,
                            MUTED,
                        );
                    }
                } else if button(
                    ui,
                    rect(
                        52.,
                        109.,
                        if !image_editor
                            && self.profile.preview
                            && self.source().is_some()
                            && !self.mixer.open
                        {
                            404. + dx
                        } else {
                            542. + dx
                        },
                        46.,
                    ),
                    if self.chosen.is_none() && self.automation.follow {
                        "Desktop · Games when you play     ›".into()
                    } else if title.is_empty() && self.automation.detect {
                        "Waiting for a game     ›".into()
                    } else if title.is_empty() {
                        "Select game window     ›".into()
                    } else {
                        format!("{title}     ›")
                    },
                    false,
                ) {
                    self.refresh();
                    self.open = true;
                }
                let old = self.profile;
                let can_expand = !image_editor
                    && self.profile.preview
                    && self.source().is_some()
                    && !self.mixer.open;
                if can_expand && button(ui, rect(468. + dx, 109., 136., 46.), "Fullscreen", false) {
                    self.zoom_preview(ui.ctx());
                }
                if button(
                    ui,
                    rect(616. + dx, 109., 250., 46.),
                    if self.profile.preview {
                        "Disable preview"
                    } else {
                        "Enable preview"
                    },
                    false,
                ) {
                    self.profile.preview = !self.profile.preview;
                }
                let area = rect(52., 164., 814. + dx, 403. + dy);
                ui.painter().rect_filled(area, 16, Color32::from_gray(8));
                let hint = if !ui.is_visible() {
                    self.hide_preview();
                    ""
                } else if image_editor {
                    self.hide_preview();
                    if let Some(draft) = &mut self.framing_draft {
                        draft.canvas(
                            ui,
                            area.shrink(10.),
                            blocked || self.controls || self.editor.open,
                            self.chosen.as_ref().map(|w| w.handle),
                        );
                    }
                    ""
                } else if self.mixer.open && !self.active {
                    self.hide_preview();
                    if !self.mixer.show(ui, area, &mut self.mix, self.routes.0[0]) {
                        self.feedback =
                            Some((Instant::now(), "Could not save audio preferences".into()));
                    }
                    ""
                } else if !self.profile.preview {
                    "Preview off"
                } else if self.covered {
                    "Preview paused while covered"
                } else if self.chosen.as_ref().is_some_and(|w| w.minimized) && !self.armed {
                    "The game is minimised · Preview returns with it"
                } else if let Some(source) = self.source() {
                    if blocked
                        || self.controls
                        || self.editor.open
                        || self.open
                        || preview::Preview::show(
                            &mut self.preview,
                            lib.owner,
                            source,
                            self.armed.then_some((self.id, self.preview_pid, false)),
                            ui,
                            area.shrink(8.),
                            self.framing_draft
                                .as_ref()
                                .unwrap_or(&self.layouts)
                                .current(),
                        )
                    {
                        ""
                    } else {
                        "Preview unavailable · Check that the window is visible"
                    }
                } else {
                    if self.automation.follow {
                        "Start replay to record your desktop"
                    } else if self.automation.detect {
                        "Open a game and it appears here"
                    } else {
                        "Select a game window above to preview it"
                    }
                };
                if !hint.is_empty() || blocked || self.controls || self.editor.open || self.open {
                    self.hide_preview();
                }
                ui.painter().text(
                    area.center(),
                    Align2::CENTER_CENTER,
                    hint,
                    FontId::proportional(19.),
                    MUTED,
                );
                if self.preview.is_some()
                    && !blocked
                    && (ui
                        .interact(area, ui.id().with("preview-expand"), Sense::click())
                        .double_clicked()
                        || (ui.input(|i| i.key_pressed(Key::F) && i.modifiers.is_none())
                            && !self.editor.open))
                {
                    self.zoom_preview(ui.ctx());
                }
                let ui = &mut audio;
                let (dx, dy) = (low_dx, low_dy);
                panel(ui, rect(24., 595. + dy, 872. + dx, 185.));
                if self.framing_draft.is_some() {
                    if let Err(error) =
                        self.layouts
                            .edit(ui, dx, dy, &mut self.framing_draft, lib.owner)
                    {
                        self.feedback = Some((
                            Instant::now(),
                            if error.kind() == io::ErrorKind::Other {
                                error.to_string()
                            } else {
                                "Unable to save framing".into()
                            },
                        ));
                    }
                } else {
                    text(ui, 54., 619. + dy, "Audio sources", 21., WHITE);
                    if !self.active
                        && button(
                            ui,
                            rect(460. + dx, 599. + dy, 194., 39.),
                            if self.layouts.logo().active() {
                                "Framing · Image on"
                            } else {
                                "Clip framing"
                            },
                            false,
                        )
                    {
                        self.mixer.open = false;
                        self.framing_draft = Some(self.layouts.clone());
                    }
                    if self.active {
                        right(
                            ui,
                            864. + dx,
                            619. + dy,
                            if self.layouts.logo().active() {
                                "Image in clips · Stop to edit"
                            } else {
                                "Stop to change sources"
                            },
                            17.,
                            MUTED,
                        );
                    } else if button(
                        ui,
                        rect(670. + dx, 599. + dy, 194., 39.),
                        "Audio mixer",
                        self.mixer.open,
                    ) {
                        if self.mixer.open {
                            self.mixer.open = false;
                        } else {
                            self.hide_preview();
                            self.mixer.refresh();
                        }
                    }
                    self.audio_panel(ui, rect(54., 645. + dy, 810. + dx, 56.));
                    if self.armed
                        && draw_button(
                            ui,
                            rect(54., 712. + dy, 372., 46.),
                            "Save replay".into(),
                            true,
                            Some(self.hotkey.label()),
                        )
                    {
                        self.command(false);
                    } else if !self.active
                        && button(
                            ui,
                            rect(54., 712. + dy, 372., 46.),
                            format!("Clip shortcut    {}    ·    Change", self.hotkey.label()),
                            false,
                        )
                    {
                        self.editor.begin();
                    }
                    if self.saved > 0 {
                        if button(
                            ui,
                            rect(442. + dx, 712. + dy, 200., 46.),
                            "Play latest clip",
                            false,
                        ) {
                            self.open_file(true);
                        }
                        if button(
                            ui,
                            rect(654. + dx, 712. + dy, 210., 46.),
                            "Open clip folder",
                            false,
                        ) {
                            self.open_file(false);
                        }
                    }
                }
                self.persist(old);
            }
        }
        {
            let mut zone = widgets::section(ui, 1);
            let ui = &mut zone;
            panel(ui, rect(x - 28., 86., 460., 252.));
            text(ui, x, 125., "Recording", 25., WHITE);
            if self.active {
                right(
                    ui,
                    x + 402.,
                    125.,
                    if self.game_first {
                        "Game first"
                    } else {
                        "Standard"
                    },
                    17.,
                    MUTED,
                );
            } else if button(
                ui,
                rect(x + 152., 106., 250., 38.),
                format!("Priority   ·   {}   ›", self.priority.label()),
                false,
            ) {
                self.prefer(self.priority.next());
            }
            let old = self.profile;
            let p = &mut self.profile;
            let mut setting = |y, label: &str, value: String| {
                if self.active {
                    text(ui, x, y + 19., label, 18., MUTED);
                    right(ui, x + 402., y + 19., value, 19., WHITE);
                    false
                } else {
                    row(ui, x, y, label, format!("{value}     ›"))
                }
            };
            if setting(148., "Resolution", p.name()) {
                p.lines = next(&[720, 1080, 1440, 2160], p.lines);
                p.mbps = suited(p.lines);
                *p = p.fitted();
            }
            if setting(195., "Frame rate", format!("{} fps", p.fps)) {
                p.fps = next(&RATES, p.fps);
                if p.lines >= 2160 && p.fps > 120 {
                    p.fps = RATES[0];
                }
            }
            if setting(242., "Bitrate", format!("{} Mbps", p.mbps)) {
                p.mbps = next(&BITRATES, p.mbps);
                *p = p.fitted();
            }
            if setting(289., "Replay length", format!("{} seconds", p.seconds)) {
                p.seconds = next(&[15, 30, 60, 120], p.seconds);
            }
            self.persist(old);
        }
        {
            let (_, dy) = widgets::room(ui, 2);
            let mut zone = widgets::section(ui, 2);
            let ui = &mut zone;
            panel(ui, rect(x - 28., 354., 460., 274. + dy * 0.6));
            text(ui, x, 390., "Instant replay", 25., WHITE);
            right(
                ui,
                x + 402.,
                390.,
                if self.paused {
                    "File paused"
                } else if self.recording && self.replay_off {
                    "Off · Recording"
                } else if self.recording {
                    "Recording"
                } else if self.armed {
                    "Buffering"
                } else if self.status.starts_with("Reconnecting") && self.active {
                    "Reconnecting"
                } else if self.active {
                    "Busy"
                } else {
                    "Off"
                },
                18.,
                MUTED,
            );
            let valid = self.profile.valid();
            let mut ready = false;
            if self.active {
                // Replay can stop alone only while a recording holds the session.
                let split = self.armed && self.recording;
                if split {
                    let on = self.replay_request.map_or(!self.replay_off, |(_, on)| on);
                    if button(
                        ui,
                        rect(x, 424., if self.replay_off { 402. } else { 196. }, 52.),
                        if on { "Stop replay" } else { "Start replay" },
                        false,
                    ) && self.replay_request.is_none()
                    {
                        self.set_replay(!on);
                    }
                }
                let stop = if split {
                    rect(x + 206., 424., 196., 52.)
                } else {
                    rect(x, 424., 402., 52.)
                };
                // With replay off, stopping the recording ends the session.
                if !(split && self.replay_off)
                    && button(
                        ui,
                        stop,
                        if split { "Stop both" } else { "Stop capture" },
                        true,
                    )
                {
                    self.command(true);
                }
            } else if self.framing_draft.is_some() && !self.open {
                text(
                    ui,
                    x,
                    449.,
                    "Apply or discard your framing edits",
                    18.,
                    MUTED,
                );
            } else if !valid {
                text(
                    ui,
                    x,
                    449.,
                    "This replay is too long for its bitrate",
                    19.,
                    Color32::LIGHT_RED,
                );
            } else if self.open {
                text(ui, x, 449., "Choose a window or go back", 18., MUTED);
            } else if self.chosen.is_none() && !self.automation.follow {
                if button(ui, rect(x, 424., 402., 52.), "Select game window", true) {
                    self.open = true;
                    self.refresh();
                }
            } else {
                ready = true;
                let replay = button(ui, rect(x, 424., 196., 52.), "Start replay", true);
                let record = button(ui, rect(x + 206., 424., 196., 52.), "Record only", false);
                if replay || record {
                    self.begin(record);
                }
            }
            if self.armed {
                let desired = self.recording_request.map_or(self.recording, |(_, on)| on);
                if button(
                    ui,
                    rect(x, 492., 402., 46.),
                    if desired {
                        self.stop_file_label()
                    } else {
                        "Record to disk · 10s parts"
                    },
                    desired,
                ) {
                    self.set_recording(!desired);
                }
                if self.recording && desired {
                    if button(
                        ui,
                        rect(x, 546., if self.paused { 402. } else { 196. }, 42.),
                        if self.paused {
                            "Resume recording"
                        } else {
                            "Pause recording"
                        },
                        self.paused,
                    ) {
                        self.toggle_pause();
                    }
                    if !self.paused
                        && button(ui, rect(x + 206., 546., 196., 42.), "Split now", false)
                    {
                        self.split_file();
                    }
                } else if !desired
                    && !self.recording
                    && button(
                        ui,
                        rect(x, 546., 402., 42.),
                        self.timer_label(),
                        self.limit_minutes > 0,
                    )
                {
                    self.next_limit();
                }
                let hint = if self.recording_request.is_some() {
                    "Waiting for next keyframe…".into()
                } else if self.replay_request.is_some() {
                    "Switching replay at next keyframe…".into()
                } else if self.paused {
                    match (self.limit_minutes > 0, self.replay_off) {
                        (true, false) => "Timer and replay continue during pause",
                        (false, false) => "Replay continues during pause",
                        (true, true) => "Timer continues during pause",
                        (false, true) => "Nothing is saved during pause",
                    }
                    .into()
                } else if self.recording {
                    format!("{}   ·   10s parts", self.timer_label())
                } else {
                    format!(
                        "≤ {:.1} GB/hour   ·   Starts at next keyframe",
                        f32::from(self.profile.mbps) * 0.45
                    )
                };
                text(ui, x, 606., hint, 17., MUTED);
            } else if ready {
                if button(
                    ui,
                    rect(x, 492., 402., 42.),
                    self.timer_label(),
                    self.limit_minutes > 0,
                ) {
                    self.next_limit();
                }
                text(
                    ui,
                    x,
                    562.,
                    format!(
                        "Replay ≤ {} MB   ·   Disk ≤ {:.1} GB/hour",
                        u32::from(self.profile.seconds) * u32::from(self.profile.mbps) / 8,
                        f32::from(self.profile.mbps) * 0.45
                    ),
                    17.,
                    MUTED,
                );
                text(
                    ui,
                    x,
                    593.,
                    if self.automation.follow {
                        "Game in focus, or your desktop without one"
                    } else {
                        "H.264   ·   Keep the game visible"
                    },
                    17.,
                    MUTED,
                );
            } else {
                text(ui, x, 512., "Video buffer", 18., MUTED);
                right(
                    ui,
                    x + 402.,
                    512.,
                    format!(
                        "≤ {} MB",
                        u32::from(self.profile.seconds) * u32::from(self.profile.mbps) / 8
                    ),
                    19.,
                    WHITE,
                );
                let (w, h) = match self.canvas {
                    (0, _) => {
                        let lines = u32::from(self.profile.lines);
                        (lines * 16 / 9, lines)
                    }
                    _ if !self.active => {
                        let lines = u32::from(self.profile.lines);
                        (lines * 16 / 9, lines)
                    }
                    canvas => canvas,
                };
                let size = format!("H.264   ·   {w} × {h}");
                text(ui, x, 552., size, 18., MUTED);
                text(
                    ui,
                    x,
                    590.,
                    if self.active {
                        format!("{}   ·   Save replay", self.hotkey.label())
                    } else {
                        if self.automation.follow {
                            "Game in focus, or your desktop without one".into()
                        } else {
                            "Keep the game visible while recording".into()
                        }
                    },
                    17.,
                    MUTED,
                );
            }
        }
        {
            let (_, dy) = widgets::room(ui, 3);
            let mut zone = widgets::section(ui, 3);
            let ui = &mut zone;
            let y = 646. + dy * 0.6;
            panel(ui, rect(x - 28., y, 460., 134. + dy * 0.4));
            text(ui, x, y + 37., "Storage", 24., WHITE);
            let folder = short(
                &lib.root.file_name().unwrap_or_default().to_string_lossy(),
                18,
            );
            if self.active {
                text(ui, x, y + 88., "Clip folder", 18., MUTED);
                right(ui, x + 402., y + 88., folder, 18., WHITE);
            } else if row(ui, x, y + 70., "Save clips to", format!("{folder}    ›")) {
                lib.error.clear();
                lib.choose(ui.ctx(), self);
                if !lib.error.is_empty() {
                    self.feedback = Some((Instant::now(), lib.error.clone()));
                }
            }
        }
    }

    fn persist(&mut self, old: Profile) {
        if self.profile != old
            && self.profile.valid()
            && library::store(&Profile::path(), &self.profile).is_err()
        {
            self.feedback = Some((
                Instant::now(),
                "Could not save recording preferences".into(),
            ));
        }
    }
    pub fn message(&self) -> &str {
        self.feedback.as_ref().map_or(&self.status, |(_, s)| s)
    }
    fn open_file(&mut self, play: bool) {
        let folder = self.clip_folder();
        let clip = folder.join(&self.latest);
        let message = if !folder.is_dir() {
            "Clip folder is missing".into()
        } else if play && !clip.is_file() {
            "Saved clip is missing".into()
        } else if play {
            self.controls = false;
            self.play = Some(clip);
            return;
        } else {
            match open_folder(&folder) {
                Err(code) => format!("Folder open failed ({code})"),
                Ok(()) => "Opened clip folder".into(),
            }
        };
        self.feedback = Some((Instant::now(), message));
    }
    pub fn dialog(&mut self, ctx: &Context) {
        let away = bloom::dialog(ctx, "window-controls", |ui| {
            ui.set_width(360.);
            ui.heading("Capture controls");
            ui.label(self.audio_label());
            ui.add_space(8.);
            ui.label(self.message());
            ui.add_space(12.);
            let action = |ui: &mut Ui, label: &str| {
                ui.add_sized(
                    [360., 40.],
                    Button::new(RichText::new(label).size(16.)).corner_radius(15),
                )
                .clicked()
            };
            if self.buffering() && action(ui, &format!("Save replay    {}", self.hotkey.label())) {
                self.command(false);
                self.controls = false;
            }
            if self.saved > 0 {
                if action(ui, "Play latest clip") {
                    self.open_file(true);
                }
                if action(ui, "Open clip folder") {
                    self.open_file(false);
                }
            }
            if self.recording
                && action(
                    ui,
                    if self.paused {
                        "Resume recording"
                    } else {
                        "Pause recording"
                    },
                )
            {
                self.toggle_pause();
                self.controls = false;
            }
            if self.recording && !self.paused && action(ui, "Split recording") {
                self.split_file();
                self.controls = false;
            }
            if self.recording && action(ui, self.stop_file_label()) {
                self.set_recording(false);
                self.controls = false;
            }
            if self.recording
                && action(
                    ui,
                    if self.replay_off {
                        "Start replay"
                    } else {
                        "Stop replay · Keep recording"
                    },
                )
            {
                self.set_replay(self.replay_off);
                self.controls = false;
            }
            if self.active && action(ui, "Stop capture") {
                self.command(true);
                self.controls = false;
            }
            if action(ui, "Close") {
                self.controls = false;
            }
        });
        if away {
            self.controls = false;
        }
    }
}
pub(super) fn valid_clip(file: &str) -> bool {
    if let Some(part) = file
        .strip_prefix("Recording-")
        .and_then(|s| s.strip_suffix(".mp4"))
    {
        let mut fields = part.split('-');
        return fields.next().is_some_and(|s| s.parse::<u128>().is_ok())
            && fields.next().is_some_and(|s| s.parse::<u32>().is_ok())
            && fields.next().is_some_and(|s| s.parse::<u32>().is_ok())
            && fields.next().is_none();
    }
    file.strip_prefix("replay-")
        .or_else(|| {
            let (id, slot) = file.strip_prefix("Vesper-")?.split_once('-')?;
            id.parse::<u128>().ok()?;
            Some(slot)
        })
        .and_then(|s| s.strip_suffix(".mp4"))
        .and_then(|s| s.parse::<u32>().ok())
        .is_some()
}
pub(super) fn short(label: &str, n: usize) -> String {
    if label.chars().count() > n {
        format!("{}…", label.chars().take(n - 1).collect::<String>())
    } else {
        label.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restored_session_keeps_controls_and_omits_window_titles() {
        let mut recorder = Recorder {
            active: true,
            id: 777,
            open: true,
            ..Default::default()
        };
        recorder.chosen = Some(Window {
            handle: 0,
            pid: 1,
            born: 1,
            label: "private title".into(),
            title: "private title".into(),
            minimized: false,
        });
        assert_eq!(recorder.title(), "private title");
        recorder.apply("armed\nrequest accepted\nready replay-130.mp4\n");
        assert_eq!(recorder.title(), "private title");
        let bytes = serde_json::to_string(&recorder).unwrap();
        assert!(!bytes.contains("private title"));
        let mut view: Recorder = serde_json::from_str(&bytes).unwrap();
        assert!(view.active && view.armed && view.open);
        assert_eq!(view.saved, 1);
        view.apply("armed\nrequest accepted\nready replay-130.mp4\nsource\nfailed\n");
        assert!(!view.active && !view.armed);
        assert_eq!(view.saved, 1);
        assert!(view.status.contains("Window"));
    }

    #[test]
    fn recording_outlives_replay() {
        let mut r = Recorder {
            active: true,
            ..Default::default()
        };
        // Without a recording there is nothing to keep, so replay stays on.
        r.apply("live 0 \narmed\n\narmed\npart-off\nreplay-on\npreview 7\n");
        r.set_replay(false);
        assert!(r.buffering() && r.replay_request.is_none());
        r.apply("live 0 \narmed\n\nreplay-off\npart-on\nreplay-off\npreview 7\n");
        assert!(r.active && r.armed && r.recording && r.replay_off && !r.buffering());
        assert_eq!(r.status, "Recording without replay");
        r.command(false);
        assert!(r.message().starts_with("Replay is off"));
        assert_eq!(r.stop_file_label(), "Stop recording · End session");
        // Closing to the tray keeps the mode.
        let mut r: Recorder = serde_json::from_str(&serde_json::to_string(&r).unwrap()).unwrap();
        assert!(r.recording && r.replay_off);
        r.apply("live 2 Recording-5-0-599.mp4\nstopping\n\nended\npart-interrupted\nreplay-off\npreview 7\n");
        assert!(!r.active && !r.recording && r.status.contains("Earlier parts kept"));
        r.active = true;
        r.apply("live 0 \narmed\n\nreplay-on\npart-on\nreplay-on\npreview 7\n");
        assert!(r.recording && r.buffering());
    }

    #[test]
    fn recovering_preserves_saved_clips_and_disables_save() {
        let mut r = Recorder {
            active: true,
            armed: true,
            ..Default::default()
        };
        r.apply("live 1 Vesper-123-4.mp4\nrecovering\n");
        assert!(r.active && !r.armed && r.latest_path().is_some());
        r.apply("live 1 Vesper-123-4.mp4\narmed\n");
        assert!(r.active && r.armed && r.saved == 1);
    }

    #[test]
    #[ignore = "Windows desktop, synthetic interruption, NVENC and game-only audio"]
    fn interruption_roundtrip() {
        let trace = root()
            .join("runs")
            .join(format!("interruption-{}.csv", nonce()));
        let mut counter = Command::new(root().join("target/release/counter.exe"))
            .args(["120", "24"])
            .arg(trace)
            .arg("--interruption")
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_millis(700));
        let mut r = Recorder {
            chosen: windows(false)
                .into_iter()
                .map(|f| f.window)
                .find(|w| w.pid == counter.id()),
            hotkey: hotkey::Hotkey::parse(Key::F9, Modifiers::CTRL | Modifiers::SHIFT).unwrap(),
            destination: Some(
                root()
                    .join("runs")
                    .join(format!("recovery-clips-{}", nonce())),
            ),
            ..Default::default()
        };
        fs::create_dir(r.destination.as_ref().unwrap()).unwrap();
        r.start(false).unwrap();
        println!("Testing {:?}", r.folder());
        let start = Instant::now();
        let mut requested = 0;
        let mut reconnecting = false;
        let mut minimized = false;
        while r.active && start.elapsed() < Duration::from_secs(21) {
            std::thread::sleep(Duration::from_millis(75));
            r.poll();
            reconnecting |= r.status.starts_with("Reconnecting");
            if r.armed && requested == r.saved && (requested == 0 || requested == 1 && reconnecting)
            {
                std::thread::sleep(Duration::from_millis(550));
                r.command(false);
                requested += 1;
            }
            minimized |= r.saved == 2 && r.status.starts_with("Reconnecting") && r.chosen.is_none();
            if minimized && r.armed && requested == 2 {
                std::thread::sleep(Duration::from_millis(550));
                r.command(false);
                requested += 1;
            }
            if r.saved == 3 && r.armed {
                r.command(true);
            }
        }
        if r.active {
            r.command(true);
        }
        assert!(counter.wait().unwrap().success());
        println!("{} clips, status {}", r.saved, r.status);
        assert!(
            reconnecting && minimized && r.saved == 3 && !r.active && r.status == "Session ended"
        );
        let report: serde_json::Value =
            serde_json::from_slice(&fs::read(r.folder().join("replay.json")).unwrap()).unwrap();
        assert!(report["reconnections"].as_u64().unwrap() >= 2);
        assert_eq!(report["clips"][0]["grid_errors"], 0);
        assert_eq!(report["clips"][0]["tracks"], serde_json::json!(["Game"]));
        assert_eq!(fs::read_dir(r.destination.unwrap()).unwrap().count(), 3);
    }

    #[test]
    fn view_events_follow_the_game_and_its_new_window() {
        let mut r = Recorder {
            active: true,
            follows: true,
            identity: Some((5, 6, 7)),
            ..Default::default()
        };
        r.apply("live 0 \narmed\n\nview-desktop\npart-off\nreplay-on\npreview 7\nview-desktop\n\n");
        assert!(r.armed && r.desktop && r.status.starts_with("Buffering"));
        // The tray keeps the view and the mode.
        let mut r: Recorder = serde_json::from_str(&serde_json::to_string(&r).unwrap()).unwrap();
        assert!(r.desktop && r.follows);
        r.apply(
            "live 0 \narmed\n\nwindow 88\npart-off\nreplay-on\npreview 7\nview-game\nwindow 88\n",
        );
        assert!(!r.desktop);
        assert_eq!(r.identity, Some((88, 6, 7)));
    }

    #[test]
    fn a_session_starts_on_the_desktop_and_moves_between_games() {
        let mut r = Recorder {
            profile: Profile::default(),
            ..Default::default()
        };
        assert!(!r.ready());
        r.automation.follow = true;
        assert!(r.ready() && r.source().is_none());
        r.active = true;
        r.follows = true;
        let mut show = |view: &str, game: &str| {
            r.apply(&format!(
                "live 0 \narmed\n\n{view}\npart-off\nreplay-on\npreview 7\n{view}\n{game}\n\n"
            ));
            (r.identity, r.desktop, r.source())
        };
        let desktop = Some(preview::DESKTOP);
        assert_eq!(show("view-desktop", ""), (None, true, desktop));
        assert_eq!(
            show("view-game", "game 5 6 7"),
            (Some((5, 6, 7)), false, desktop)
        );
        assert_eq!(show("view-game", "game 8 9 10").0, Some((8, 9, 10)));
        assert_eq!(show("view-desktop", "game none"), (None, true, desktop));
    }

    #[test]
    #[ignore = "Takes focus on the Windows desktop. Requires NVENC and native lab binaries"]
    fn detected_game_switches_the_live_preview() {
        // A copy inside a store folder is what detection looks for.
        let folder = root().join(format!("target/detect-{}/steamapps/common/game", nonce()));
        fs::create_dir_all(&folder).unwrap();
        let exe = folder.join("game.exe");
        fs::copy(root().join("target/release/counter.exe"), &exe).unwrap();
        let mut counter = Command::new(&exe)
            .args(["120", "18"])
            .arg(folder.join("trace.csv"))
            .arg("--levels")
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_millis(900));
        let owner = unsafe {
            CreateWindowExW(
                0,
                windows_sys::w!("STATIC"),
                windows_sys::w!("Vesper switch test"),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                60,
                60,
                1000,
                640,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        let focus = |hwnd: HWND| unsafe {
            let mine = GetCurrentThreadId();
            let front = GetWindowThreadProcessId(GetForegroundWindow(), std::ptr::null_mut());
            AttachThreadInput(mine, front, 1);
            SetForegroundWindow(hwnd);
            AttachThreadInput(mine, front, 0);
        };
        let ctx = Context::default();
        let mut r = Recorder {
            automation: detect::Automation {
                detect: true,
                follow: true,
                screen: 0,
            },
            hotkey: hotkey::Hotkey::parse(Key::F9, Modifiers::CTRL | Modifiers::SHIFT).unwrap(),
            routes: Routes([false; TRACKS.len()]),
            ..Default::default()
        };
        r.tick(&ctx, true, owner as usize);
        let found = r.chosen.as_ref().map(|w| w.pid);
        let handle = r.chosen.as_ref().map_or(0, |w| w.handle);
        focus(owner);
        let started = r.start(false);
        let run = |r: &mut Recorder, millis: u64| {
            let until = Instant::now() + Duration::from_millis(millis);
            while Instant::now() < until {
                r.poll();
                let _ = ctx.run(RawInput::default(), |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        if r.armed {
                            preview::Preview::show(
                                &mut r.preview,
                                owner as usize,
                                handle,
                                Some((r.id, r.preview_pid, false)),
                                ui,
                                rect(20., 20., 640., 360.),
                                framing::Frame::default(),
                            );
                        }
                    });
                });
                // The viewer draws from its own window timer.
                unsafe {
                    let mut msg = std::mem::zeroed();
                    while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                        DispatchMessageW(&msg);
                    }
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            r.preview.as_ref().and_then(preview::Preview::shape)
        };
        // Longer than the viewer's 1.8 second limit for missing frames.
        let before = run(&mut r, 5500);
        focus(handle as HWND);
        let playing = run(&mut r, 2500);
        let in_game = r.desktop;
        focus(owner);
        let after = run(&mut r, 2500);
        let title = r.title().to_owned();
        r.command(true);
        while r.active {
            std::thread::sleep(Duration::from_millis(100));
            r.poll();
        }
        r.hide_preview();
        unsafe {
            DestroyWindow(owner);
        }
        let _ = counter.kill();
        let _ = counter.wait();
        let _ = fs::remove_dir_all(folder.ancestors().nth(3).unwrap());
        started.unwrap();
        println!("{before:?} {playing:?} {after:?}, {}", r.status);
        assert_eq!(found, Some(counter.id()));
        assert_eq!(title, "Vesper motion counter");
        assert!(before.is_some_and(|(_, desktop)| desktop));
        assert!(playing.is_some_and(|(size, desktop)| !desktop && size.x < 2560.));
        assert!(!in_game);
        assert_eq!(before, after);
        assert_eq!(r.status, "Session ended");
    }

    #[test]
    fn no_target_cannot_arm_or_publish() {
        let mut recorder = Recorder::default();
        assert!(recorder.start(false).is_err());
        recorder.apply("ready replay-../x.mp4\nhotkey\nfailed\n");
        assert_eq!(recorder.saved, 0);
        assert!(!recorder.active && recorder.status.contains("F8"));
    }

    #[test]
    #[ignore = "Requires Windows desktop, NVENC, native lab binaries and available Ctrl+Shift+F9"]
    fn selected_counter_roundtrip() {
        let trace = root().join("runs").join(format!("counter-{}.csv", nonce()));
        let mut counter = Command::new(root().join("target/release/counter.exe"))
            .args(["240", "13"])
            .arg(trace)
            .arg("--levels")
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_millis(1200));
        let ctx = Context::default();
        let mut app = App::new(&ctx);
        app.shelf = Some(library::Library::load());
        let owner = unsafe {
            CreateWindowExW(
                0,
                windows_sys::w!("STATIC"),
                windows_sys::w!("Vesper preview test"),
                WS_OVERLAPPEDWINDOW,
                100,
                100,
                1400,
                860,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        assert!(!owner.is_null());
        app.shelf.as_mut().unwrap().owner = owner as usize;
        app.recorder.profile = Profile {
            fps: 60,
            mbps: 25,
            seconds: 15,
            preview: true,
            lines: 1080,
        };
        ctx.style_mut(|s| s.animation_time = 0.);
        let click = |app: &mut App, x, y| {
            let pos = pos2(x, y);
            for pressed in [None, None, Some(true), Some(false)] {
                let mut events = vec![Event::PointerMoved(pos)];
                if let Some(pressed) = pressed {
                    events.push(Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    });
                }
                let _ = ctx.run(
                    RawInput {
                        screen_rect: Some(rect(0., 0., 1400., 860.)),
                        events,
                        ..Default::default()
                    },
                    |ctx| app.draw(ctx),
                );
            }
        };
        click(&mut app, 700., 40.);
        assert_eq!(app.tab, 2);
        click(&mut app, 250., 132.);
        assert!(app.recorder.open);
        let mut target = app
            .recorder
            .targets
            .iter()
            .find(|w| w.pid == counter.id())
            .unwrap()
            .clone();
        target.born += 1;
        app.recorder.chosen = Some(target.clone());
        assert!(app.recorder.start(false).is_err());
        target.born -= 1;
        app.recorder.chosen = None;
        app.recorder.targets = vec![target];
        click(&mut app, 250., 247.);
        assert_eq!(app.recorder.chosen.as_ref().unwrap().pid, counter.id());
        assert!(!app.recorder.active);
        assert!(!app.name().is_empty());
        assert!(!app.recorder.open);
        click(&mut app, 100., 300.);
        assert!(app.recorder.preview.is_some());
        app.recorder.profile.preview = false;
        click(&mut app, 100., 300.);
        assert!(app.recorder.preview.is_none());
        app.recorder.profile.preview = true;
        click(&mut app, 250., 132.);
        assert!(app.recorder.open);
        click(&mut app, 610., 130.);
        assert!(!app.recorder.open);
        assert!(!app.name().is_empty());
        let shortcut = hotkey::Hotkey::parse(Key::F9, Modifiers::CTRL | Modifiers::SHIFT).unwrap();
        assert!(shortcut.available());
        app.recorder.hotkey = shortcut;
        app.recorder.destination = Some(
            root()
                .join("runs")
                .join(format!("test library ü {}", nonce())),
        );
        fs::create_dir(app.recorder.destination.as_ref().unwrap()).unwrap();
        click(&mut app, 1100., 450.);
        assert!(app.recorder.active);
        println!("Session {:?}", app.recorder.folder());
        let start = Instant::now();
        let mut requested = false;
        while app.recorder.active && start.elapsed() < Duration::from_secs(11) {
            std::thread::sleep(Duration::from_millis(100));
            app.recorder.poll();
            if app.recorder.armed && !requested && start.elapsed() > Duration::from_secs(3) {
                assert!(!shortcut.available());
                assert!(!app.name().is_empty());
                let title = app.name();
                let snapshot = serde_json::to_vec(&app).unwrap();
                app = App::new(&ctx).restore(&snapshot, start.elapsed()).unwrap();
                app.shelf = Some(library::Library::load());
                app.recorder.poll();
                assert_eq!(title, app.name());
                assert_eq!(app.shortcut(), shortcut);
                click(&mut app, 172., 732.);
                requested = true;
            }
            if app.recorder.saved > 0 && app.recorder.armed {
                click(&mut app, 1250., 833.);
                assert!(app.recorder.controls);
                app.recorder.controls = false;
                click(&mut app, 532., 732.);
                assert_eq!(
                    app.recorder.play.take().unwrap(),
                    app.recorder.latest_path().unwrap()
                );
                click(&mut app, 732., 732.);
                assert_eq!(app.recorder.message(), "Opened clip folder");
                click(&mut app, 1100., 450.);
            }
        }
        let recorder = &mut app.recorder;
        recorder.command(true);
        assert_eq!(recorder.status, "Session ended");
        assert!(!recorder.title().is_empty());
        assert!(shortcut.available());
        assert_eq!(recorder.saved, 1);
        assert!(recorder.latest_path().unwrap().is_file());
        assert!(recorder.latest.starts_with("Vesper-"));
        let report: serde_json::Value =
            serde_json::from_slice(&fs::read(recorder.folder().join("replay.json")).unwrap())
                .unwrap();
        assert_eq!(report["fps"], 60);
        assert_eq!(report["history"], 15);
        assert_eq!(report["mbps"], 25);
        assert_eq!(report["clips"][0]["tracks"], serde_json::json!(["Game"]));
        assert!(!recorder.folder().join(&recorder.latest).exists());
        unsafe {
            DestroyWindow(owner);
        }
        assert!(counter.wait().unwrap().success());
    }
}
