//! The only sampled textures are soft light fields. Text, silhouettes and
//! reflections are rasterised at the current window density.
use eframe::egui::{epaint::RectShape, *};

#[derive(Clone, Copy)]
pub enum Surface {
    Panel,
    Well,
    Control(f32),
    Lens,
    Pearl,
}

fn field(ctx: &Context, name: &'static str, sample: impl Fn(f32, f32) -> Color32) -> TextureId {
    let id = Id::new(("glass", name));
    if let Some(texture) = ctx.data(|d| d.get_temp::<TextureHandle>(id)) {
        return texture.id();
    }
    const N: usize = 192;
    let mut image = ColorImage::new([N, N], Color32::TRANSPARENT);
    for (i, pixel) in image.pixels.iter_mut().enumerate() {
        *pixel = sample(
            (i % N) as f32 / (N - 1) as f32,
            (i / N) as f32 / (N - 1) as f32,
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

pub fn background(ui: &Ui) {
    let texture = field(ui.ctx(), "graphite", |x, y| {
        let soft = |u: f32, v: f32| (-(u * u + v * v)).exp();
        let light = 7.
            + 24. * soft((x - 0.12) * 2.6, (y + 0.14) * 3.3)
            + 16. * soft((x - 0.96) * 3.3, (y - 0.62) * 2.1)
            + 7. * soft((x + 0.2 * y - 0.87) * 6., y * 2.);
        graphite(light, 255)
    });
    ui.painter().image(
        texture,
        ui.max_rect(),
        Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
        Color32::WHITE,
    );
}

// A narrow, anti-aliased highlight follows the curved edge. Two opposing
// lights catch the upper left and lower right, fading along the sides.
fn edge(ui: &Ui, r: Rect, radius: f32, strength: f32) {
    let px = 1. / ui.ctx().pixels_per_point();
    let mut mesh = Mesh::default();
    let corners = [
        r.right_top() + vec2(-radius, radius),
        r.right_bottom() - Vec2::splat(radius),
        r.left_bottom() + vec2(radius, -radius),
        r.left_top() + Vec2::splat(radius),
    ];
    for (i, center) in corners.into_iter().enumerate() {
        for k in 0..=12 {
            let angle = (i as f32 - 1. + k as f32 / 12.) * std::f32::consts::FRAC_PI_2;
            let normal = Vec2::angled(angle);
            let dot = normal.dot(vec2(-0.50, -0.866));
            let brightness = 0.17 + 0.83 * dot.max(0.).powi(3) + 0.44 * (-dot).max(0.).powi(5);
            for (inset, alpha) in [(0., 0.), (0.55, 1.), (1.1 + px * 0.6, 0.)] {
                let v = (strength * brightness * alpha) as u8;
                let color = Color32::from_rgba_premultiplied(v, v, v, v);
                mesh.colored_vertex(center + normal * (radius - inset), color);
            }
        }
    }
    let n = mesh.vertices.len() as u32;
    for i in (0..n).step_by(3) {
        let j = (i + 3) % n;
        for k in 0..2 {
            mesh.add_triangle(i + k, j + k, i + k + 1);
            mesh.add_triangle(i + k + 1, j + k, j + k + 1);
        }
    }
    ui.painter().add(mesh);
}

pub fn surface(ui: &Ui, r: Rect, radius: u8, kind: Surface) {
    let (texture, strength) = match kind {
        Surface::Panel => (
            field(ui.ctx(), "frost", |x, y| {
                graphite(
                    24. + 23. * (1. - y).powi(3) * (1. - 0.65 * x) + 8. * (x * y).powi(2),
                    209,
                )
            }),
            125.,
        ),
        Surface::Well => (
            field(ui.ctx(), "smoke", |x, y| {
                graphite(12. + 7. * (1. - x) * (1. - y) + 4. * x * y, 234)
            }),
            62.,
        ),
        Surface::Control(active) => (
            field(ui.ctx(), "control", |x, y| {
                graphite(
                    38. + 18. * (1. - y).powi(3) + 7. * (1. - x) + 6. * y.powi(6),
                    192,
                )
            }),
            77. + active * 48.,
        ),
        Surface::Lens => (
            field(ui.ctx(), "lens", |x, y| {
                graphite(
                    62. + 43. * (1. - y).powi(3) + 21. * y.powi(5) + 14. * (1. - x),
                    215,
                )
            }),
            205.,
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
    ui.painter().add(
        RectShape::filled(r, radius, Color32::WHITE)
            .with_texture(texture, Rect::from_min_max(Pos2::ZERO, pos2(1., 1.))),
    );
    if let Surface::Control(active) = kind {
        ui.painter()
            .rect_filled(r, radius, Color32::from_white_alpha((active * 6.) as u8));
    }
    edge(ui, r, radius as f32, strength);
}
