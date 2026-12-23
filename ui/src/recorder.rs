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

#[derive(Clone, PartialEq)]
struct Window {
    handle: usize,
    pid: u32,
    born: u64,
    label: String,
    title: String,
}

fn identify(hwnd: HWND) -> Option<Window> {
    unsafe {
        let mut pid = 0;
        if IsWindowVisible(hwnd) == 0
            || IsIconic(hwnd) != 0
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
        Some(Window {
            handle: hwnd as usize,
            pid,
            born,
            label,
            title: title.replace(['\n', '\r'], " "),
        })
    }
}

fn windows() -> Vec<Window> {
    unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> i32 {
        if let Some(w) = identify(hwnd) {
            unsafe {
                (*(data as *mut Vec<Window>)).push(w);
            }
        }
        1
    }
    let mut result: Vec<Window> = vec![];
    unsafe {
        EnumWindows(Some(visit), (&mut result as *mut Vec<Window>) as LPARAM);
    }
    result
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_owned()
}
fn nonce() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Routes([bool; 3]);
impl Default for Routes {
    fn default() -> Self {
        Self([true, false, false])
    }
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct Recorder {
    routes: Routes,
    #[serde(skip)]
    levels: [i16; 3],
    pub hotkey: hotkey::Hotkey,
    #[serde(skip)]
    pub editor: hotkey::Editor,
    identity: Option<(usize, u32, u64)>,
    pub open: bool,
    pub active: bool,
    pub armed: bool,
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
}

impl Recorder {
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
        let width = (area.width() - 16.) / 3.;
        for (i, name) in TRACKS.iter().enumerate() {
            let x = area.left() + (width + 8.) * i as f32;
            let enabled = self.routes.0[i];
            let level = self.levels[i];
            if self.active {
                let state = if !enabled {
                    "Off"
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
                for k in 0..25 {
                    let on =
                        enabled && level > 0 && (k as f32) < 25. * (level as f32 / 100.).sqrt();
                    ui.painter().rect_filled(
                        rect(
                            x + k as f32 * width / 25.,
                            area.top() + 40.,
                            width / 25. - 3.,
                            12.,
                        ),
                        2,
                        if on { WHITE } else { LINE },
                    );
                }
            } else if button(
                ui,
                rect(x, area.top(), width, 39.),
                format!("{name}  {}", if enabled { "On" } else { "Off" }),
                enabled,
            ) {
                self.routes.0[i] = !enabled;
            }
        }
    }
    pub fn title(&self) -> &str {
        if self.active && self.armed {
            self.chosen.as_ref().map_or("", |w| w.title.trim())
        } else {
            ""
        }
    }
    pub fn latest_path(&self) -> Option<PathBuf> {
        (self.saved > 0 && valid_clip(&self.latest)).then(|| self.clip_folder().join(&self.latest))
    }
    fn clip_folder(&self) -> PathBuf {
        self.output.clone().unwrap_or_else(|| self.folder())
    }
    fn folder(&self) -> PathBuf {
        root().join("runs").join(format!("window-{}", self.id))
    }
    pub fn refresh(&mut self) {
        self.targets = windows();
        self.chosen = None;
        self.page = 0;
    }
    fn start(&mut self) -> io::Result<()> {
        if self.active {
            return Err(io::Error::other("Already running"));
        }
        let target = self
            .chosen
            .as_ref()
            .ok_or_else(|| io::Error::other("Select a window"))?;
        if identify(target.handle as HWND).as_ref() != Some(target) {
            return Err(io::Error::other("Window changed"));
        }
        let python = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default())
            .join(r"Python\pythoncore-3.12-64\python.exe");
        let base = root();
        let id = nonce();
        let name = format!("window-{id}");
        let mut command = Command::new(python);
        command.env_remove("VESPER_CLIP_DIR");
        if let Some(dir) = &self.destination {
            super::library::check_folder(dir)
                .map_err(|_| io::Error::other("Check the folder in Library."))?;
            command.env("VESPER_CLIP_DIR", dir);
        }
        fs::create_dir_all(base.join("runs"))?;
        fs::create_dir(base.join("runs").join(&name))?;
        let mut child = command
            .env("VESPER_AUDIO", self.audio_label().replace(" + ", ","))
            .env("VESPER_CLIP_KEY", self.hotkey.0.to_string())
            .current_dir(&base)
            .creation_flags(CREATE_NO_WINDOW)
            .args([
                "-B",
                "lab/selected.py",
                &name,
                &target.handle.to_string(),
                &target.pid.to_string(),
                &target.born.to_string(),
                "--owner",
                &std::env::var("VESPER_TRAY_PID")
                    .unwrap_or_else(|_| std::process::id().to_string()),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        self.identity = Some((target.handle, target.pid, target.born));
        self.output = self.destination.clone();
        self.worker = child.id();
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        self.id = id;
        self.status = "Starting window replay…".into();
        self.active = true;
        self.levels = [-2; 3];
        self.armed = false;
        self.saved = 0;
        self.latest.clear();
        self.targets.clear();
        Ok(())
    }
    pub fn command(&mut self, stop: bool) {
        if !self.active || (!stop && !self.armed) {
            return;
        }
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
        self.status = if !sent && (!stop || fs::write(self.folder().join("stop"), []).is_err()) {
            "Command unavailable. Check capture."
        } else if stop {
            "Stopping…"
        } else {
            "Save requested…"
        }
        .into();
    }
    pub fn poll(&mut self) {
        if !self.active {
            return;
        }
        if let Some((hwnd, pid, born)) = self.identity {
            self.chosen = identify(hwnd as HWND).filter(|w| w.pid == pid && w.born == born);
        }
        let folder = self.folder();
        if let Ok(meters) = fs::read_to_string(folder.join("levels")) {
            for (level, value) in self.levels.iter_mut().zip(meters.split_whitespace()) {
                *level = value.parse::<i16>().unwrap_or(-1).clamp(-2, 100);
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
                "armed" => {
                    self.armed = true;
                    self.status = "Buffering selected window".into();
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
                    self.chosen = None;
                    self.status = if event == "ended" {
                        "Session ended"
                    } else {
                        reason
                    }
                    .into();
                }
                "request accepted" => self.status = "Saving replay…".into(),
                "request busy" => self.status = "Writer busy. Try again.".into(),
                "save-failed" => self.status = "Save failed. Replay still running.".into(),
                "low-space" => self.status = "Free up disk space, then save again.".into(),
                s if s.starts_with("request ") => self.status = "Save declined. Try again.".into(),
                s if s.starts_with("ready ") => {
                    let file = &s[6..];
                    if valid_clip(file) {
                        if !log.starts_with("live ") {
                            count += 1;
                        }
                        self.latest = file.into();
                        self.status = "Replay saved to Library".into();
                    }
                }
                _ => {}
            }
        }
        self.saved = count;
    }
    pub fn tick(&mut self, ctx: &Context) {
        if let Some((when, _)) = &self.feedback {
            if when.elapsed() > Duration::from_secs(5) {
                self.feedback = None;
            } else {
                ctx.request_repaint_after(Duration::from_millis(300));
            }
        }
        if self.active {
            if self
                .last_read
                .is_none_or(|t| t.elapsed() >= Duration::from_millis(180))
            {
                self.poll();
                self.last_read = Some(Instant::now());
            }
            ctx.request_repaint_after(Duration::from_millis(200));
        }
    }
    pub fn show(&mut self, ui: &mut Ui) {
        let (dx, dy) = extra(ui);
        let x = 944. + dx;
        panel(ui, rect(24., 86., 872. + dx, 694. + dy));
        panel(ui, rect(916. + dx, 86., 460., 694. + dy));
        text(
            ui,
            54.,
            134.,
            if self.active {
                "Capture preview"
            } else {
                "Game window"
            },
            29.,
            WHITE,
        );
        if self.active {
            right(ui, 860. + dx, 134., short(self.title(), 32), 21., WHITE);
        }
        text(
            ui,
            54.,
            182.,
            if self.active {
                "Only the selected window and enabled audio sources are captured."
            } else {
                "Choose one visible window. Capture starts only when you press Start."
            },
            19.,
            MUTED,
        );
        if !self.active {
            if button(ui, rect(710. + dx, 112., 152., 42.), "Refresh", false) {
                self.refresh();
            }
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
            for (i, w) in self.targets.iter().skip(self.page * 7).take(7).enumerate() {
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
                    self.chosen = Some(w.clone());
                    self.status = "Window selected".into();
                }
            }
            if self.page > 0 && button(ui, rect(52., 706. + dy, 135., 43.), "Previous", false) {
                self.chosen = None;
                self.page -= 1;
            }
            if (self.page + 1) * 7 < self.targets.len()
                && button(ui, rect(725. + dx, 706. + dy, 135., 43.), "Next", false)
            {
                self.chosen = None;
                self.page += 1;
            }
        } else {
            text(
                ui,
                54.,
                270.,
                if self.armed {
                    "Replay buffer active"
                } else {
                    ""
                },
                25.,
                WHITE,
            );
            text(
                ui,
                54.,
                348.,
                format!(
                    "{} saves the last minute plus keyframe alignment.",
                    self.hotkey.label()
                ),
                20.,
                MUTED,
            );
            text(
                ui,
                54.,
                391.,
                "Keep the game visible and at the same size while capturing.",
                20.,
                MUTED,
            );
            text(
                ui,
                54.,
                434.,
                "Closing to tray keeps this session running.",
                20.,
                MUTED,
            );
            self.audio_panel(ui, rect(54., 626. + dy, 790. + dx, 62.));
            if self.armed
                && draw_button(
                    ui,
                    rect(54., 525., 385., 60.),
                    "Save replay".into(),
                    false,
                    Some(self.hotkey.label()),
                )
            {
                self.command(false);
            }
        }
        text(ui, x, 135., "Window replay", 26., WHITE);
        text(ui, x, 193., "1080p   /   120 fps   /   NVENC", 19., WHITE);
        text(ui, x, 232., "60 s history   /   Until stopped", 18., MUTED);
        if self.active {
            text(ui, x, 271., self.audio_label(), 18., MUTED);
        } else {
            self.audio_panel(ui, rect(x, 250., 402., 42.));
        }
        text(
            ui,
            x,
            343.,
            if self.status.is_empty() {
                "Select a window"
            } else {
                &self.status
            },
            18.,
            WHITE,
        );
        if self.active {
            if button(ui, rect(x, 384., 402., 52.), "Stop capture", true) {
                self.command(true);
            }
        } else if self.chosen.is_some()
            && button(ui, rect(x, 384., 402., 52.), "Start window replay", true)
            && let Err(error) = self.start()
        {
            self.status = if error.kind() == io::ErrorKind::Other {
                error.to_string()
            } else {
                "Cannot start. Refresh or check tools.".into()
            };
        }
        text(
            ui,
            x,
            503.,
            format!("Saved clips    {}", self.saved),
            19.,
            WHITE,
        );
        if self.saved > 0 {
            if button(ui, rect(x, 540., 402., 45.), "Play latest clip", false) {
                self.open_file(true);
            }
            if button(ui, rect(x, 599., 402., 45.), "Open clip folder", false) {
                self.open_file(false);
            }
            if let Some((_, feedback)) = &self.feedback {
                text(ui, x, 671., feedback, 16., MUTED);
            }
        }
        if !self.active
            && button(
                ui,
                rect(x, 294., 402., 32.),
                format!("Clip shortcut    {}    ·    Change", self.hotkey.label()),
                false,
            )
        {
            self.editor.begin();
        }
        if !self.active
            && button(
                ui,
                rect(x, 704. + dy, 402., 43.),
                "Back to demo controls",
                false,
            )
        {
            self.open = false;
        }
    }
    pub fn message(&self) -> &str {
        self.feedback.as_ref().map_or(&self.status, |(_, s)| s)
    }
    fn open_file(&mut self, play: bool) {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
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
            let wide: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
            let result = unsafe {
                ShellExecuteW(
                    std::ptr::null_mut(),
                    windows_sys::w!("open"),
                    wide.as_ptr(),
                    std::ptr::null(),
                    std::ptr::null(),
                    SW_SHOWNORMAL,
                )
            } as isize;
            if result <= 32 {
                format!("Folder open failed ({result})")
            } else {
                "Opened clip folder".into()
            }
        };
        self.feedback = Some((Instant::now(), message));
    }
    pub fn dialog(&mut self, ctx: &Context) {
        let dialog = Modal::new(Id::new("window-controls"))
            .frame(
                Frame::popup(&ctx.style())
                    .corner_radius(18)
                    .inner_margin(24)
                    .fill(Color32::from_gray(25)),
            )
            .show(ctx, |ui| {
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
                if self.armed && action(ui, &format!("Save replay    {}", self.hotkey.label())) {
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
                if self.active && action(ui, "Stop capture") {
                    self.command(true);
                    self.controls = false;
                }
                if action(ui, "Close") {
                    self.controls = false;
                }
            });
        if dialog.should_close() {
            self.controls = false;
        }
    }
}
pub(super) fn valid_clip(file: &str) -> bool {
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
        });
        assert!(recorder.title().is_empty());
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
    fn no_target_cannot_arm_or_publish() {
        let mut recorder = Recorder::default();
        assert!(recorder.start().is_err());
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
        click(&mut app, 1200., 680.);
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
        assert!(app.recorder.start().is_err());
        target.born -= 1;
        app.recorder.chosen = None;
        app.recorder.targets = vec![target];
        click(&mut app, 250., 247.);
        assert_eq!(app.recorder.chosen.as_ref().unwrap().pid, counter.id());
        assert!(!app.recorder.active);
        assert!(app.name().is_empty());
        let shortcut = hotkey::Hotkey::parse(Key::F9, Modifiers::CTRL | Modifiers::SHIFT).unwrap();
        assert!(shortcut.available());
        app.recorder.hotkey = shortcut;
        app.recorder.destination = Some(
            root()
                .join("runs")
                .join(format!("test library ü {}", nonce())),
        );
        fs::create_dir(app.recorder.destination.as_ref().unwrap()).unwrap();
        click(&mut app, 1100., 407.);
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
                app.recorder.poll();
                assert_eq!(title, app.name());
                assert_eq!(app.shortcut(), shortcut);
                click(&mut app, 172., 552.);
                requested = true;
            }
            if app.recorder.saved > 0 && app.recorder.armed {
                click(&mut app, 1250., 833.);
                assert!(app.recorder.controls);
                app.recorder.controls = false;
                click(&mut app, 1100., 562.);
                assert_eq!(
                    app.recorder.play.take().unwrap(),
                    app.recorder.latest_path().unwrap()
                );
                click(&mut app, 1100., 620.);
                assert_eq!(app.recorder.message(), "Opened clip folder");
                click(&mut app, 1100., 407.);
            }
        }
        let recorder = &mut app.recorder;
        recorder.command(true);
        assert_eq!(recorder.status, "Session ended");
        assert!(recorder.title().is_empty());
        assert!(shortcut.available());
        assert_eq!(recorder.saved, 1);
        assert!(recorder.latest_path().unwrap().is_file());
        assert!(recorder.latest.starts_with("Vesper-"));
        let report: serde_json::Value =
            serde_json::from_slice(&fs::read(recorder.folder().join("replay.json")).unwrap())
                .unwrap();
        assert_eq!(report["clips"][0]["tracks"], serde_json::json!(["Game"]));
        assert!(!recorder.folder().join(&recorder.latest).exists());
        assert!(counter.wait().unwrap().success());
    }
}
