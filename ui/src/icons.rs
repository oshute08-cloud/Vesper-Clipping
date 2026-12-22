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

pub fn gear(p: &Painter, c: Pos2, color: Color32) {
    let stroke = Stroke::new(1.55_f32, color);
    p.circle_stroke(c, 2.7, stroke);
    p.add(Shape::closed_line(
        (0..32)
            .map(|i| {
                let dir = Vec2::angled(i as f32 * std::f32::consts::TAU / 32.);
                c + dir * if i % 4 < 2 { 8.6 } else { 6.7 }
            })
            .collect(),
        stroke,
    ));
}
