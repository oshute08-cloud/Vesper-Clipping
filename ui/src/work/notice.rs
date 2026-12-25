//! A small note on the screen: "Clip saved". It lets clicks through, never
//! takes the keyboard and is left out of recordings. Off until chosen.
use std::{
    ptr::{null, null_mut},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::{
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow,
                SetThreadDpiAwarenessContext,
            },
            WindowsAndMessaging::*,
        },
    },
    w,
};

const ARRIVE: f32 = 0.2;
const STAY: f32 = 1.7;
const LEAVE: f32 = 0.3;

#[derive(Clone, Copy, PartialEq)]
pub enum Mark {
    Good,
    Live,
    Bad,
}
struct Message {
    text: String,
    mark: Mark,
    count: u64,
}
#[derive(Default)]
struct Shared {
    message: Option<Message>,
    count: u64,
    running: bool,
}
#[derive(Clone, Default)]
pub struct Notice(Arc<Mutex<Shared>>);

impl Notice {
    /// Show a note. A newer one takes the place of one still on screen.
    pub fn show(&self, text: &str, mark: Mark) {
        let mut shared = self.0.lock().unwrap();
        shared.count += 1;
        let count = shared.count;
        shared.message = Some(Message {
            text: text.into(),
            mark,
            count,
        });
        if !std::mem::replace(&mut shared.running, true) {
            let own = self.0.clone();
            thread::spawn(move || {
                // Without a window the message waits for the next one.
                if unsafe { present(&own) }.is_none() {
                    own.lock().unwrap().running = false;
                }
            });
        }
    }
}

/// Shows messages until none is left, then removes the window.
unsafe fn present(shared: &Mutex<Shared>) -> Option<()> {
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let class = w!("VesperNotice");
        let instance = GetModuleHandleW(null());
        let info = WNDCLASSW {
            lpfnWndProc: Some(DefWindowProcW),
            hInstance: instance,
            lpszClassName: class,
            ..std::mem::zeroed()
        };
        RegisterClassW(&info);
        let style =
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
        let hwnd = CreateWindowExW(
            style,
            class,
            w!("Vesper note"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            return None;
        }
        // A note must never end up in a clip.
        let hidden = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) != 0;
        let done = if hidden { run(hwnd, shared) } else { None };
        DestroyWindow(hwnd);
        done
    }
}

unsafe fn run(hwnd: HWND, shared: &Mutex<Shared>) -> Option<()> {
    unsafe {
        let mut card: Option<(Card, u64)> = None;
        let (mut since, mut arrived) = (Instant::now(), 0f32);
        let mut place = POINT { x: 0, y: 0 };
        let mut scale = 1.;
        loop {
            let mut message = std::mem::zeroed();
            while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&message);
            }
            {
                let shared = shared.lock().unwrap();
                let next = shared.message.as_ref()?;
                if card.as_ref().is_none_or(|c| c.1 != next.count) {
                    // On the screen that is in use.
                    let front = GetForegroundWindow();
                    let screen = MonitorFromWindow(front, MONITOR_DEFAULTTOPRIMARY);
                    let mut info: MONITORINFO = std::mem::zeroed();
                    info.cbSize = size_of::<MONITORINFO>() as u32;
                    if GetMonitorInfoW(screen, &mut info) == 0 {
                        return None;
                    }
                    let area = info.rcMonitor;
                    let flags = SWP_NOACTIVATE | SWP_NOSIZE;
                    SetWindowPos(hwnd, HWND_TOPMOST, area.left, area.top, 0, 0, flags);
                    scale = GetDpiForWindow(hwnd).max(96) as f32 / 96.;
                    let new = Card::new(&next.text, next.mark, scale)?;
                    place = POINT {
                        x: area.right - new.width - (22. * scale) as i32,
                        y: area.top + (22. * scale) as i32,
                    };
                    // A note that is already there changes without moving again.
                    arrived = if card.is_some() { ARRIVE } else { 0. };
                    since = Instant::now();
                    card = Some((new, next.count));
                }
            }
            let t = since.elapsed().as_secs_f32() + arrived;
            let (shift, alpha) = pose(t);
            let (now, count) = card.as_ref()?;
            now.show(hwnd, place, (shift * scale) as i32, alpha);
            if t >= ARRIVE + STAY + LEAVE {
                let mut shared = shared.lock().unwrap();
                if shared.count == *count {
                    shared.message = None;
                    shared.running = false;
                    return Some(());
                }
            }
            // Nothing moves while the note rests.
            let resting = (ARRIVE..ARRIVE + STAY).contains(&t);
            thread::sleep(Duration::from_millis(if resting { 60 } else { 8 }));
        }
    }
}
/// How far to the right of its place a note is, and how visible.
fn pose(t: f32) -> (f32, f32) {
    if t < ARRIVE {
        let left = 1. - t / ARRIVE;
        (36. * left.powi(3), 1. - left.powi(2))
    } else {
        let gone = ((t - ARRIVE - STAY) / LEAVE).clamp(0., 1.);
        (12. * gone.powi(2), 1. - gone)
    }
}

