use eframe::egui::*;
use std::time::Duration;

pub fn fit_scale(size: Vec2) -> f32 {
    (size.x / 1400.).min(size.y / 860.)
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
    pub fn fit(&mut self, ctx: &Context) -> bool {
        let (size, now) = ctx.input(|i| (i.screen_rect().size(), i.time));
        let actual = ctx.pixels_per_point();
        let changed_atlas = self.actual != actual;
        self.actual = actual;
        let target = fit_scale(size * actual).max(0.5);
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
                    density.fit(ctx);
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
