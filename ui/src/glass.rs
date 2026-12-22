//! A shared graphite backdrop, sampled through rounded optical surfaces.
//! Only app-generated lighting enters the lens, never the desktop or video.
use eframe::egui::{epaint::RectShape, *};

#[derive(Clone, Copy)]
pub enum Surface {
    Panel,
    Well,
    Control(f32),
    Bar,
    Lens,
    Pearl,
}

fn field(ctx: &Context, name: &'static str, sample: impl Fn(f32, f32) -> Color32) -> TextureId {
    let id = Id::new(("glass", name));
    if let Some(texture) = ctx.data(|d| d.get_temp::<TextureHandle>(id)) {
        return texture.id();
    }
    let n = if name == "graphite" { 512 } else { 128 };
    let mut image = ColorImage::new([n, n], Color32::TRANSPARENT);
    for (i, pixel) in image.pixels.iter_mut().enumerate() {
        *pixel = sample(
            (i % n) as f32 / (n - 1) as f32,
            (i / n) as f32 / (n - 1) as f32,
        );
    }
    let texture = ctx.load_texture(name, image, TextureOptions::LINEAR);
    let handle = texture.id();
    ctx.data_mut(|d| d.insert_temp(id, texture));
    handle
}

fn graphite(light: f32, alpha: u8) -> Color32 {
    let v = light.round() as u8;
    Color32::from_rgba_unmultiplied(v, v.saturating_add(1), v.saturating_add(3), alpha)
}

fn backdrop(ctx: &Context) -> TextureId {
    field(ctx, "graphite", |x, y| {
        let soft = |u: f32, v: f32| (-(u * u + v * v)).exp();
        let arc = y - 0.58 * (x - 0.74).powi(2) - 0.014;
        let band = x - 1.09 + 0.43 * y - 0.26 * y * y;
        let light = 8.
            + 29. * soft((x - 0.14) * 3.2, y * 3.4)
            + 31. * soft((x - 0.55) * 4.1, (arc + 0.03) * 9.)
            + 42. * soft((x - 0.49) * 5., arc * 45.)
            + 30. * soft(band * 12., (y - 0.35) * 2.3)
            + 13. * soft((x - 0.06) * 3., (y - 1.08) * 4.);
        Color32::from_rgb(light as u8, (light * 1.055) as u8, (light * 1.16) as u8)
    })
}

pub fn background(ui: &Ui) {
    let texture = backdrop(ui.ctx());
    ui.painter().image(
        texture,
        ui.max_rect(),
        Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
        Color32::WHITE,
    );
}

// Walk the rounded contour clockwise, sampling the long straight sections
// too so highlights can travel continuously from one corner to the next.
fn contour(r: Rect, radius: f32, mut visit: impl FnMut(Pos2, Vec2)) {
    let corners = [
        r.right_top() + vec2(-radius, radius),
        r.right_bottom() - Vec2::splat(radius),
        r.left_bottom() + vec2(radius, -radius),
        r.left_top() + Vec2::splat(radius),
    ];
    for (i, &center) in corners.iter().enumerate() {
        for k in 0..=12 {
            let angle = (i as f32 - 1. + k as f32 / 12.) * std::f32::consts::FRAC_PI_2;
            let normal = Vec2::angled(angle);
            visit(center + normal * radius, normal);
            if k == 12 {
                let side = corners[(i + 1) % 4] - center;
                let steps = (side.length() / 20.).ceil() as usize;
                for j in 1..steps {
                    visit(
                        center + normal * radius + side * (j as f32 / steps as f32),
                        normal,
                    );
                }
            }
        }
    }
}

fn stitch(mesh: &mut Mesh, rings: u32) {
    let n = mesh.vertices.len() as u32;
    for i in (0..n).step_by(rings as usize) {
        let j = (i + rings) % n;
        for k in 0..rings - 1 {
            mesh.add_triangle(i + k, j + k, i + k + 1);
            mesh.add_triangle(i + k + 1, j + k, j + k + 1);
        }
    }
}

fn edge(ui: &Ui, r: Rect, radius: f32, strength: f32, raised: bool) {
    let ctx = ui.ctx();
    let t = ctx
        .layer_transform_to_global(ui.layer_id())
        .unwrap_or_default();
    let px = 1. / (ctx.pixels_per_point() * t.scaling);
    let pointer = if raised && ui.style().animation_time > 0. {
        ctx.pointer_hover_pos()
            .map(|p| t.inverse() * p)
            .filter(|p| r.expand(110.).contains(*p))
    } else {
        None
    };
    let mut mesh = Mesh::default();
    contour(r, radius, |position, normal| {
        let u = (position.x - r.left()) / r.width();
        let dot = normal.dot(vec2(-0.57, -0.82));
        let falloff = if normal.y < 0. { 1. - u } else { u };
        let specular = dot.max(0.).powi(3) + 0.68 * (-dot).max(0.).powi(4);
        let glint = pointer.map_or(0., |p| (1. - p.distance(position) / 110.).max(0.).powi(3));
        let light = strength * (0.12 + specular * (0.25 + 0.82 * falloff)) + 135. * glint;
        for (inset, alpha) in [(0., 0.), (px * 0.7, 1.), (px + 0.6, 0.16), (3. + px, 0.)] {
            let v = (light * alpha) as u8;
            mesh.colored_vertex(
                position - normal * inset,
                Color32::from_rgba_premultiplied(v, v, v, v),
            );
        }
    });
    stitch(&mut mesh, 4);
    ui.painter().add(mesh);
}

