//! M1 only. Keep the in-memory demo alive while the native window is hidden.
use std::mem::size_of;
use std::ptr::null_mut;
use windows_sys::Win32::{
    Foundation::*,
    UI::{Shell::*, WindowsAndMessaging::*},
};
const RESTORE: u32 = WM_APP + 41;
pub struct Tray(HWND);
fn data(hwnd: HWND) -> NOTIFYICONDATAW {
    // NOTIFYICONDATAW is a Win32 POD with zero defaults.
    let mut d: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    d.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    d.hWnd = hwnd;
    d.uID = 1;
    d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    d.uCallbackMessage = RESTORE;
    d.hIcon = unsafe { LoadIconW(null_mut(), IDI_APPLICATION) };
    for (p, c) in d
        .szTip
        .iter_mut()
        .zip("Vesper demo · Click to restore".encode_utf16())
    {
        *p = c;
    }
    d
}
unsafe extern "system" fn callback(
    h: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    // Only installed on the UI thread for our own HWND.
    unsafe {
        if msg == RESTORE && matches!(l as u32, WM_LBUTTONUP | WM_RBUTTONUP) {
            Shell_NotifyIconW(NIM_DELETE, &data(h));
            ShowWindow(h, SW_RESTORE);
            SetForegroundWindow(h);
            return 0;
        }
        if msg == WM_NCDESTROY {
            Shell_NotifyIconW(NIM_DELETE, &data(h));
            RemoveWindowSubclass(h, Some(callback), id);
        }
        DefSubclassProc(h, msg, w, l)
    }
}
impl Tray {
    pub fn new(frame: &eframe::Frame) -> Option<Self> {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let RawWindowHandle::Win32(win) = frame.window_handle().ok()?.as_raw() else {
            return None;
        };
        let h = win.hwnd.get() as HWND;
        (unsafe { SetWindowSubclass(h, Some(callback), 1, 0) } != 0).then_some(Self(h))
    }
    pub fn hide(&self) -> bool {
        unsafe {
            if Shell_NotifyIconW(NIM_ADD, &data(self.0)) == 0 {
                return false;
            }
            ShowWindow(self.0, SW_HIDE);
            true
        }
    }
}
