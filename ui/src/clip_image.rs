use super::*;
use std::{
    io,
    path::{Path, PathBuf},
};

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Logo {
    path: Option<PathBuf>,
    fingerprint: u64,
    enabled: bool,
    size: u32,
    opacity: u32,
    x: u32,
    y: u32,
    #[serde(skip)]
    texture: Option<TextureHandle>,
    #[serde(skip)]
    unavailable: bool,
}
impl Default for Logo {
    fn default() -> Self {
        Self {
            path: None,
            fingerprint: 0,
            enabled: false,
            size: 20,
            opacity: 90,
            x: 97,
            y: 4,
            texture: None,
            unavailable: false,
        }
    }
}

fn load(path: &Path) -> Option<(image::RgbaImage, u64)> {
    use image::{ImageReader, imageops::FilterType};
    use std::io::Read;
    let mut data = Vec::new();
    const LIMIT: u64 = 20 * 1024 * 1024;
    if !path.is_file()
        || std::fs::File::open(path)
            .ok()?
            .take(LIMIT + 1)
            .read_to_end(&mut data)
            .ok()? as u64
            > LIMIT
    {
        return None;
    }
    let mut reader = ImageReader::new(io::Cursor::new(&data))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let mut pic = reader.decode().ok()?;
    if pic.width() > 1024 || pic.height() > 1024 {
        pic = pic.resize(1024, 1024, FilterType::Triangle);
    }
    // Detect accidental replacements between placement and recording.
    let fingerprint = data.iter().fold(0xcbf29ce484222325u64, |a, &b| {
        (a ^ u64::from(b)).wrapping_mul(1099511628211)
    });
    Some((pic.into_rgba8(), fingerprint))
}

