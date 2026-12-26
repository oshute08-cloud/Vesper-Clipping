use super::*;
use windows_sys::Win32::Foundation::RECT;

unsafe extern "C" {
    fn vesper_framing(
        width: i32,
        height: i32,
        mode: i32,
        zoom: i32,
        x: i32,
        y: i32,
        source: *mut RECT,
        target: *mut RECT,
        wide: *mut i32,
        high: *mut i32,
    ) -> i32;
}

#[derive(Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct Frame {
    mode: u8,
    zoom: u16,
    x: u16,
    y: u16,
}
impl Default for Frame {
    fn default() -> Self {
        Self {
            mode: 0,
            zoom: 100,
            x: 50,
            y: 50,
        }
    }
}
impl Frame {
    /// The whole screen, used while a session shows the desktop.
    pub fn fit() -> Self {
        Self {
            mode: 1,
            ..Self::default()
        }
    }
    pub fn profile(self) -> String {
        format!("{},{},{},{}", self.mode, self.zoom, self.x, self.y)
    }

    // The native conversion path uses this same function after WGC resize.
    pub fn map(self, dimensions: Vec2, area: Rect) -> Option<(RECT, Rect)> {
        let mut crop = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        let mut target = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        let (mut wide, mut high) = (0, 0);
        if unsafe {
            vesper_framing(
                dimensions.x as i32,
                dimensions.y as i32,
                self.mode.into(),
                self.zoom.into(),
                self.x.into(),
                self.y.into(),
                &mut crop,
                &mut target,
                &mut wide,
                &mut high,
            )
        } == 0
        {
            return None;
        }
        // An upright source is recorded in an upright picture.
        let size = vec2(wide as f32, high as f32);
        let scale = (area.width() / size.x).min(area.height() / size.y);
        let origin = area.center() - size * scale * 0.5;
        let r = Rect::from_min_max(
            origin + vec2(target.left as f32, target.top as f32) * scale,
            origin + vec2(target.right as f32, target.bottom as f32) * scale,
        );
        Some((crop, r))
    }
}

#[derive(Default, Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct Layouts {
    selected: usize,
    presets: [Frame; 3],
    #[serde(default)]
    images: [clip_image::Logo; 3],
    #[serde(skip)]
    pub editing_image: bool,
}

impl Layouts {
    pub fn load() -> Self {
        library::read::<Self>(&library::settings().join("framing.json"))
            .filter(|l| {
                l.selected < 3
                    && l.images.iter().all(clip_image::Logo::valid)
                    && l.presets.iter().all(|p| {
                        p.mode <= 2 && (100..=300).contains(&p.zoom) && p.x <= 100 && p.y <= 100
                    })
            })
            .unwrap_or_default()
    }
    pub fn logo(&self) -> &clip_image::Logo {
        &self.images[self.selected]
    }
    pub fn canvas(&mut self, ui: &Ui, mut area: Rect, blocked: bool, source: Option<usize>) {
        let hint_at = area.center_bottom() - vec2(0., 12.);
        area.max.y -= 32.;
        let mut dimensions = vec2(1920., 1080.);
        if let Some(hwnd) = source {
            use windows_sys::Win32::{
                Foundation::HWND,
                Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
            };
            let mut bounds: RECT = unsafe { std::mem::zeroed() };
            if unsafe {
                DwmGetWindowAttribute(
                    hwnd as HWND,
                    DWMWA_EXTENDED_FRAME_BOUNDS as u32,
                    (&mut bounds as *mut RECT).cast(),
                    std::mem::size_of::<RECT>() as u32,
                )
            } >= 0
                && bounds.right > bounds.left
                && bounds.bottom > bounds.top
            {
                dimensions = vec2(
                    (bounds.right - bounds.left) as f32,
                    (bounds.bottom - bounds.top) as f32,
                );
            }
        }
        if let Some((_, target)) = self.current().map(dimensions, area) {
            self.images[self.selected].canvas(ui, target, hint_at, blocked);
        }
    }
    pub fn current(&self) -> Frame {
        self.presets[self.selected]
    }

