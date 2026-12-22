//! Paint the previous page briefly, without running its widgets a second time.
use eframe::egui::{epaint::ClippedShape, *};

const DURATION: f64 = 0.16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Tab(usize),
    Settings,
    Editor,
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
}

fn ease(t: f32) -> f32 {
    1. - (1. - t).powi(3)
}

impl Motion {
    pub fn initialized(&self) -> bool {
        self.page.is_some()
    }

    fn progress(&self, now: f64) -> f32 {
        ((now - self.started) / DURATION).clamp(0., 1.) as f32
    }

    pub fn indicator(&self, now: f64) -> f32 {
        lerp(self.from..=self.target, ease(self.progress(now)))
    }

    pub fn stretch(&self, now: f64) -> f32 {
        let t = self.progress(now);
        4. * t * (1. - t) * (self.target - self.from).abs().min(1.)
    }

    fn change(&mut self, page: Page, tab: usize, now: f64, enabled: bool) {
        if self.page == Some(page) && enabled {
            return;
        }
        let animate = enabled && self.page.is_some();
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
        let offset = if self.direction == 0. {
            vec2(0., 6.)
        } else {
            vec2(12. * self.direction, 0.)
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
        let layer = ui.layer_id();
        let base = ui
            .ctx()
            .layer_transform_to_global(layer)
            .unwrap_or_default();
        ui.ctx()
            .set_transform_layer(layer, base * emath::TSTransform::from_translation(offset));
        ui.set_opacity(lerp(
            if self.interrupted {
                0.65..=1.
            } else {
                0.12..=1.
            },
            p,
        ));
    }

    pub fn remember(&mut self, ui: &Ui, now: f64) {
        if self.progress(now) >= 1. {
            self.previous.clear();
            ui.painter()
                .for_each_shape(|s| self.previous.push(s.clone()));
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
        assert_eq!(m.indicator(2.22), 0.);
        m.change(Page::Tab(3), 3, 3., false);
        assert_eq!(m.indicator(3.), 3.);
    }
}
