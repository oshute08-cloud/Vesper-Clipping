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
            )
        } == 0
        {
            return None;
        }
        let size = vec2(1920., 1080.);
        let scale = (area.width() / size.x).min(area.height() / size.y);
        let origin = area.center() - size * scale * 0.5;
        let r = Rect::from_min_max(
            origin + vec2(target.left as f32, target.top as f32) * scale,
            origin + vec2(target.right as f32, target.bottom as f32) * scale,
        );
        Some((crop, r))
    }
}

#[derive(Default, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub(super) struct Layouts {
    selected: usize,
    presets: [Frame; 3],
}

impl Layouts {
    pub fn load() -> Self {
        library::read::<Self>(&library::settings().join("framing.json"))
            .filter(|l| {
                l.selected < 3
                    && l.presets.iter().all(|p| {
                        p.mode <= 2 && (100..=300).contains(&p.zoom) && p.x <= 100 && p.y <= 100
                    })
            })
            .unwrap_or_default()
    }
    pub fn current(self) -> Frame {
        self.presets[self.selected]
    }

    pub fn edit(
        &mut self,
        ui: &mut Ui,
        dx: f32,
        dy: f32,
        draft: &mut Option<Self>,
    ) -> std::io::Result<()> {
        let Some(layout) = draft.as_mut() else {
            return Ok(());
        };
        let y = 600. + dy;
        text(ui, 54., y + 20., "Clip framing", 21., WHITE);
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
            *frame = Frame::default();
        }
        if button(ui, rect(710. + dx, y, 154., 40.), "Discard", false) {
            *draft = None;
            return Ok(());
        }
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
        if button(ui, rect(710. + dx, y + 112., 154., 42.), "Apply", true) {
            library::store(&library::settings().join("framing.json"), layout)?;
            *self = *layout;
            *draft = None;
        }
        Ok(())
    }
}
