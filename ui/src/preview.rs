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

// The compositor owns the live surface. No frame polling or CPU readback.
pub struct Preview {
    key: (usize, usize),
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
        unsafe {
            DwmUnregisterThumbnail(self.thumbnail);
        }
    }
}
impl Preview {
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
        ui: &Ui,
        area: Rect,
        frame: framing::Frame,
    ) -> bool {
        let key = (owner, source);
        if slot.as_ref().is_some_and(|p| p.key != key) {
            *slot = None;
        }
        if owner == 0 || source == 0 {
            return false;
        }
        unsafe {
            if slot.is_none() {
                let mut thumbnail = 0;
                if DwmRegisterThumbnail(owner as HWND, source as HWND, &mut thumbnail) < 0 {
                    return false;
                }
                *slot = Some(Self {
                    key,
                    thumbnail,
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
            let area = ui
                .ctx()
                .layer_transform_to_global(ui.layer_id())
                .unwrap_or_default()
                * area;
            let scale = ui.ctx().pixels_per_point();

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
