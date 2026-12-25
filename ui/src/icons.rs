//! Small vector glyphs in the same coordinate space as the tab labels.
use eframe::egui::*;

pub fn tab(p: &Painter, i: usize, c: Pos2, color: Color32) {
    let stroke = Stroke::new(1.55_f32, color);
    let point = |x, y| c + vec2(x, y);
    let frame = |center, w, h, radius| {
        p.rect_stroke(
            Rect::from_center_size(center, vec2(w, h)),
            radius,
            stroke,
            StrokeKind::Middle,
        );
    };
    match i {
        0 => {
            p.line(
                vec![point(-9., -1.), point(0., -8.5), point(9., -1.)],
                stroke,
            );
            p.line(
                vec![
                    point(-7., -2.),
                    point(-7., 7.),
                    point(-2., 7.),
                    point(-2., 1.),
                    point(2., 1.),
                    point(2., 7.),
                    point(7., 7.),
                    point(7., -2.),
                ],
                stroke,
            );
        }
        1 => {
            for x in [-4.75, 4.75] {
                for y in [-4.75, 4.75] {
                    frame(point(x, y), 6., 6., 2);
                }
            }
        }
        2 => {
            frame(c, 17., 14., 4);
            p.circle_filled(c, 3.25, color);
        }
        3 => {
            for (y, x) in [(-6., -3.), (0., 3.), (6., -3.)] {
                p.line_segment([point(-8., y), point(x - 2., y)], stroke);
                p.line_segment([point(x + 2., y), point(8., y)], stroke);
                p.circle_stroke(point(x, y), 2., stroke);
            }
        }
        _ => {
            p.circle_filled(c, 1.9, color);
            for radius in [5., 8.5] {
                for side in [-1., 1.] {
                    p.line(
                        (0..=12)
                            .map(|n| c + Vec2::angled((n as f32 - 6.) * 0.145) * side * radius)
                            .collect(),
                        stroke,
                    );
                }
            }
        }
    }
}

/// The sections of Settings, in their order.
pub fn section(p: &Painter, i: usize, c: Pos2, color: Color32) {
    let stroke = Stroke::new(1.5_f32, color);
    let at = |x: f32, y: f32| c + vec2(x, y);
    let line = |points: &[(f32, f32)]| {
        p.line(points.iter().map(|v| at(v.0, v.1)).collect(), stroke);
    };
    match i {
        0 => {
            for (y, x) in [(-5., 3.), (5., -3.)] {
                line(&[(-8., y), (x - 2.5, y)]);
                line(&[(x + 2.5, y), (8., y)]);
                p.circle_stroke(at(x, y), 2.5, stroke);
            }
        }
        1 => {
            p.circle_stroke(c, 8., stroke);
            p.circle_filled(c, 3.6, color);
        }
        2 => {
            // A picture in the corner of another.
            let r = Rect::from_center_size(c, vec2(18., 13.));
            p.rect_stroke(r, 2, stroke, StrokeKind::Middle);
            let r = Rect::from_center_size(at(4.5, 2.5), vec2(6., 4.5));
            p.rect_filled(r, 1, color);
        }
        3 => {
            for (x, h) in [(-7., 3.), (-3.5, 6.5), (0., 9.), (3.5, 5.), (7., 2.5)] {
                line(&[(x, -h), (x, h)]);
            }
        }
        4 => {
            let r = Rect::from_center_size(c, vec2(18., 13.));
            p.rect_stroke(r, 3, stroke, StrokeKind::Middle);
            for x in [-5., 0., 5.] {
                p.circle_filled(at(x, -2.5), 1., color);
            }
            line(&[(-4., 2.8), (4., 2.8)]);
        }
        5 => {
            for y in [-5., 3.] {
                let r = Rect::from_center_size(at(0., y + 1.), vec2(17., 7.));
                p.rect_stroke(r, 2, stroke, StrokeKind::Middle);
                p.circle_filled(at(5., y + 1.), 1.1, color);
            }
        }
        6 => {
            p.circle_stroke(c, 8., stroke);
            for k in 0..9 {
                let x = k as f32 * 0.9;
                let h = (64. - x * x).max(0.).sqrt();
                line(&[(x, -h), (x, h)]);
            }
        }
        _ => {
            let r = Rect::from_center_size(at(0., -2.), vec2(18., 12.));
            p.rect_stroke(r, 2, stroke, StrokeKind::Middle);
            line(&[(-4.5, 8.), (4.5, 8.)]);
            line(&[(0., 4.), (0., 8.)]);
        }
    }
}

pub fn gear(p: &Painter, c: Pos2, color: Color32, turn: f32) {
    let stroke = Stroke::new(1.55_f32, color);
    p.circle_stroke(c, 2.7, stroke);
    p.add(Shape::closed_line(
        (0..32)
            .map(|i| {
                let dir = Vec2::angled(turn + i as f32 * std::f32::consts::TAU / 32.);
                c + dir * if i % 4 < 2 { 8.6 } else { 6.7 }
            })
            .collect(),
        stroke,
    ));
}

