//! M1 session owner. While the view is closed only the demo state and
//! a blocking Win32 message loop remain. No files or listening IPC endpoint.
use super::App;
use std::{
    ffi::OsString,
    io::{self, Read, Write},
    mem::{size_of, zeroed},
    os::windows::ffi::OsStringExt,
    process::{Command, Stdio},
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        System::{LibraryLoader::GetModuleHandleW, Threading::*},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    w,
};

const RESTORE: u32 = WM_APP + 41;
const SHOW_MENU: u32 = WM_APP + 42;
const CLASS: *const u16 = w!("VesperDemoTray");
pub struct Session {
    pub data: Vec<u8>,
    pub started: Instant,
    pub measure: bool,
}

impl Session {
    pub fn read() -> io::Result<Self> {
        let mut pipe = io::stdin().lock();
        let mut elapsed = [0; 8];
        pipe.read_exact(&mut elapsed)?;
        let started = Instant::now()
            .checked_sub(Duration::from_millis(u64::from_le_bytes(elapsed)))
            .ok_or(io::ErrorKind::InvalidData)?;
        let mut data = Vec::new();
        pipe.read_to_end(&mut data)?;
        Ok(Self {
            data,
            started,
            measure: measuring(),
        })
    }
}

/// Start with plain settings when a saved one causes trouble.
pub fn safe_mode() -> bool {
    std::env::args_os().any(|arg| arg == "--safe-mode")
}

fn measuring() -> bool {
    std::env::args_os().any(|arg| arg == "--measure-draws")
}

pub fn report_draws(frame: &eframe::Frame, count: usize, page: usize) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    if let Ok(handle) = frame.window_handle()
        && let RawWindowHandle::Win32(win) = handle.as_raw()
    {
        // Numeric test counter only. No handle is owned by the property.
        unsafe {
            SetPropW(
                win.hwnd.get() as HWND,
                w!("VesperDemoDraws"),
                count as HANDLE,
            );
            SetPropW(
                win.hwnd.get() as HWND,
                w!("VesperPage"),
                (page + 1) as HANDLE,
            );
        }
    }
}

pub fn run() -> io::Result<()> {
    let exe = std::env::current_exe()?;
    let start = Instant::now();
    let mut snapshot = Vec::new();
    let mut command = Command::new(exe);
    command
        .arg("--demo-view")
        .env("VESPER_TRAY_PID", std::process::id().to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    if measuring() {
        command.arg("--measure-draws");
    }
    if safe_mode() {
        command.arg("--safe-mode");
    }
    let hidden = std::env::args_os().any(|arg| arg == "--tray");
    if !measuring() && !safe_mode() && wake_other(!hidden) {
        return Ok(());
    }
    let tray = Tray::register()?;
    if hidden {
        // Started with Windows. No window opens until someone asks for it.
        let mut state = App::new(&eframe::egui::Context::default());
        state.load_saved();
        state.recorder.destination = Some(crate::library::root());
        if state.recorder.advanced.begin {
            state.recorder.begin(false);
        }
        if !tray.wait_for_restore(&mut state, 60)? {
            state.recorder.command(true);
            return Ok(());
        }
        snapshot = serde_json::to_vec(&state)?;
    }
    loop {
        let mut child = command.spawn()?;
        {
            let mut pipe = child.stdin.take().unwrap();
            pipe.write_all(&(start.elapsed().as_millis() as u64).to_le_bytes())?;
            pipe.write_all(&snapshot)?;
        }
        // Drain concurrently with exit so a large library can't fill the pipe.
        let result = child.wait_with_output()?;
        if !result.status.success() {
            return Err(io::Error::other("Vesper view failed"));
        }
        if result.stdout.is_empty() {
            return Ok(()); // Explicit Quit
        }
        let mut state: App = serde_json::from_slice(&result.stdout)?;
        state.start = start;
        if !tray.wait_for_restore(&mut state, 0)? {
            state.recorder.command(true);
            return Ok(());
        }
        snapshot = serde_json::to_vec(&state)?;
    }
}

/// The program that a window belongs to.
fn owner(hwnd: HWND) -> Option<(u32, OsString)> {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let mut name = [0; 1024];
        let mut size = name.len() as u32;
        let found = QueryFullProcessImageNameW(process, 0, name.as_mut_ptr(), &mut size) != 0;
        CloseHandle(process);
        found.then(|| (pid, OsString::from_wide(&name[..size as usize])))
    }
}

