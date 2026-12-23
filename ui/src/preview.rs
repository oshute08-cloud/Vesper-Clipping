use super::*;
use windows_sys::Win32::{
    Foundation::{HWND, RECT, SIZE},
    Graphics::Dwm::*,
};

// The compositor owns the live surface. No frame polling or CPU readback.
pub struct Preview {
    key: (usize, usize),
    thumbnail: isize,
    destination: Option<[i32; 4]>,
}
impl Drop for Preview {
    fn drop(&mut self) {
        unsafe {
            DwmUnregisterThumbnail(self.thumbnail);
        }
    }
}
impl Preview {
    pub fn show(slot: &mut Option<Self>, owner: usize, source: usize, ui: &Ui, area: Rect) -> bool {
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
                    destination: None,
                });
            }
            let preview = slot.as_mut().unwrap();
            let handle = preview.thumbnail;
            let mut size = SIZE { cx: 0, cy: 0 };
            if DwmQueryThumbnailSourceSize(handle, &mut size) < 0 || size.cx <= 0 || size.cy <= 0 {
                *slot = None;
                return false;
            }
            let area = ui
                .ctx()
                .layer_transform_to_global(ui.layer_id())
                .unwrap_or_default()
                * area;
            let scale = ui.ctx().pixels_per_point();
            let source = vec2(size.cx as f32, size.cy as f32);
            let fit = (area.width() / source.x).min(area.height() / source.y);
            let r = Rect::from_center_size(area.center(), source * fit);
            let destination =
                [r.left(), r.top(), r.right(), r.bottom()].map(|v| (v * scale).round() as i32);
            if preview.destination == Some(destination) {
                return true;
            }
            let [left, top, right, bottom] = destination;
            let props = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY,
                rcDestination: RECT {
                    left,
                    top,
                    right,
                    bottom,
                },
                opacity: 255,
                fVisible: 1,
                ..std::mem::zeroed()
            };
            if DwmUpdateThumbnailProperties(handle, &props) < 0 {
                *slot = None;
                return false;
            }
            preview.destination = Some(destination);
        }
        true
    }
}