/// The picture of one note.
struct Card {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    width: i32,
    height: i32,
}
impl Card {
    unsafe fn new(text: &str, mark: Mark, scale: f32) -> Option<Self> {
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return None;
            }
            let px = |v: f32| (v * scale).round() as i32;
            let font = CreateFontW(
                -px(16.),
                0,
                0,
                0,
                600,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                0,
                0,
                ANTIALIASED_QUALITY as u32,
                0,
                w!("Segoe UI"),
            );
            let usual = SelectObject(dc, font);
            let wide: Vec<u16> = text.encode_utf16().take(60).collect();
            let mut size = SIZE { cx: 0, cy: 0 };
            GetTextExtentPoint32W(dc, wide.as_ptr(), wide.len() as i32, &mut size);
            let (width, height) = (size.cx + px(62.), px(46.));
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                ..std::mem::zeroed()
            };
            let mut bits = null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bitmap.is_null() {
                SelectObject(dc, usual);
                DeleteObject(font);
                DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc, bitmap);
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, 0x00ff_ffff);
            let top = (height - size.cy) / 2;
            TextOutW(dc, px(42.), top, wide.as_ptr(), wide.len() as i32);
            GdiFlush();
            SelectObject(dc, usual);
            DeleteObject(font);
            let pixels =
                std::slice::from_raw_parts_mut(bits.cast::<[u8; 4]>(), (width * height) as usize);
            paint(pixels, width as usize, scale, mark);
            Some(Self {
                dc,
                bitmap,
                old,
                width,
                height,
            })
        }
    }
    unsafe fn show(&self, hwnd: HWND, at: POINT, shift: i32, alpha: f32) {
        let place = POINT {
            x: at.x + shift,
            y: at.y,
        };
        let size = SIZE {
            cx: self.width,
            cy: self.height,
        };
        let from = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: (alpha.clamp(0., 1.) * 255.) as u8,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            UpdateLayeredWindow(
                hwnd,
                null_mut(),
                &place,
                &size,
                self.dc,
                &from,
                0,
                &blend,
                ULW_ALPHA,
            );
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
    }
}
impl Drop for Card {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

/// Dark glass with a bright upper edge, a dot, and the text that is there in
/// white on black.
fn paint(pixels: &mut [[u8; 4]], width: usize, scale: f32, mark: Mark) {
    let height = pixels.len() / width;
    let (w, h) = (width as f32, height as f32);
    let dot = match mark {
        Mark::Good => [255., 255., 255.],
        Mark::Live => [255., 78., 78.],
        Mark::Bad => [255., 176., 64.],
    };
    for (i, pixel) in pixels.iter_mut().enumerate() {
        let (x, y) = ((i % width) as f32 + 0.5, (i / width) as f32 + 0.5);
        let letter = f32::from(pixel[1]) / 255.;
        let radius = h * 0.5 - 0.5;
        let dx = ((x - w * 0.5).abs() - (w * 0.5 - 0.5 - radius)).max(0.);
        let edge = radius - dx.hypot(y - h * 0.5);
        let inside = (edge + 0.5).clamp(0., 1.);
        let rim = (1. - (edge / (1.3 * scale)).clamp(0., 1.)) * (0.62 - 0.44 * y / h);
        let sheen = 0.07 * (1. - y / h).powi(2);
        let away = (x - 25. * scale).hypot(y - h * 0.5);
        let point = (5. * scale - away + 0.5).clamp(0., 1.);
        let glow = 0.3 * (1. - away / (15. * scale)).max(0.).powi(2);
        let light = (rim + sheen).max(letter);
        let alpha = (0.84f32).max(light).max(point);
        // Windows wants blue first, with colours already scaled by alpha.
        for (c, out) in pixel.iter_mut().take(3).enumerate() {
            let tint = dot[2 - c];
            let base = 20. * alpha + 235. * light + tint * glow;
            let value = base * (1. - point) + tint * point;
            *out = (value.min(255. * alpha) * inside) as u8;
        }
        pixel[3] = (alpha * inside * 255.) as u8;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_note_arrives_rests_and_leaves() {
        assert_eq!(pose(0.), (36., 0.));
        assert_eq!(pose(ARRIVE + 0.5), (0., 1.));
        assert!(pose(ARRIVE + STAY + LEAVE).1 < 0.001);
    }
    #[test]
    fn colours_never_exceed_their_alpha() {
        let mut pixels = vec![[0; 4]; 160 * 46];
        pixels[23 * 160 + 80] = [255; 4];
        paint(&mut pixels, 160, 1., Mark::Live);
        assert!(pixels.iter().all(|p| p[..3].iter().all(|c| *c <= p[3])));
        assert_eq!(pixels[0][3], 0);
        assert_eq!(pixels[23 * 160 + 80], [255; 4]);
        assert!(pixels[23 * 160 + 25][2] > 200 && pixels[23 * 160 + 25][0] < 120);
    }
    /// Shows real notes for a few seconds. Run by hand.
    #[test]
    #[ignore]
    fn show_notes() {
        // Notes cannot be captured, so keep a picture of one.
        for (i, mark) in [Mark::Good, Mark::Live].into_iter().enumerate() {
            unsafe {
                let card = Card::new("Clip saved", mark, 2.).unwrap();
                let mut section: DIBSECTION = std::mem::zeroed();
                let size = size_of::<DIBSECTION>() as i32;
                GetObjectW(card.bitmap, size, (&raw mut section).cast());
                let (w, h) = (card.width as usize, card.height as usize);
                let bits = section.dsBm.bmBits.cast::<[u8; 4]>();
                let pixels = std::slice::from_raw_parts(bits, w * h);
                let over = |p: &[u8; 4]| {
                    let back = 120. * (1. - f32::from(p[3]) / 255.);
                    [p[2], p[1], p[0]].map(|c| (f32::from(c) + back) as u8)
                };
                let rgb: Vec<u8> = pixels.iter().flat_map(over).collect();
                let file = format!("../runs/note-{i}.png");
                image::save_buffer(file, &rgb, w as u32, h as u32, image::ColorType::Rgb8).unwrap();
            }
        }
        let notice = Notice::default();
        for (text, mark) in [
            ("Clip saved", Mark::Good),
            ("Recording", Mark::Live),
            ("Could not save", Mark::Bad),
        ] {
            notice.show(text, mark);
            thread::sleep(Duration::from_millis(1200));
            assert!(notice.0.lock().unwrap().running, "no window for the note");
        }
        thread::sleep(Duration::from_millis(3000));
        assert!(!notice.0.lock().unwrap().running);
    }
}
