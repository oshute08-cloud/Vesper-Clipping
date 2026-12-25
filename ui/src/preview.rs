use super::*;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::{self, JoinHandle};
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT, SIZE},
    Graphics::Dwm::*,
    Graphics::Gdi::ClientToScreen,
    UI::WindowsAndMessaging::{GetClientRect, GetForegroundWindow},
};

fn contains(outer: RECT, inner: RECT) -> bool {
    inner.left < inner.right
        && inner.top < inner.bottom
        && outer.left <= inner.left
        && outer.top <= inner.top
        && outer.right >= inner.right
        && outer.bottom >= inner.bottom
}

fn client_bounds(window: HWND) -> Option<RECT> {
    let mut r = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    let mut p = POINT { x: 0, y: 0 };
    unsafe {
        if GetClientRect(window, &mut r) == 0 || ClientToScreen(window, &mut p) == 0 {
            return None;
        }
    }
    Some(RECT {
        left: p.x,
        top: p.y,
        right: p.x + r.right,
        bottom: p.y + r.bottom,
    })
}

// Keep the preview live on another monitor and in side-by-side layouts.
/// Stands in for a source window while a session records the desktop with no
/// game open. Never a real window handle.
pub const DESKTOP: usize = 1;

pub fn covered(owner: usize, source: usize) -> bool {
    if owner == 0 || source == 0 || unsafe { GetForegroundWindow() } as usize != source {
        return false;
    }
    match (client_bounds(source as HWND), client_bounds(owner as HWND)) {
        (Some(game), Some(app)) => contains(game, app),
        _ => false,
    }
}

#[test]
fn coverage_requires_full_overlap() {
    let r = |left, top, right, bottom| RECT {
        left,
        top,
        right,
        bottom,
    };
    let game = r(-1920, 0, 0, 1080);
    assert!(contains(game, game));
    assert!(contains(game, r(-1800, 10, -100, 1000)));
    assert!(!contains(game, r(-1800, 10, 1, 1000)));
    assert!(!contains(game, r(0, 0, 1920, 1080)));
    assert!(!contains(game, r(0, 0, 0, 0)));
}

use std::ffi::c_void;
unsafe extern "C" {
    fn vesper_view_open(
        owner: usize,
        source: usize,
        prefix: *const u16,
        width: *mut i32,
        height: *mut i32,
        desktop: *mut i32,
    ) -> *mut c_void;
    fn vesper_view_place(
        view: *mut c_void,
        w: u32,
        h: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        rate: i32,
    ) -> i32;
    fn vesper_view_close(view: *mut c_void);
    fn vesper_live_place(
        view: *mut c_void,
        w: u32,
        h: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        mode: i32,
        rect: *const f32,
        data: *const u8,
        cw: u32,
        ch: u32,
        generation: u64,
        mirror: i32,
        rate: i32,
    ) -> i32;
}
#[unsafe(no_mangle)]
extern "C" fn vesper_preview_covered(owner: usize, source: usize) -> i32 {
    i32::from(covered(owner, source))
}

/// The last field is set while the stream shows the desktop.
struct Viewer(*mut c_void, Vec2, bool);
/// The stream changed shape and needs a new viewer.
const RESHAPED: i32 = -1;
impl Drop for Viewer {
    fn drop(&mut self) {
        unsafe { vesper_view_close(self.0) }
    }
}
impl Viewer {
    fn open(owner: usize, source: usize, (session, pid): (u128, u32), live: bool) -> Option<Self> {
        let suffix = if live { "-live" } else { "" };
        let name: Vec<u16> = format!("Local\\Vesper-window-{session}{suffix}-{pid}\0")
            .encode_utf16()
            .collect();
        let (mut w, mut h, mut desktop) = (0, 0, 0);
        let ptr =
            unsafe { vesper_view_open(owner, source, name.as_ptr(), &mut w, &mut h, &mut desktop) };
        if ptr.is_null() {
            return None;
        }
        Some(Self(ptr, vec2(w as f32, h as f32), desktop != 0))
    }
}