/// Bring up the Vesper that already runs, if there is one. Two would
/// compete for the same shortcuts.
fn wake_other(show: bool) -> bool {
    let Ok(own) = std::env::current_exe() else {
        return false;
    };
    unsafe {
        for (class, name) in [(CLASS, null()), (null(), w!("Vesper"))] {
            let mut hwnd = null_mut();
            loop {
                hwnd = FindWindowExW(null_mut(), hwnd, class, name);
                if hwnd.is_null() {
                    break;
                }
                let Some((pid, exe)) = owner(hwnd) else {
                    continue;
                };
                // Measurements and tests mark their windows. Leave them alone.
                if !own.as_os_str().eq_ignore_ascii_case(&exe)
                    || (class.is_null()
                        && (IsWindowVisible(hwnd) == 0
                            || !GetPropW(hwnd, w!("VesperDemoDraws")).is_null()))
                {
                    continue;
                }
                if show {
                    AllowSetForegroundWindow(pid);
                    if class.is_null() {
                        if IsIconic(hwnd) != 0 {
                            ShowWindow(hwnd, SW_RESTORE);
                        }
                        SetForegroundWindow(hwnd);
                    } else {
                        PostMessageW(hwnd, RESTORE, 1, WM_LBUTTONUP as LPARAM);
                    }
                }
                return true;
            }
        }
        false
    }
}

struct Tray(HINSTANCE);
impl Tray {
    fn register() -> io::Result<Self> {
        // A normal hidden top-level window can receive TaskbarCreated.
        unsafe {
            let h = GetModuleHandleW(null_mut());
            let class = WNDCLASSW {
                lpfnWndProc: Some(callback),
                hInstance: h,
                lpszClassName: CLASS,
                ..zeroed()
            };
            if RegisterClassW(&class) == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(Self(h))
        }
    }

    /// The taskbar may not be there yet when Windows starts, so try for a while.
    fn wait_for_restore(&self, state: &mut App, tries: u32) -> io::Result<bool> {
        unsafe {
            let hwnd = CreateWindowExW(
                0,
                CLASS,
                w!("Vesper demo tray"),
                0,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                self.0,
                null_mut(),
            );
            if hwnd.is_null() {
                return Err(io::Error::last_os_error());
            }
            let icon = data(hwnd);
            let restart = RegisterWindowMessageW(w!("TaskbarCreated"));
            // Restore immediately if Explorer cannot display the icon.
            let mut restore = Ok(true);
            let mut shown = Shell_NotifyIconW(NIM_ADD, &icon) != 0;
            for _ in 0..tries {
                if shown {
                    break;
                }
                std::thread::sleep(Duration::from_millis(500));
                shown = Shell_NotifyIconW(NIM_ADD, &icon) != 0;
            }
            if shown {
                let mut msg = zeroed();
                loop {
                    match GetMessageW(&mut msg, null_mut(), 0, 0) {
                        -1 => {
                            restore = Err(io::Error::last_os_error());
                            break;
                        }
                        0 => {
                            restore = Ok(msg.wParam != 0);
                            break;
                        }
                        _ => {}
                    }
                    if restart != 0
                        && msg.message == restart
                        && Shell_NotifyIconW(NIM_ADD, &icon) == 0
                    {
                        break;
                    }
                    if msg.hwnd == hwnd && msg.message == SHOW_MENU {
                        state.recorder.poll();
                        let warned = at_stake(state).is_some();
                        let choice = match Menu::new(state) {
                            Ok(menu) => menu.show(hwnd),
                            Err(_) => break, // Restore if Windows cannot create a menu.
                        };
                        match act(state, choice) {
                            Outcome::Stay => continue,
                            Outcome::Open => break,
                            Outcome::Quit => {
                                // Capture may have started by itself while the
                                // menu was open. Ask again, with the warning.
                                state.recorder.poll();
                                if !warned && at_stake(state).is_some() {
                                    PostMessageW(hwnd, SHOW_MENU, 0, 0);
                                    continue;
                                }
                                restore = Ok(false);
                                break;
                            }
                        }
                    }
                    DispatchMessageW(&msg);
                }
                Shell_NotifyIconW(NIM_DELETE, &icon);
            }
            DestroyWindow(hwnd);
            restore
        }
    }
}