fn refract(ui: &Ui, r: Rect, radius: f32) {
    let ctx = ui.ctx();
    let t = ctx
        .layer_transform_to_global(ui.layer_id())
        .unwrap_or_default();
    let screen = ctx.screen_rect();
    let mut mesh = Mesh::with_texture(backdrop(ctx));
    // The outside rim draws light from farther along the normal. Return to
    // a flat mapping towards the middle, away from the label.
    contour(r, radius, |p, normal| {
        for (depth, bend, alpha) in [
            (0., 0., 0),
            (0.07, 1.55, 230),
            (0.23, 0.52, 220),
            (0.6, 0., 190),
        ] {
            let pos = p - normal * (radius * depth);
            let sample = t * (pos - normal * (bend * radius));
            let uv = ((sample - screen.min) / screen.size()).to_pos2();
            mesh.vertices.push(epaint::Vertex {
                pos,
                uv,
                color: Color32::from_rgba_premultiplied(alpha, alpha, alpha, alpha),
            });
        }
    });
    stitch(&mut mesh, 4);
    let n = mesh.vertices.len() as u32;
    let uv = ((t * r.center() - screen.min) / screen.size()).to_pos2();
    mesh.vertices.push(epaint::Vertex {
        pos: r.center(),
        uv,
        color: Color32::from_rgba_premultiplied(190, 190, 190, 190),
    });
    for i in (3..n).step_by(4) {
        mesh.add_triangle(i, (i + 4) % n, n);
    }
    ui.painter().add(mesh);
}

pub fn surface(ui: &Ui, r: Rect, radius: u8, kind: Surface) {
    let (texture, strength) = match kind {
        Surface::Panel => (
            field(ui.ctx(), "frost", |x, y| {
                graphite(
                    21. + 19. * (1. - y).powi(3) * (1. - 0.72 * x) + 6. * (x * y).powi(2),
                    190,
                )
            }),
            84.,
        ),
        Surface::Well => (
            field(ui.ctx(), "smoke", |x, y| {
                graphite(12. + 7. * (1. - x) * (1. - y) + 4. * x * y, 234)
            }),
            44.,
        ),
        Surface::Control(active) => (
            field(ui.ctx(), "control", |x, y| {
                graphite(
                    33. + 15. * (1. - y).powi(4) + 7. * (1. - x) + 9. * y.powi(6),
                    175,
                )
            }),
            90. + active * 41.,
        ),
        Surface::Bar => (
            field(ui.ctx(), "bar", |x, y| {
                graphite(19. + 18. * (1. - y).powi(4) + 6. * x, 136)
            }),
            161.,
        ),
        Surface::Lens => (
            field(ui.ctx(), "lens", |x, y| {
                graphite(
                    67. + 30. * (1. - y).powi(5) + 24. * y.powi(6) + 13. * (1. - x),
                    124,
                )
            }),
            223.,
        ),
        Surface::Pearl => (
            field(ui.ctx(), "pearl", |x, y| {
                graphite(
                    207. + 31. * (1. - y).powi(2) + 16. * (1. - x) + 11. * y.powi(4),
                    251,
                )
            }),
            250.,
        ),
    };
    let panel = matches!(kind, Surface::Panel);
    if !matches!(kind, Surface::Well) {
        let shadow = epaint::Shadow {
            offset: [0, if panel { 7 } else { 3 }],
            blur: if panel { 21 } else { 7 },
            spread: 0,
            color: Color32::from_black_alpha(if panel { 88 } else { 58 }),
        };
        ui.painter().add(shadow.as_shape(r, radius));
    }
    if matches!(kind, Surface::Bar | Surface::Lens) {
        refract(ui, r, radius as f32);
    }
    ui.painter().add(
        RectShape::filled(r, radius, Color32::WHITE)
            .with_texture(texture, Rect::from_min_max(Pos2::ZERO, pos2(1., 1.))),
    );
    if let Surface::Control(active) = kind {
        ui.painter()
            .rect_filled(r, radius, Color32::from_white_alpha((active * 6.) as u8));
    }
    edge(
        ui,
        r,
        radius as f32,
        strength,
        !matches!(kind, Surface::Panel | Surface::Well),
    );
}