pub struct LiveView {
    key: (usize, usize, u128, u32),
    viewer: Viewer,
}
pub struct CameraFrame<'a> {
    pub pixels: &'a [u8],
    pub size: [u32; 2],
    pub sequence: u64,
}
/// Where the game and the webcam sit in the Live preview.
pub struct Placement {
    pub area: Rect,
    pub mode: u8,
    pub camera: Rect,
    pub mirror: bool,
}
impl LiveView {
    pub fn show(
        slot: &mut Option<Self>,
        key: (usize, usize, u128, u32),
        ui: &Ui,
        place: Placement,
        frame: Option<CameraFrame<'_>>,
    ) -> bool {
        let Placement {
            area,
            mode,
            camera,
            mirror,
        } = place;
        if slot.as_ref().is_some_and(|v| v.key != key) {
            *slot = None;
        }
        let (owner, source, id, pid) = key;
        if slot.is_none() {
            let Some(viewer) = Viewer::open(owner, source, (id, pid), true) else {
                return false;
            };
            *slot = Some(Self { viewer, key });
        }
        let v = &slot.as_ref().unwrap().viewer;
        let global = ui
            .ctx()
            .layer_transform_to_global(ui.layer_id())
            .unwrap_or_default()
            * area;
        let [x, y, r, b] = [global.left(), global.top(), global.right(), global.bottom()]
            .map(|p| (p * ui.ctx().pixels_per_point()).round() as i32);
        let offset = (camera.min - area.min) / area.size();
        let size = camera.size() / area.size();
        let bounds = [offset.x, offset.y, size.x, size.y];
        let (data, w, h, n) = match frame {
            Some(f)
                if f.size[0] <= 1280
                    && f.size[1] <= 720
                    && f.pixels.len() >= (f.size[0] * f.size[1] * 4) as usize =>
            {
                (f.pixels.as_ptr(), f.size[0], f.size[1], f.sequence)
            }
            _ => (std::ptr::null(), 0, 0, 0),
        };
        let placed = unsafe {
            vesper_live_place(
                v.0,
                v.1.x as u32,
                v.1.y as u32,
                x,
                y,
                r - x,
                b - y,
                mode.into(),
                bounds.as_ptr(),
                data,
                w,
                h,
                n,
                mirror.into(),
                if optics::Frame::get(ui.ctx()).light {
                    15
                } else {
                    30
                },
            )
        };
        if placed != 1 {
            *slot = None;
        }
        if placed == RESHAPED {
            ui.ctx().request_repaint();
        }
        placed != 0
    }
}

// DWM remains available for preflight and unsupported sharing drivers.
pub struct Preview {
    key: (usize, usize),
    session: Option<(u128, u32)>,
    viewer: Option<Viewer>,
    thumbnail: isize,
    watch: Option<(mpsc::Sender<()>, JoinHandle<()>)>,
    destination: Option<[i32; 9]>,
    flight: motion::Flight,
    crop_motion: motion::Flight,
    profile: framing::Frame,
    entered: f64,
    size: Option<(Instant, Vec2)>,
}
impl Drop for Preview {
    fn drop(&mut self) {
        if let Some((stop, worker)) = self.watch.take() {
            drop(stop);
            let _ = worker.join();
        }
        if self.thumbnail != 0 {
            unsafe {
                DwmUnregisterThumbnail(self.thumbnail);
            }
        }
    }
}
impl Preview {
    pub fn shared(&self) -> bool {
        self.viewer.is_some()
    }
    /// Source size, and whether the stream shows the desktop.
    #[cfg(test)]
    pub fn shape(&self) -> Option<(Vec2, bool)> {
        self.viewer.as_ref().map(|v| (v.1, v.2))
    }

