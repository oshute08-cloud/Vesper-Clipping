use eframe::egui::*;
use std::time::Duration;

pub fn fit_scale(size: Vec2) -> f32 {
    (size.x / 1400.).min(size.y / 860.)
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Scale {
    #[default]
    Auto,
    Percent50,
    Percent60,
    Percent70,
    Small,
    Medium,
    Original,
}

impl Scale {
    pub const OPTIONS: [(Self, &'static str); 7] = [
        (Self::Auto, "Auto"),
        (Self::Percent50, "50%"),
        (Self::Percent60, "60%"),
        (Self::Percent70, "70%"),
        (Self::Small, "80%"),
        (Self::Medium, "90%"),
        (Self::Original, "100%"),
    ];

    pub fn factor(self, ctx: &Context) -> f32 {
        match self {
            Self::Percent50 => 0.5,
            Self::Percent60 => 0.6,
            Self::Percent70 => 0.7,
            Self::Small => 0.8,
            Self::Medium => 0.9,
            Self::Original => 1.,
            Self::Auto => ctx.input(|i| {
                let v = i.viewport();
                let large = v.fullscreen == Some(true) || v.maximized == Some(true);
                if large && fit_scale(super::chrome::content(i).size() * i.pixels_per_point) >= 1.1
                {
                    0.9
                } else {
                    1.
                }
            }),
        }
    }

    fn path() -> std::io::Result<std::path::PathBuf> {
        let dir = std::env::var_os("LOCALAPPDATA").ok_or(std::io::ErrorKind::NotFound)?;
        Ok(std::path::PathBuf::from(dir)
            .join("Vesper")
            .join("ui-scale.txt"))
    }

    pub fn load() -> Self {
        Self::path()
            .and_then(std::fs::read_to_string)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn store(self) -> std::io::Result<()> {
        let path = Self::path()?;
        std::fs::create_dir_all(path.parent().unwrap())?;
        std::fs::write(path, serde_json::to_vec(&self)?)
    }
}

// Grow the workspace instead of shrinking a fixed rectangle and leaving
// empty margins. Keep the original column widths at the 100% setting.
pub fn canvas(size: Vec2, factor: f32) -> (Vec2, f32) {
    let scale = fit_scale(size) * factor;
    let width = if factor < 1. {
        // Keep the ultrawide limit proportional below 80% so selecting
        // 50% doesn't leave a third of a 16:9 window empty.
        (size.x / scale).clamp(1400., 2040. * (0.8 / factor).max(1.))
    } else {
        1400.
    };
    (vec2(width, 860. / factor), scale)
}

#[derive(Default)]
pub struct Density {
    target: f32,
    actual: f32,
    changed: f64,
}

impl Density {
    pub fn ready(&self) -> bool {
        (self.target - self.actual).abs() < 0.001
    }

    // Lay out fonts at the physical pixels per design point. During a live
    // resize, let the layers handle small changes until the drag settles so
    // that we don't rebuild the font atlas on every mouse movement.
    pub fn fit(&mut self, ctx: &Context, factor: f32) -> bool {
        let (size, now) = ctx.input(|i| (super::chrome::content(i).size(), i.time));
        let actual = ctx.pixels_per_point();
        let changed_atlas = self.actual != actual;
        self.actual = actual;
        let target = (fit_scale(size * actual) * factor).max(0.3);
        if (self.target - target).abs() >= 0.001 {
            self.target = target;
            self.changed = now;
        }
        if !self.ready() {
            let delay = 0.08 - (now - self.changed);
            if delay <= 0. || (self.target / actual - 1.).abs() >= 0.20 {
                ctx.set_zoom_factor(self.target / ctx.native_pixels_per_point().unwrap_or(1.));
            } else {
                ctx.request_repaint_after(Duration::from_secs_f64(delay));
            }
        }
        changed_atlas
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resize_and_monitor_changes_rasterise_at_the_final_size() {
        let ctx = Context::default();
        let mut density = Density::default();
        let mut time = 0.;
        for (physical, dpi) in [
            (vec2(1400., 860.), 1.),
            (vec2(1920., 1080.), 1.),
            (vec2(2560., 1440.), 1.25),
            (vec2(3840., 2160.), 1.5),
            (vec2(3440., 1440.), 1.),
            (vec2(1040., 871.), 1.),
        ] {
            for i in 0..6 {
                time += 0.05;
                let mut input = RawInput {
                    time: Some(time),
                    screen_rect: Some(Rect::from_min_size(
                        Pos2::ZERO,
                        physical / (dpi * ctx.zoom_factor()),
                    )),
                    ..Default::default()
                };
                input
                    .viewports
                    .get_mut(&ViewportId::ROOT)
                    .unwrap()
                    .native_pixels_per_point = Some(dpi);
                let out = ctx.run(input, |ctx| {
                    density.fit(ctx, Scale::Auto.factor(ctx));
                });
                if i == 5 {
                    assert!(density.ready());
                    assert!((out.pixels_per_point - fit_scale(physical)).abs() < 0.001);
                    assert!((fit_scale(ctx.screen_rect().size()) - 1.).abs() < 0.001);
                }
            }
        }
    }
}
