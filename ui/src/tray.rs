//! M1 session owner. While the view is closed only the serialized demo and
//! a blocking Win32 message loop remain. No files or listening IPC endpoint.
use std::{
    io::{self, Read, Write},
    mem::{size_of, zeroed},
    process::{Command, Stdio},
    ptr::null_mut,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    w,
};

const RESTORE: u32 = WM_APP + 41;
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

fn measuring() -> bool {
    std::env::args_os().any(|arg| arg == "--measure-draws")
}

pub fn report_draws(frame: &eframe::Frame, count: usize) {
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
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    if measuring() {
        command.arg("--measure-draws");
    }
    let tray = Tray::register()?;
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
        snapshot = result.stdout;
        if !tray.wait_for_restore()? {
            return Ok(());
        }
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

    fn wait_for_restore(&self) -> io::Result<bool> {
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
            if Shell_NotifyIconW(NIM_ADD, &icon) != 0 {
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
            } else if l as u32 == WM_RBUTTONUP
                && MessageBoxW(
                    h,
                    w!("Quit Vesper and clear this demo session?"),
                    w!("Vesper"),
                    MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
                ) == IDYES
            {
                PostQuitMessage(0);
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
        .zip("Vesper demo · Click to restore · Right-click to quit".encode_utf16())
    {
        *p = c;
    }
    d
}