    pub fn edit(
        &mut self,
        ui: &mut Ui,
        dx: f32,
        dy: f32,
        draft: &mut Option<Self>,
        owner: usize,
    ) -> std::io::Result<()> {
        let Some(layout) = draft.as_mut() else {
            return Ok(());
        };
        let y = 600. + dy;
        if button(
            ui,
            rect(54., y, 156., 40.),
            if layout.editing_image {
                "‹ Framing"
            } else if layout.logo().active() {
                "Image on ›"
            } else {
                "Image layer ›"
            },
            layout.editing_image || layout.logo().active(),
        ) {
            layout.editing_image = !layout.editing_image;
        }
        for i in 0..3 {
            if button(
                ui,
                rect(220. + i as f32 * 108., y, 102., 40.),
                format!("Slot {}", i + 1),
                layout.selected == i,
            ) {
                layout.selected = i;
            }
        }
        let frame = &mut layout.presets[layout.selected];
        if button(ui, rect(558. + dx, y, 142., 40.), "Reset", false) {
            if layout.editing_image {
                layout.images[layout.selected] = clip_image::Logo::default();
            } else {
                *frame = Frame::default();
            }
        }
        if button(ui, rect(710. + dx, y, 154., 40.), "Discard", false) {
            *draft = None;
            return Ok(());
        }
        if layout.editing_image {
            layout.images[layout.selected].controls(ui, owner, dx, y)?;
        } else {
            for (i, mode) in ["Stretch", "Fit", "Fill"].iter().enumerate() {
                if button(
                    ui,
                    rect(54. + i as f32 * 113., y + 54., 107., 42.),
                    *mode,
                    frame.mode == i as u8,
                ) {
                    frame.mode = i as u8;
                }
            }
            let description = match frame.mode {
                1 => "Keep the entire picture at 100% zoom",
                2 => "Crop the edges to fill the canvas",
                _ => "Scale to the 16∶9 recording canvas",
            };
            right(ui, 864. + dx, y + 75., description, 17., MUTED);
            for (i, (label, value, min, max)) in [
                ("Zoom", &mut frame.zoom, 100, 300),
                ("X", &mut frame.x, 0, 100),
                ("Y", &mut frame.y, 0, 100),
            ]
            .into_iter()
            .enumerate()
            {
                let x = 54. + i as f32 * 216.;
                if button(ui, rect(x, y + 112., 40., 42.), "−", false) {
                    *value = value.saturating_sub(5).max(min);
                }
                right(
                    ui,
                    x + 153.,
                    y + 133.,
                    format!("{label}  {value}%"),
                    17.,
                    WHITE,
                );
                if button(ui, rect(x + 164., y + 112., 40., 42.), "+", false) {
                    *value = (*value + 5).min(max);
                }
            }
        }
        if button(ui, rect(710. + dx, y + 112., 154., 42.), "Apply", true) {
            layout.logo().check_source()?;
            library::store(&library::settings().join("framing.json"), layout)?;
            for logo in &mut layout.images {
                logo.release();
            }
            layout.editing_image = false;
            *self = layout.clone();
            *draft = None;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_upright_source_gets_an_upright_picture() {
        let canvas = rect(0., 0., 1920., 1080.);
        let stretch = Frame {
            mode: 0,
            ..Frame::default()
        };
        for size in [vec2(1080., 1920.), vec2(1440., 2560.), vec2(1200., 1920.)] {
            let (crop, shown) = stretch.map(size, canvas).unwrap();
            assert_eq!((crop.right, crop.bottom), (size.x as i32, size.y as i32));
            // All of it, as 9:16 in the middle of the preview.
            assert!((shown.aspect_ratio() - 9. / 16.).abs() < 0.001, "{shown:?}");
            assert!((shown.height() - 1080.).abs() < 0.1 && shown.center() == canvas.center());
        }
        // Nearly square is not upright. It keeps its shape in a wide picture.
        let (_, shown) = stretch.map(vec2(900., 1000.), canvas).unwrap();
        assert!((shown.aspect_ratio() - 0.9).abs() < 0.01, "{shown:?}");
        // A screen that is only a little different still fills the picture.
        for size in [vec2(1920., 1200.), vec2(1280., 1024.), vec2(3440., 1440.)] {
            assert_eq!(stretch.map(size, canvas).unwrap().1, canvas);
        }
    }
}