unsafe extern "system" fn callback(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if msg == RESTORE && w == 1 {
            if l as u32 == WM_LBUTTONUP {
                PostQuitMessage(1);
            } else if l as u32 == WM_RBUTTONUP {
                // Handle selection outside the window procedure so the menu's
                // nested message loop never borrows the session reentrantly.
                PostMessageW(h, SHOW_MENU, 0, 0);
            }
            return 0;
        }
        DefWindowProcW(h, msg, w, l)
    }
}

fn data(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut d: NOTIFYICONDATAW = unsafe { zeroed() };
    d.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    d.hWnd = hwnd;
    d.uID = 1;
    d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    d.uCallbackMessage = RESTORE;
    // Shared icon resource 1, generated from the same mark as the viewport.
    d.hIcon = unsafe {
        LoadIconW(
            GetModuleHandleW(null_mut()),
            std::ptr::without_provenance(1),
        )
    };
    for (p, c) in d
        .szTip
        .iter_mut()
        .zip("Vesper · Click to restore · Right-click for options".encode_utf16())
    {
        *p = c;
    }
    d
}

const OPEN: i32 = 1;
const SAVE: i32 = 2;
const REPLAY: i32 = 3;
const STOP: i32 = 4;
const LIBRARY: i32 = 5;
const CAPTURE: i32 = 6;
const SETTINGS: i32 = 7;
const QUIT: i32 = 8;
const STOP_FILE: i32 = 9;
const PAUSE_FILE: i32 = 10;
const SPLIT_FILE: i32 = 11;
const START_FILE: i32 = 12;
const SWITCH_REPLAY: i32 = 13;
const BEGIN: i32 = 14;
const KEEP: i32 = 15;

/// What quitting now would end or lose. None when it does no harm.
fn at_stake(state: &App) -> Option<&'static str> {
    let recorder = &state.recorder;
    if recorder.active && recorder.recording {
        Some("Still recording. Quitting stops it and saves the file.")
    } else if recorder.active && recorder.buffering() {
        Some("Replay is on. Quitting stops it and drops unsaved history.")
    } else if recorder.active {
        Some("Capture is on. Quitting stops it and any live stream.")
    } else if state.recording {
        Some("The demo is recording. Quitting stops it.")
    } else if state.draft.is_some() {
        Some("An overlay edit is open. Quitting discards it.")
    } else {
        None
    }
}

#[derive(Debug, PartialEq)]
enum Outcome {
    Stay,
    Open,
    Quit,
}

fn act(state: &mut App, choice: i32) -> Outcome {
    match choice {
        OPEN => return Outcome::Open,
        QUIT => return Outcome::Quit,
        PAUSE_FILE => state.recorder.toggle_pause(),
        SPLIT_FILE => state.recorder.split_file(),
        START_FILE => state.recorder.set_recording(true),
        SWITCH_REPLAY => state.recorder.set_replay(state.recorder.replay_off),
        STOP_FILE if state.recorder.active => state.recorder.set_recording(false),
        STOP if state.recorder.active => state.recorder.command(true),
        SAVE if state.recorder.active => state.recorder.command(false),
        BEGIN if !state.recorder.active => state.recorder.begin(false),
        REPLAY => state.toggle(),
        STOP if state.recording => {
            state.recording = false;
            state.notice = "Demo stopped".into();
        }
        SAVE | LIBRARY | CAPTURE | SETTINGS if state.draft.is_none() => {
            match choice {
                SAVE => {
                    state.go(1);
                    state.save();
                }
                LIBRARY => state.go(1),
                CAPTURE => state.go(2),
                _ => state.settings = true,
            }
            return Outcome::Open;
        }
        _ => {} // Escape, outside click, or unavailable command.
    }
    Outcome::Stay
}