/// One symbol which folds between a play triangle (0) and pause bars (1).
#[cfg(windows)]
pub fn play_pause(p: &Painter, c: Pos2, t: f32, color: Color32) {
    // Each half is a quad. The triangle's halves meet on its centre line.
    let halves = [
        (
            [(-6., -9.5), (1.5, -4.75), (1.5, 4.75), (-6., 9.5)],
            [(-7., -9.), (-2.2, -9.), (-2.2, 9.), (-7., 9.)],
        ),
        (
            [(1.4, -4.81), (9., 0.), (9., 0.), (1.4, 4.81)],
            [(2.2, -9.), (7., -9.), (7., 9.), (2.2, 9.)],
        ),
    ];
    for (play, pause) in halves {
        let points = (0..4)
            .map(|i| {
                let (a, b) = (play[i], pause[i]);
                c + vec2(lerp(a.0..=b.0, t), lerp(a.1..=b.1, t))
            })
            .collect::<Vec<_>>();
        p.add(Shape::convex_polygon(points, color, Stroke::NONE));
    }
}

/// A step to the neighbouring frame.
#[cfg(windows)]
pub fn frame(p: &Painter, c: Pos2, forward: bool, color: Color32) {
    let s = if forward { 1. } else { -1. };
    let stroke = Stroke::new(1.9_f32, color);
    p.line_segment([c + vec2(-5. * s, -6.5), c + vec2(-5. * s, 6.5)], stroke);
    let at = |x: f32, y: f32| c + vec2(x * s, y);
    let mut points = vec![at(-1., -6.5), at(7., 0.), at(-1., 6.5)];
    if !forward {
        points.reverse();
    }
    p.add(Shape::convex_polygon(points, color, Stroke::NONE));
}

/// Five seconds along an open circular arrow.
#[cfg(windows)]
pub fn skip(p: &Painter, c: Pos2, forward: bool, color: Color32) {
    use std::f32::consts::{FRAC_PI_2, TAU};
    let s = if forward { 1. } else { -1. };
    let stroke = Stroke::new(1.7_f32, color);
    let at = |angle: f32, r: f32| c + vec2(angle.cos() * r * s, angle.sin() * r);
    p.line(
        (0..=28)
            .map(|i| at(-FRAC_PI_2 + 0.62 + i as f32 / 28. * (TAU - 0.62), 10.5))
            .collect(),
        stroke,
    );
    let tip = c + vec2(5.5 * s, -10.5);
    let mut points = vec![tip, c + vec2(-0.5 * s, -14.4), c + vec2(-0.5 * s, -6.6)];
    if forward {
        points.reverse();
    }
    p.add(Shape::convex_polygon(points, color, Stroke::NONE));
    p.text(
        c + vec2(0., 0.5),
        Align2::CENTER_CENTER,
        "5",
        FontId::proportional(12.),
        color,
    );
}

#[cfg(windows)]
pub fn speaker(p: &Painter, c: Pos2, muted: bool, color: Color32) {
    let stroke = Stroke::new(1.7_f32, color);
    let at = |x: f32, y: f32| c + vec2(x, y);
    p.add(Shape::convex_polygon(
        vec![at(-9., -3.2), at(-5., -3.2), at(-5., 3.2), at(-9., 3.2)],
        color,
        Stroke::NONE,
    ));
    p.add(Shape::convex_polygon(
        vec![at(-5.2, -3.2), at(0., -7.6), at(0., 7.6), at(-5.2, 3.2)],
        color,
        Stroke::NONE,
    ));
    if muted {
        p.line_segment([at(3.8, -3.6), at(10.6, 3.6)], stroke);
        p.line_segment([at(10.6, -3.6), at(3.8, 3.6)], stroke);
    } else {
        for r in [4.6, 8.8] {
            p.line(
                (0..=10)
                    .map(|i| at(1., 0.) + Vec2::angled((i as f32 / 10. - 0.5) * 1.75) * r)
                    .collect(),
                stroke,
            );
        }
    }
}

/// Corner brackets, pointing outwards to expand and inwards to return.
#[cfg(windows)]
pub fn expand(p: &Painter, c: Pos2, full: bool, color: Color32) {
    let stroke = Stroke::new(1.8_f32, color);
    let (corner, arm) = if full { (2.8, 8.4) } else { (8., 2.6) };
    for x in [-1., 1.] {
        for y in [-1., 1.] {
            p.line(
                vec![
                    c + vec2(x * arm, y * corner),
                    c + vec2(x * corner, y * corner),
                    c + vec2(x * corner, y * arm),
                ],
                stroke,
            );
        }
    }
}
/// A bent arrow for undo, mirrored for redo.
pub fn undo(p: &Painter, c: Pos2, forward: bool, color: Color32) {
    let flip = if forward { -1. } else { 1. };
    let at = |x: f32, y: f32| c + vec2(x * flip, y);
    let stroke = Stroke::new(1.8_f32, color);
    let mut line = vec![at(-6., -3.)];
    for i in 0..=10 {
        let turn = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 10.;
        line.push(at(2. + 4.5 * turn.cos(), 1.5 + 4.5 * turn.sin()));
    }
    line.push(at(-3., 6.));
    p.add(Shape::line(line, stroke));
    p.line_segment([at(-6., -3.), at(-2., -7.)], stroke);
    p.line_segment([at(-6., -3.), at(-2., 1.)], stroke);
}