impl Logo {
    pub fn valid(&self) -> bool {
        (5..=75).contains(&self.size)
            && (5..=100).contains(&self.opacity)
            && self.x <= 100
            && self.y <= 100
            && (!self.enabled || self.path.is_some())
    }
    pub fn check_source(&self) -> io::Result<()> {
        if self.active() && (self.unavailable || self.checked().is_none()) {
            return Err(io::Error::other(
                "Overlay changed or missing · Choose it again or disable it",
            ));
        }
        Ok(())
    }
    pub fn active(&self) -> bool {
        self.enabled && self.path.is_some()
    }
    pub fn release(&mut self) {
        self.texture = None;
        self.unavailable = false;
    }
    fn checked(&self) -> Option<image::RgbaImage> {
        let (pic, stamp) = load(self.path.as_ref()?)?;
        (stamp == self.fingerprint).then_some(pic)
    }
    // Freeze one bounded, premultiplied RGBA snapshot for all worker reconnects.
    pub fn prepare(&self, dir: &Path) -> io::Result<bool> {
        if !self.active() {
            return Ok(false);
        }
        let mut pic = self.checked().filter(|_| self.valid()).ok_or_else(|| {
            io::Error::other("Overlay changed or missing · Choose it again or disable it")
        })?;
        let mut data = Vec::with_capacity(20 + pic.as_raw().len());
        for v in [pic.width(), pic.height(), self.size, self.x, self.y] {
            data.extend_from_slice(&v.to_le_bytes());
        }
        for pixel in pic.pixels_mut() {
            let alpha = (u32::from(pixel[3]) * self.opacity + 50) / 100;
            for c in &mut pixel.0[..3] {
                *c = ((u32::from(*c) * alpha + 127) / 255) as u8;
            }
            pixel[3] = alpha as u8;
        }
        data.extend_from_slice(pic.as_raw());
        std::fs::write(dir.join("overlay.rgba"), data)?;
        Ok(true)
    }
    fn upload(&mut self, ctx: &Context, pic: image::RgbaImage) {
        let size = [pic.width() as usize, pic.height() as usize];
        self.texture = Some(ctx.load_texture(
            "clip-image",
            ColorImage::from_rgba_unmultiplied(size, pic.as_raw()),
            TextureOptions::LINEAR,
        ));
        self.unavailable = false;
    }
    pub fn canvas(&mut self, ui: &Ui, canvas: Rect, hint_at: Pos2, blocked: bool) {
        let p = ui.painter();
        p.rect_filled(canvas, 8, Color32::from_gray(32));
        for t in [1. / 3., 2. / 3.] {
            let at = canvas.min + canvas.size() * t;
            p.vline(
                at.x,
                canvas.y_range(),
                Stroke::new(1_f32, Color32::from_white_alpha(19)),
            );
            p.hline(
                canvas.x_range(),
                at.y,
                Stroke::new(1_f32, Color32::from_white_alpha(19)),
            );
        }
        if self.path.is_some() && self.texture.is_none() && !self.unavailable {
            if let Some(pic) = self.checked() {
                self.upload(ui.ctx(), pic);
            } else {
                self.unavailable = true;
            }
        }
        let hint = if self.unavailable {
            "Image missing or changed · Select it again"
        } else if self.path.is_none() {
            "Choose a PNG or JPEG to place on your clips"
        } else if !self.enabled {
            "Image off · Clips stay clean"
        } else {
            "Drag to position · Saved into clips and recordings"
        };
        p.text(
            hint_at,
            Align2::CENTER_CENTER,
            hint,
            FontId::proportional(17.),
            MUTED,
        );
        if !self.enabled {
            return;
        }
        let Some(texture) = &self.texture else {
            return;
        };
        let source = texture.size_vec2();
        let size =
            source * (canvas.width() / source.x).min(canvas.height() / source.y) * self.size as f32
                / 100.;
        let room = canvas.size() - size;
        let location = |x: u32, y: u32| {
            Rect::from_min_size(canvas.min + room * vec2(x as f32, y as f32) / 100., size)
        };
        if !blocked {
            let drag = ui
                .interact(
                    location(self.x, self.y),
                    ui.id().with("drag-clip-image"),
                    Sense::drag(),
                )
                .on_hover_cursor(CursorIcon::Grab);
            if drag.dragged() {
                let start = drag.id.with("origin");
                if drag.drag_started() {
                    ui.ctx()
                        .data_mut(|d| d.insert_temp(start, vec2(self.x as f32, self.y as f32)));
                }
                let origin = ui
                    .ctx()
                    .data(|d| d.get_temp::<Vec2>(start))
                    .unwrap_or_default();
                let position =
                    (origin + drag.drag_delta() / room * 100.).clamp(Vec2::ZERO, Vec2::splat(100.));
                ui.ctx().data_mut(|d| d.insert_temp(start, position));
                self.x = position.x.round().clamp(0., 100.) as u32;
                self.y = position.y.round().clamp(0., 100.) as u32;
            }
        }
        p.image(
            texture.id(),
            location(self.x, self.y),
            Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
            Color32::from_white_alpha((self.opacity * 255 / 100) as u8),
        );
    }
    pub fn controls(&mut self, ui: &mut Ui, owner: usize, dx: f32, y: f32) -> io::Result<()> {
        if button(
            ui,
            rect(54., y + 54., 184., 42.),
            if self.path.is_some() {
                "Replace image"
            } else {
                "Choose image"
            },
            false,
        ) {
            if let Some(path) = player::pick(owner, 3)
                .map_err(|_| io::Error::other("Could not open the image picker"))?
            {
                let (pic, stamp) = load(&path).ok_or_else(|| {
                    io::Error::other("Choose a PNG or JPEG up to 20 MB and 8192 px")
                })?;
                self.path = Some(path);
                self.fingerprint = stamp;
                self.enabled = true;
                self.upload(ui.ctx(), pic);
            }
        }
        if self.path.is_some() {
            if button(
                ui,
                rect(248., y + 54., 154., 42.),
                if self.enabled {
                    "Image on"
                } else {
                    "Image off"
                },
                self.enabled,
            ) {
                self.enabled = !self.enabled;
            }
            if button(ui, rect(412., y + 54., 126., 42.), "Remove", false) {
                *self = Self::default();
            }
        }
        right(
            ui,
            864. + dx,
            y + 75.,
            "Clip layer · Applies to this slot",
            16.,
            MUTED,
        );
        for (i, (label, value, max)) in [
            ("Size", &mut self.size, 75),
            ("Opacity", &mut self.opacity, 100),
        ]
        .into_iter()
        .enumerate()
        {
            let x = 54. + i as f32 * 255.;
            if button(ui, rect(x, y + 112., 40., 42.), "−", false) {
                *value = (*value - 5).max(5);
            }
            right(
                ui,
                x + 175.,
                y + 133.,
                format!("{label}  {value}%"),
                17.,
                WHITE,
            );
            if button(ui, rect(x + 190., y + 112., 40., 42.), "+", false) {
                *value = (*value + 5).min(max);
            }
        }
        if button(ui, rect(562. + dx, y + 112., 136., 42.), "Centre", false) {
            self.x = 50;
            self.y = 50;
        }
        Ok(())
    }
}