    pub fn transition(&mut self, ctx: &Context) {
        self.flight.start(ctx);
    }
    // A fullscreen game can block the UI's swap chain. Hide the compositor
    // surface independently until the next redraw can unregister it.
    fn watch_visibility(&mut self) {
        let (owner, source) = self.key;
        let handle = self.thumbnail;
        let (stop, rx) = mpsc::channel();
        if let Ok(worker) = thread::Builder::new()
            .name("preview-visibility".into())
            .spawn(move || {
                let mut hidden = false;
                while let Err(RecvTimeoutError::Timeout) =
                    rx.recv_timeout(Duration::from_millis(400))
                {
                    let hide = covered(owner, source);
                    if hidden != hide {
                        let props = DWM_THUMBNAIL_PROPERTIES {
                            dwFlags: DWM_TNP_VISIBLE,
                            fVisible: i32::from(!hide),
                            ..unsafe { std::mem::zeroed() }
                        };
                        if unsafe { DwmUpdateThumbnailProperties(handle, &props) } >= 0 {
                            hidden = hide;
                        }
                    }
                }
            })
        {
            self.watch = Some((stop, worker));
        }
    }
    pub fn show(
        slot: &mut Option<Self>,
        owner: usize,
        source: usize,
        stream: Option<(u128, u32, bool)>,
        ui: &Ui,
        area: Rect,
        frame: framing::Frame,
    ) -> bool {
        let key = (owner, source);
        let session = stream.filter(|s| s.1 != 0).map(|(id, pid, _)| (id, pid));
        if slot
            .as_ref()
            .is_some_and(|p| p.key != key || p.session != session)
        {
            *slot = None;
        }
        if owner == 0 || source == 0 {
            return false;
        }
        unsafe {
            if slot.is_none() {
                let viewer = session.and_then(|id| Viewer::open(owner, source, id, false));
                *slot = Some(Self {
                    key,
                    session,
                    viewer,
                    thumbnail: 0,
                    watch: None,
                    destination: None,
                    flight: motion::Flight::default(),
                    crop_motion: motion::Flight::default(),
                    profile: frame,
                    entered: ui.input(|i| i.time),
                    size: None,
                });
            }
            let preview = slot.as_mut().unwrap();
            let area = ui
                .ctx()
                .layer_transform_to_global(ui.layer_id())
                .unwrap_or_default()
                * area;
            let scale = ui.ctx().pixels_per_point();
            if let Some(viewer) = &preview.viewer {
                let frame = if viewer.2 {
                    framing::Frame::fit()
                } else {
                    frame
                };
                let Some((crop, r)) = frame.map(viewer.1, area) else {
                    *slot = None;
                    return false;
                };
                let r = preview.flight.place(ui.ctx(), r);
                let [x, y, right, bottom] =
                    [r.left(), r.top(), r.right(), r.bottom()].map(|v| (v * scale).round() as i32);
                let rate = match (
                    stream.is_some_and(|s| s.2),
                    optics::Frame::get(ui.ctx()).light,
                ) {
                    (true, false) => 60,
                    (false, true) => 15,
                    _ => 30,
                };
                match vesper_view_place(
                    viewer.0,
                    (crop.right - crop.left) as u32,
                    (crop.bottom - crop.top) as u32,
                    x,
                    y,
                    right - x,
                    bottom - y,
                    rate,
                ) {
                    0 => {}
                    RESHAPED => {
                        *slot = None;
                        ui.ctx().request_repaint();
                        return true;
                    }
                    _ => return true,
                }
                preview.viewer = None;
            }
            if preview.thumbnail == 0
                && DwmRegisterThumbnail(owner as HWND, source as HWND, &mut preview.thumbnail) < 0
            {
                *slot = None;
                return false;
            }
            let handle = preview.thumbnail;
            let source = if let Some((stamp, dimensions)) = preview.size
                && stamp.elapsed() < Duration::from_millis(500)
            {
                dimensions
            } else {
                let mut size = SIZE { cx: 0, cy: 0 };
                if DwmQueryThumbnailSourceSize(handle, &mut size) < 0
                    || size.cx <= 0
                    || size.cy <= 0
                {
                    *slot = None;
                    return false;
                }
                let dimensions = vec2(size.cx as f32, size.cy as f32);
                preview.size = Some((Instant::now(), dimensions));
                dimensions
            };

            let Some((crop, r)) = frame.map(source, area) else {
                return false;
            };
            if preview.profile != frame {
                preview.flight.start(ui.ctx());
                preview.crop_motion.start(ui.ctx());
                preview.profile = frame;
            }
            let crop_box = Rect::from_min_max(
                pos2(crop.left as f32, crop.top as f32),
                pos2(crop.right as f32, crop.bottom as f32),
            );
            let crop_box = preview.crop_motion.in_space(
                ui.ctx(),
                crop_box,
                Rect::from_min_size(Pos2::ZERO, source),
                false,
            );
            let crop = RECT {
                left: crop_box.left().round() as i32,
                top: crop_box.top().round() as i32,
                right: crop_box.right().round() as i32,
                bottom: crop_box.bottom().round() as i32,
            };
            let r = preview.flight.place(ui.ctx(), r);
            let progress = if ui.style().animation_time > 0. {
                ((ui.input(|i| i.time) - preview.entered) / 0.24).clamp(0., 1.) as f32
            } else {
                1.
            };
            let alpha = (255. * (1. - (1. - progress).powi(3))) as u8;
            if progress < 1. {
                ui.ctx().request_repaint();
            }
            let [left, top, right, bottom] =
                [r.left(), r.top(), r.right(), r.bottom()].map(|v| (v * scale).round() as i32);
            let destination = [
                left,
                top,
                right,
                bottom,
                crop.left,
                crop.top,
                crop.right,
                crop.bottom,
                alpha as i32,
            ];
            if preview.destination == Some(destination) {
                return true;
            }
            let props = DWM_THUMBNAIL_PROPERTIES {
                rcSource: crop,
                dwFlags: DWM_TNP_RECTDESTINATION
                    | DWM_TNP_RECTSOURCE
                    | DWM_TNP_OPACITY
                    | if preview.watch.is_none() {
                        DWM_TNP_VISIBLE
                    } else {
                        0
                    },
                rcDestination: RECT {
                    left,
                    top,
                    right,
                    bottom,
                },
                opacity: alpha,
                fVisible: 1,
                ..std::mem::zeroed()
            };
            if DwmUpdateThumbnailProperties(handle, &props) < 0 {
                *slot = None;
                return false;
            }
            preview.destination = Some(destination);
            if preview.watch.is_none() {
                preview.watch_visibility();
            }
        }
        true
    }
}