struct Menu(HMENU);

impl Menu {
    fn new(state: &App) -> io::Result<Self> {
        let handle = unsafe { CreatePopupMenu() };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let menu = Self(handle);
        let nav = state.draft.is_none();
        menu.add(
            OPEN,
            if nav {
                "&Open Vesper"
            } else {
                "&Resume overlay edit"
            },
            true,
        )?;
        menu.separator()?;
        if state.recorder.active {
            menu.add(SAVE, "&Save replay", state.recorder.buffering())?;
            if state.recorder.recording {
                menu.add(
                    PAUSE_FILE,
                    if state.recorder.paused {
                        "Resume recording"
                    } else {
                        "Pause recording"
                    },
                    true,
                )?;
                menu.add(SPLIT_FILE, "Split recording", !state.recorder.paused)?;
                let off = state.recorder.replay_off;
                menu.add(
                    STOP_FILE,
                    if off {
                        "Stop &recording · End session"
                    } else {
                        "Stop &recording · Keep replay"
                    },
                    true,
                )?;
                menu.add(
                    SWITCH_REPLAY,
                    if off {
                        "Start replay"
                    } else {
                        "Stop replay · Keep recording"
                    },
                    true,
                )?;
            } else if state.recorder.armed {
                menu.add(
                    START_FILE,
                    &format!("Record to disk · {}", state.recorder.timer_label()),
                    true,
                )?;
            }
            menu.add(STOP, "S&top capture", true)?;
        } else if state.recorder.destination.is_some() {
            menu.add(BEGIN, "Start &replay", state.recorder.ready())?;
        }
        if state.recording && !state.recorder.active {
            menu.add(STOP, "S&top demo recording", true)?;
        }
        menu.separator()?;
        menu.add(LIBRARY, "&Library", nav)?;
        menu.add(CAPTURE, "&Capture", nav)?;
        menu.add(SETTINGS, "S&ettings", nav)?;
        menu.separator()?;
        if let Some(warning) = at_stake(state) {
            // The question opens beside Quit. A message box could end up
            // behind other windows.
            let confirm = Self(unsafe { CreatePopupMenu() });
            confirm.add(0, warning, false)?;
            confirm.separator()?;
            confirm.add(QUIT, "&Stop and quit", true)?;
            confirm.add(KEEP, "&Keep Vesper running", true)?;
            menu.nest("&Quit Vesper", confirm)?;
        } else {
            menu.add(QUIT, "&Quit Vesper", true)?;
        }
        unsafe {
            SetMenuDefaultItem(handle, OPEN as u32, 0);
        }
        Ok(menu)
    }
    fn add(&self, id: i32, label: &str, enabled: bool) -> io::Result<()> {
        let text: Vec<u16> = label.encode_utf16().chain([0]).collect();
        let flags = if enabled {
            MF_STRING
        } else {
            MF_STRING | MF_GRAYED
        };
        if unsafe { AppendMenuW(self.0, flags, id as usize, text.as_ptr()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
    /// Open `inner` from an entry of this menu, which then owns it.
    fn nest(&self, label: &str, inner: Self) -> io::Result<()> {
        let text: Vec<u16> = label.encode_utf16().chain([0]).collect();
        let flags = MF_STRING | MF_POPUP;
        if unsafe { AppendMenuW(self.0, flags, inner.0 as usize, text.as_ptr()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        std::mem::forget(inner);
        Ok(())
    }
    fn separator(&self) -> io::Result<()> {
        if unsafe { AppendMenuW(self.0, MF_SEPARATOR, 0, std::ptr::null()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
    fn show(&self, hwnd: HWND) -> i32 {
        unsafe {
            let mut pos = POINT { x: 0, y: 0 };
            if GetCursorPos(&mut pos) == 0 {
                return 0;
            }
            SetForegroundWindow(hwnd);
            let choice = TrackPopupMenu(
                self.0,
                TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN | TPM_RIGHTALIGN,
                pos.x,
                pos.y,
                0,
                hwnd,
                std::ptr::null(),
            );
            PostMessageW(hwnd, WM_NULL, 0, 0);
            choice
        }
    }
}

impl Drop for Menu {
    fn drop(&mut self) {
        unsafe {
            DestroyMenu(self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Output;
    use eframe::egui::Context;

    #[test]
    fn tray_changes_survive_restore_and_dismiss_does_nothing() {
        let ctx = Context::default();
        let mut app = App::new(&ctx);
        app.start -= Duration::from_secs(5);
        app.recording = true;
        assert_eq!(act(&mut app, 0), Outcome::Stay);
        assert_eq!(act(&mut app, QUIT), Outcome::Quit);
        assert_eq!(act(&mut app, KEEP), Outcome::Stay);
        assert!(app.recording && app.demo.enabled);
        assert_eq!(act(&mut app, STOP), Outcome::Stay);
        assert!(!app.recording);
        assert_eq!(act(&mut app, SAVE), Outcome::Open);
        let snapshot = serde_json::to_vec(&app).unwrap();
        let mut view = App::new(&ctx)
            .restore(&snapshot, Duration::from_secs(6))
            .unwrap();
        assert_eq!(view.tab, 1);
        assert_eq!(view.demo.clips.len(), 1);
        assert_eq!(act(&mut view, REPLAY), Outcome::Stay);
        assert!(!view.demo.enabled);
        assert_eq!(act(&mut view, REPLAY), Outcome::Stay);
        assert!(view.demo.enabled);
        assert_eq!(act(&mut view, SETTINGS), Outcome::Open);
        assert!(view.settings);
        assert_eq!(act(&mut view, CAPTURE), Outcome::Open);
        assert!(!view.settings);
        assert_eq!(view.tab, 2);
        assert_eq!(act(&mut view, LIBRARY), Outcome::Open);
        assert_eq!(view.tab, 1);
    }

    #[test]
    fn quitting_asks_inside_the_menu_only_when_something_would_stop() {
        // The entries of the submenu behind Quit, if it has one.
        let confirm = |app: &App| unsafe {
            let menu = Menu::new(app).unwrap();
            let inner = GetSubMenu(menu.0, GetMenuItemCount(menu.0) - 1);
            (!inner.is_null()).then(|| {
                let last = GetMenuItemCount(inner);
                (0..last)
                    .map(|i| {
                        (
                            GetMenuItemID(inner, i) as i32,
                            GetMenuState(inner, i as u32, MF_BYPOSITION) & MF_GRAYED != 0,
                        )
                    })
                    .collect::<Vec<_>>()
            })
        };
        let mut app = App::new(&Context::default());
        app.recording = false;
        assert_eq!(at_stake(&app), None);
        assert_eq!(confirm(&app), None);
        for (recording, armed) in [(true, true), (false, true), (false, false)] {
            app.recorder.active = true;
            app.recorder.recording = recording;
            app.recorder.armed = armed;
            let entries = confirm(&app).unwrap();
            assert!(entries[0].1, "the warning can't be clicked");
            assert_eq!(entries[2..], [(QUIT, false), (KEEP, false)]);
        }
        app.recorder.recording = true;
        assert!(at_stake(&app).unwrap().contains("saves the file"));
        assert_eq!(act(&mut app, KEEP), Outcome::Stay);
        assert!(app.recorder.active);
    }

    #[test]
    fn tray_does_not_discard_drafts() {
        let mut app = App::new(&Context::default());
        app.draft = Some(app.demo.edit(Output::Live));
        for command in [SAVE, LIBRARY, CAPTURE, SETTINGS] {
            assert_eq!(act(&mut app, command), Outcome::Stay);
        }
        assert_eq!(act(&mut app, OPEN), Outcome::Open);
        assert_eq!(app.draft.unwrap().output, Output::Live);
    }
}
