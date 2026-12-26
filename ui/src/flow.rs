//! Studio's three panels take the shape of the video being made. One spring
//! moves every edge, so the gaps between them stay the same on the way.
use super::*;

const LEFT: f32 = 24.;
const TOP: f32 = 86.;
const GAP: f32 = 16.;
/// Space between a panel's edge and the picture inside.
pub const EDGE: f32 = 5.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    pub viewer: Rect,
    pub timeline: Rect,
    pub tools: Rect,
    /// How much of the recording's width is kept between blurred edges.
    pub whole: f32,
}
impl Plan {
    /// The arrangement that Customise starts from. Its picture is letterboxed.
    pub fn fixed(dx: f32, dy: f32, whole: f32) -> Self {
        Self {
            viewer: rect(LEFT, TOP, 872. + dx, 400. + dy),
            timeline: rect(LEFT, 502. + dy, 1352. + dx, 284.),
            tools: rect(916. + dx, TOP, 460., 400. + dy),
            whole,
        }
    }
    /// Fit the panels around a picture of this shape. Grading needs a tall
    /// tool panel, and an upright video deserves the full height.
    pub fn new(dx: f32, dy: f32, ratio: f32, whole: f32, grading: bool) -> Self {
        let base = Self::fixed(dx, dy, whole);
        let right = 1376. + dx;
        let hug = |height: f32, most: f32| {
            let width = (ratio * (height - 2. * EDGE) + 2. * EDGE).min(most);
            vec2(width, (width - 2. * EDGE) / ratio + 2. * EDGE)
        };
        let height = 700. + dy;
        if widgets::upright(dx, dy) {
            // One below the other, each as wide as the page.
            let wide = 1352. + dx;
            let size = hug(height - 284. - 460. - 2. * GAP, wide);
            let viewer = Rect::from_min_size(pos2(LEFT + (wide - size.x) * 0.5, TOP), size);
            let line = viewer.bottom() + GAP;
            let below = line + 284. + GAP;
            let most = if grading { 770. } else { 460. };
            return Self {
                viewer,
                timeline: rect(LEFT, line, wide, 284.),
                tools: rect(LEFT, below, wide, (TOP + height - below).min(most)),
                whole,
            };
        }
        if grading {
            let slot = base.viewer;
            return Self {
                viewer: Rect::from_center_size(slot.center(), hug(slot.height(), slot.width())),
                timeline: rect(LEFT, 502. + dy, 872. + dx, 284.),
                tools: rect(916. + dx, TOP, 460., height),
                whole,
            };
        }
        let upright = ratio < 0.7;
        let (room, most) = if upright {
            (height, ((1352. + dx) * 0.4).min(464. + dx))
        } else {
            (base.viewer.height(), 872. + dx)
        };
        let size = hug(room, most);
        let viewer = Rect::from_min_size(pos2(LEFT, TOP + (room - size.y) * 0.5), size);
        let beside = viewer.right() + GAP;
        let line = if upright { beside } else { LEFT };
        Self {
            viewer,
            timeline: rect(line, 502. + dy, right - line, 284.),
            tools: rect(beside, TOP, right - beside, 400. + dy),
            whole,
        }
    }
    fn values(&self) -> [f32; 13] {
        let [a, b, c] = [self.viewer, self.timeline, self.tools]
            .map(|r| [r.left(), r.top(), r.right(), r.bottom()]);
        std::array::from_fn(|i| match i {
            0..4 => a[i],
            4..8 => b[i - 4],
            8..12 => c[i - 8],
            _ => self.whole,
        })
    }
    fn from(v: [f32; 13]) -> Self {
        let r = |i: usize| Rect::from_min_max(pos2(v[i], v[i + 1]), pos2(v[i + 2], v[i + 3]));
        Self {
            viewer: r(0),
            timeline: r(4),
            tools: r(8),
            whole: v[12].clamp(0., 1.),
        }
    }
}

#[derive(Default)]
pub struct Flow {
    at: [f32; 13],
    speed: [f32; 13],
    size: Option<(f32, f32)>,
}
impl Flow {
    /// Move towards a plan. Returns the panels for this frame and whether
    /// they still move. A resized window follows at once.
    pub fn step(&mut self, size: (f32, f32), goal: Plan, animate: bool, dt: f32) -> (Plan, bool) {
        let target = goal.values();
        if !animate || self.size != Some(size) {
            self.size = Some(size);
            self.at = target;
            self.speed = [0.; 13];
            return (goal, false);
        }
        // Slightly under-damped: it arrives with a breath of overshoot.
        const PULL: f32 = 210.;
        const DRAG: f32 = 25.5;
        let steps = (dt.clamp(0., 0.05) / 0.002).ceil().max(1.);
        let h = dt.clamp(0., 0.05) / steps;
        for _ in 0..steps as usize {
            for i in 0..13 {
                self.speed[i] += ((target[i] - self.at[i]) * PULL - self.speed[i] * DRAG) * h;
                self.at[i] += self.speed[i] * h;
            }
        }
        let still = (0..13).all(|i| {
            let unit = if i == 12 { 0.004 } else { 0.15 };
            (target[i] - self.at[i]).abs() < unit && self.speed[i].abs() < unit * 20.
        });
        if still {
            self.at = target;
            self.speed = [0.; 13];
            return (goal, false);
        }
        (Plan::from(self.at), true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn panels_never_overlap_or_leave_the_page() {
        for (dx, dy) in [
            (0., 0.),
            (200., 40.),
            (0., 300.),
            (600., 340.),
            (0., 720.),
            (0., 1629.),
            (467., 2458.),
        ] {
            let page = rect(LEFT, TOP, 1352. + dx, 700. + dy).expand(0.1);
            for ratio in [9. / 16., 0.8, 1., 16. / 9.] {
                for grading in [false, true] {
                    let p = Plan::new(dx, dy, ratio, 0., grading);
                    let all = [p.viewer, p.timeline, p.tools];
                    for (i, a) in all.iter().enumerate() {
                        assert!(page.contains_rect(*a), "{ratio} {grading} {a:?}");
                        assert!(all[..i].iter().all(|b| !a.shrink(1.).intersects(*b)));
                    }
                    let inner = p.viewer.shrink(EDGE);
                    assert!((inner.width() / inner.height() - ratio).abs() < 0.01);
                    assert!(p.tools.width() > 455. && p.timeline.width() > 850.);
                }
            }
        }
    }
    #[test]
    fn a_change_of_shape_is_smooth_and_ends_exactly() {
        let (wide, tall) = (
            Plan::new(0., 0., 16. / 9., 0., false),
            Plan::new(0., 0., 9. / 16., 0., false),
        );
        let mut flow = Flow::default();
        assert_eq!(flow.step((0., 0.), wide, true, 0.01), (wide, false));
        let (mut last, mut frames) = (wide, 0);
        loop {
            let (now, moving) = flow.step((0., 0.), tall, true, 1. / 120.);
            // No jumps, and the gap never closes.
            assert!((now.viewer.right() - last.viewer.right()).abs() < 30.);
            assert!((now.tools.left() - now.viewer.right() - GAP).abs() < 0.05);
            last = now;
            frames += 1;
            if !moving {
                break;
            }
        }
        assert_eq!(last, tall);
        assert!((30..120).contains(&frames), "{frames}");
        // A resized window follows without a delay.
        let other = Plan::new(90., 0., 9. / 16., 0., false);
        assert_eq!(flow.step((90., 0.), other, true, 0.01), (other, false));
    }
}
