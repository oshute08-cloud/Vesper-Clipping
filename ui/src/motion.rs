//! Paint the previous page briefly, without running its widgets a second time.
use super::{
    bloom,
    glass::{Surface, surface},
};
use eframe::egui::{epaint::ClippedShape, *};

const DURATION: f64 = 0.21;
// Keep geometry relative to the viewport across native fullscreen and DPI changes.
#[derive(Default)]
pub struct Flight {
    last: Option<Rect>,
    from: Option<(Rect, f64)>,
}
impl Flight {
    pub fn start(&mut self, ctx: &Context) {
        self.from = self.last.map(|r| (r, ctx.input(|i| i.time)));
        ctx.request_repaint();
    }
    /// Come from this place on the screen, whatever was there before.
    pub fn from_place(&mut self, ctx: &Context, from: Rect) {
        let screen = ctx.screen_rect();
        let size = screen.size().max(Vec2::splat(1.));
        self.last = Some(Rect::from_min_max(
            ((from.min - screen.min) / size).to_pos2(),
            ((from.max - screen.min) / size).to_pos2(),
        ));
        self.start(ctx);
    }
    pub fn flying(&self) -> bool {
        self.from.is_some()
    }
    pub fn place(&mut self, ctx: &Context, goal: Rect) -> Rect {
        self.in_space(ctx, goal, ctx.screen_rect(), true)
    }
    pub fn in_space(&mut self, ctx: &Context, goal: Rect, screen: Rect, enter: bool) -> Rect {
        let size = screen.size().max(Vec2::splat(1.));
        let now = ctx.input(|i| i.time);
        let target = Rect::from_min_max(
            ((goal.min - screen.min) / size).to_pos2(),
            ((goal.max - screen.min) / size).to_pos2(),
        );
        let enabled = ctx.style().animation_time > 0.;
        if enter && self.last.is_none() && enabled {
            self.from = Some((
                Rect::from_center_size(target.center(), target.size() * 0.955),
                now,
            ));
        }
        let mut current = target;
        if let Some((origin, at)) = self.from {
            let t = ((now - at) / 0.32).clamp(0., 1.) as f32;
            if enabled && t < 1. {
                let p = 1. - (1. - t).powi(4) * (1. + 4. * t);
                current = Rect::from_min_max(
                    origin.min.lerp(target.min, p),
                    origin.max.lerp(target.max, p),
                );
                ctx.request_repaint();
            } else {
                self.from = None;
            }
        }
        self.last = Some(current);
        if self.from.is_none() {
            return goal;
        }
        Rect::from_min_max(
            screen.min + current.min.to_vec2() * size,
            screen.min + current.max.to_vec2() * size,
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Tab(usize),
    Settings,
    Editor,
    Customise(usize),
    Player,
}

#[derive(Default)]
pub struct Motion {
    page: Option<Page>,
    started: f64,
    from: f32,
    target: f32,
    direction: f32,
    previous: Vec<ClippedShape>,
    interrupted: bool,
    /// Settings: the panel, the button it grows out of, and how many shapes
    /// of the page belong to the panel itself.
    panel: Option<(Rect, Rect)>,
    base: usize,
    /// The page that `previous` was taken from.
    kept: Option<Page>,
    fold: Option<Fold>,
}

/// Settings on its way back into the button.
struct Fold {
    from: Rect,
    to: Rect,
    at: f64,
    shapes: Vec<ClippedShape>,
}
const GROWING: f64 = 0.44;
const FOLDING: f64 = 0.24;

fn ease(t: f32) -> f32 {
    1. - (1. - t).powi(3)
}

impl Motion {
    pub fn initialized(&self) -> bool {
        self.page.is_some()
    }

    fn progress(&self, now: f64) -> f32 {
        let duration = if self.page == Some(Page::Settings) {
            GROWING
        } else {
            DURATION
        };
        ((now - self.started) / duration).clamp(0., 1.) as f32
    }

    pub fn settled(&self, now: f64) -> bool {
        self.progress(now) >= 1.
    }

    pub fn indicator(&self, now: f64) -> f32 {
        lerp(self.from..=self.target, ease(self.progress(now)))
    }

    pub fn stretch(&self, now: f64) -> f32 {
        let t = self.progress(now);
        5. * t * (1. - t) * (self.target - self.from).abs().min(1.)
    }

    fn change(&mut self, page: Page, tab: usize, now: f64, enabled: bool) {
        if self.page == Some(page) && enabled {
            return;
        }
        let animate = enabled && self.page.is_some();
        self.fold = None;
        if self.page == Some(Page::Settings) {
            let shown = self.unfolded(now);
            let shapes = std::mem::take(&mut self.previous);
            if let Some((area, button)) = self.panel.take()
                && animate
            {
                self.fold = Some(Fold {
                    from: shown,
                    to: button,
                    at: now,
                    // Until Settings has settled these belong to the page before.
                    shapes: if self.kept == self.page {
                        shapes.into_iter().skip(self.base).collect()
                    } else {
                        vec![]
                    },
                });
                debug_assert!(area.is_positive());
            }
        }
        let position = self.indicator(now);
        self.interrupted = animate && self.progress(now) < 1.;
        self.direction = match (self.page, page) {
            (Some(Page::Tab(a)), Page::Tab(b)) => (b as f32 - a as f32).signum(),
            _ => 0.,
        };
        self.page = Some(page);
        self.target = tab as f32;
        self.from = if animate { position } else { self.target };
        self.started = if animate { now } else { now - 1. };
    }

    pub fn begin(&mut self, ui: &mut Ui, page: Page, tab: usize, now: f64, enabled: bool) {
        self.change(page, tab, now, enabled);
        let t = self.progress(now);
        if t >= 1. {
            return;
        }
        ui.ctx().request_repaint();
        let p = ease(t);
        let grows = page == Page::Settings;
        let offset = if grows {
            Vec2::ZERO
        } else if self.direction == 0. {
            vec2(0., 13.)
        } else {
            vec2(23. * self.direction, 0.)
        } * (1. - p);
        // A fast second change retargets from the current indicator position.
        // Never bring an earlier page back into view after an interruption.
        if !self.interrupted && t < 0.65 {
            let mut painter = ui.painter().clone();
            painter.set_opacity((1. - t / 0.65).powi(2));
            for entry in &self.previous {
                let mut shape = entry.shape.clone();
                let delta = vec2(-self.direction * t * 10., 0.) - offset;
                shape.translate(delta);
                painter
                    .with_clip_rect(entry.clip_rect.translate(delta))
                    .add(shape);
            }
        }
        if grows {
            return;
        }
        let zoom = 1. - 0.012 * (1. - p);
        let offset = offset + ui.max_rect().center().to_vec2() * (1. - zoom);
        let layer = ui.layer_id();
        let base = ui
            .ctx()
            .layer_transform_to_global(layer)
            .unwrap_or_default();
        ui.ctx()
            .set_transform_layer(layer, base * emath::TSTransform::new(offset, zoom));
        ui.set_opacity(lerp(
            if self.interrupted {
                0.65..=1.
            } else {
                0.12..=1.
            },
            p,
        ));
    }

    /// Where the Settings panel is now, on its way out of the button.
    fn unfolded(&self, now: f64) -> Rect {
        let Some((area, button)) = self.panel else {
            return Rect::NOTHING;
        };
        bloom::between(button, area, bloom::spring(self.progress(now)))
    }
    /// Draw the glass of Settings and return a place for what is on it.
    pub fn unfold(&mut self, ui: &mut Ui, area: Rect, button: Rect) {
        let now = ui.input(|i| i.time);
        let button = self.panel.map_or(button, |p| p.1);
        self.panel = Some((area, button));
        let shown = self.unfolded(now);
        let t = self.progress(now);
        let radius = lerp(button.height() * 0.5..=20., (t * 2.).min(1.));
        ui.scope(|ui| {
            ui.set_opacity((t * 9.).min(1.));
            surface(ui, shown, radius as u8, Surface::Panel);
        });
        self.base = 0;
        ui.painter().for_each_shape(|s| {
            self.base += usize::from(!matches!(s.shape, Shape::Callback(_)));
        });
        if t < 1. {
            ui.set_clip_rect(shown.shrink(3.).intersect(ui.clip_rect()));
            ui.multiply_opacity(((t - 0.16) / 0.5).clamp(0., 1.));
        }
    }
    /// Draw Settings folding back into its button, over the next page.
    pub fn fold(&mut self, ui: &Ui, now: f64) {
        let Some(fold) = &self.fold else {
            return;
        };
        let t = ((now - fold.at) / FOLDING) as f32;
        if t >= 1. {
            self.fold = None;
            return;
        }
        let ctx = ui.ctx();
        ctx.request_repaint();
        let layer = LayerId::new(Order::Foreground, Id::new("fold"));
        let base = ctx
            .layer_transform_to_global(ui.layer_id())
            .unwrap_or_default();
        ctx.set_transform_layer(layer, base);
        let mut top = Ui::new(
            ctx.clone(),
            Id::new("fold"),
            UiBuilder::new().layer_id(layer).max_rect(ui.max_rect()),
        );
        let p = t * t * (3. - 2. * t);
        let shown = bloom::between(fold.from, fold.to, p);
        top.set_opacity(((1. - t) * 2.5).min(1.));
        let radius = lerp(20.0..=fold.to.height() * 0.5, p);
        surface(&top, shown, radius as u8, Surface::Panel);
        let mut painter = top.painter().clone();
        painter.set_opacity((1. - t * 2.4).max(0.).powi(2));
        for entry in &fold.shapes {
            painter
                .with_clip_rect(entry.clip_rect.intersect(shown.shrink(3.)))
                .add(entry.shape.clone());
        }
    }

    pub fn remember(&mut self, ui: &Ui, now: f64) {
        if self.progress(now) >= 1. {
            self.previous.clear();
            self.kept = self.page;
            // Never retain private camera frames for an outgoing transition.
            if self.page == Some(Page::Tab(4)) {
                return;
            }
            ui.painter().for_each_shape(|s| {
                // A GL callback cannot inherit the outgoing painter's fade.
                // Keep its rounded material coat, without replaying the lens.
                if !matches!(s.shape, Shape::Callback(_)) {
                    self.previous.push(s.clone());
                }
            });
        }
    }
}

pub fn enabled() -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
        };
        let mut value = 1i32;
        // The SPI query writes one BOOL. Do not alter Windows preferences.
        unsafe {
            SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut value).cast(), 0);
        }
        value != 0
    }
    #[cfg(not(windows))]
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fast_retarget_and_settle() {
        let mut m = Motion::default();
        m.change(Page::Tab(1), 1, 1., true);
        assert_eq!(m.indicator(1.), 1.);
        m.change(Page::Tab(4), 4, 2., true);
        let mid = m.indicator(2.05);
        assert!(mid > 1. && mid < 4.);
        m.change(Page::Tab(0), 0, 2.05, true);
        assert_eq!(m.indicator(2.05), mid);
        assert!(m.interrupted);
        assert_eq!(m.indicator(2.05 + DURATION + 0.01), 0.);
        m.change(Page::Tab(3), 3, 3., false);
        assert_eq!(m.indicator(3.), 3.);
    }
}
