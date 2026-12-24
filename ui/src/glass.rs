//! A shared graphite backdrop, sampled through rounded optical surfaces.
//! Only local wallpaper textures enter the lens. No screen or video readback.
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
    let n = if matches!(name, "graphite" | "orchid" | "glacier" | "ember") {
        1024
    } else if name.ends_with("-haze") {
        512
    } else {
        128
    };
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
    Color32::from_rgba_unmultiplied(v, v, v, alpha)
}

#[derive(Clone)]
enum Picture {
    Loading,
    Ready(TextureHandle, TextureHandle),
    Failed,
}
#[derive(Clone, Copy)]
pub struct Light {
    sharp: TextureId,
    soft: TextureId,
    uv: Rect,
    dim: u8,
}
fn decode(path: &std::path::Path) -> Option<(ColorImage, ColorImage)> {
    use image::{ImageReader, imageops::FilterType};
    if !path.is_file() || path.metadata().ok()?.len() > 50 * 1024 * 1024 {
        return None;
    }
    let mut reader = ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(12000);
    limits.max_image_height = Some(12000);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let src = reader.decode().ok()?;
    let image = if src.width() > 3840 || src.height() > 2160 {
        src.resize(3840, 2160, FilterType::Triangle)
    } else {
        src
    };
    let blur = image.resize(480, 270, FilterType::Triangle).blur(3.6);
    let convert = |pic: image::DynamicImage| {
        let raw = pic.into_rgba8();
        ColorImage::from_rgba_unmultiplied(
            [raw.width() as usize, raw.height() as usize],
            raw.as_raw(),
        )
    };
    Some((convert(image), convert(blur)))
}

fn picture(ctx: &Context, path: &std::path::Path) -> Picture {
    let key = Id::new(("wallpaper", path));
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| {
        let used = d.get_temp_mut_or_default::<Vec<(Id, u64)>>(Id::new("wallpapers"));
        match used.iter_mut().find(|(k, _)| *k == key) {
            Some((_, last)) => *last = pass,
            None => used.push((key, pass)),
        }
    });
    if let Some(p) = ctx.data(|d| d.get_temp::<Picture>(key)) {
        return p;
    }
    ctx.data_mut(|d| d.insert_temp(key, Picture::Loading));
    let path = path.to_owned();
    let context = ctx.clone();
    std::thread::spawn(move || {
        let p = if let Some((a, b)) = decode(&path) {
            Picture::Ready(
                context.load_texture("background", a, TextureOptions::LINEAR),
                context.load_texture("diffusion", b, TextureOptions::LINEAR),
            )
        } else {
            Picture::Failed
        };
        context.data_mut(|d| {
            if matches!(d.get_temp::<Picture>(key), Some(Picture::Loading)) {
                d.insert_temp(key, p);
            }
        });
        context.request_repaint();
    });
    Picture::Loading
}
/// Drop pictures that nothing drew lately. Call once at the end of a frame.
pub fn tidy(ctx: &Context) {
    let pass = ctx.cumulative_pass_nr();
    let now = ctx.input(|i| i.time);
    let fading = ctx
        .data(|d| d.get_temp::<(Light, f64)>(Id::new("paper-transition")))
        .is_some_and(|(_, at)| ctx.style().animation_time > 0. && now - at < 0.3);
    let mut stale = false;
    ctx.data_mut(|d| {
        let mut used = d
            .get_temp::<Vec<(Id, u64)>>(Id::new("wallpapers"))
            .unwrap_or_default();
        used.retain(|&(key, last)| {
            let keep = fading || pass - last < 3;
            if !keep {
                d.remove::<Picture>(key);
            }
            stale |= keep && last != pass;
            keep
        });
        d.insert_temp(Id::new("wallpapers"), used);
    });
    if stale {
        ctx.request_repaint();
    }
}
#[cfg(windows)]
pub fn scene_picture(ctx: &Context, path: &std::path::Path) -> Result<TextureHandle, &'static str> {
    match picture(ctx, path) {
        Picture::Ready(sharp, _) => Ok(sharp),
        Picture::Loading => Err("Loading backdrop…"),
        Picture::Failed => Err("Backdrop unavailable · Choose another image"),
    }
}

pub const LOADING: &str = "Loading picture…";
pub fn picture_status(ctx: &Context) -> &'static str {
    ctx.data(|d| d.get_temp::<&'static str>(Id::new("picture-status")))
        .unwrap_or("")
}

fn ribbons(ctx: &Context, palette: u8, diffuse: bool) -> TextureId {
    field(
        ctx,
        if diffuse {
            ["graphite-haze", "glacier-haze", "orchid-haze", "ember-haze"]
        } else {
            ["graphite", "glacier", "orchid", "ember"]
        }[palette as usize],
        |x, y| {
            let ridge = |d: f32, w: f32| 1. / (1. + (d / w).powi(2));
            // Break up 8-bit contours in the long dark gradients.
            let noise = ((x * 1291.7 + y * 7873.3).sin() * 43758.547).rem_euclid(1.);
            let a = y - 0.075 - 0.57 * (x - 0.73).powi(2) + 0.076 * (6.4 * x).sin();
            let b = x - 1.04 + 0.53 * y - 0.19 * y * y;
            let c = y - 1.06 + 0.67 * x - 0.14 * (5. * x).sin();
            let bloom = ridge(a, 0.14) * 0.64 + ridge(b, 0.13) * 0.62 + ridge(c, 0.23) * 0.48;
            let silk = if diffuse {
                0.34 * ridge(a, 0.029) + 0.26 * ridge(b, 0.032) + 0.21 * ridge(c, 0.041)
            } else {
                0.61 * ridge(a, 0.013)
                    + 0.45 * ridge(b, 0.016)
                    + 0.25 * ridge(c, 0.024)
                    + 0.27 * ridge(a + 0.032, 0.004)
                    + 0.15 * ridge(c - 0.045, 0.005)
            };
            let (base, accent) = match palette {
                1 => ([38., 120., 156.], [175., 246., 232.]),
                2 => ([95., 66., 151.], [246., 178., 232.]),
                3 => ([145., 64., 49.], [251., 192., 123.]),
                _ => ([85., 85., 86.], [191., 192., 193.]),
            };
            let [r, g, b] =
                std::array::from_fn(|i| (11. + base[i] * bloom + accent[i] * silk + noise) as u8);
            Color32::from_rgb(r, g, b)
        },
    )
}
pub fn background(ui: &Ui, palette: u8, path: Option<&std::path::Path>, dim: u8) {
    let ctx = ui.ctx();
    let rect = ui.max_rect();
    let custom = path.map(|p| picture(ctx, p));
    let mut status = "";
    let (sharp, soft, uv) = if let Some(Picture::Ready(a, b)) = &custom {
        let size = a.size_vec2();
        let cover = (rect.width() / size.x).max(rect.height() / size.y);
        (
            a.id(),
            b.id(),
            Rect::from_center_size(pos2(0.5, 0.5), rect.size() / (size * cover)),
        )
    } else {
        status = match custom {
            Some(Picture::Loading) => LOADING,
            Some(Picture::Failed) => "Cannot open picture. Choose a smaller PNG or JPEG.",
            _ => "",
        };
        let tex = ribbons(ctx, palette, false);
        (
            tex,
            ribbons(ctx, palette, true),
            Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
        )
    };
    let dim = [158, 128, 92, 56][dim as usize];
    let now = ctx.input(|i| i.time);
    let transition = ctx.data_mut(|d| {
        let key = Id::new("paper-transition");
        if let Some(old) = d.get_temp::<Light>(Id::new("optics"))
            && (old.sharp != sharp || old.dim != dim)
        {
            d.insert_temp(key, (old, now));
        }
        d.get_temp::<(Light, f64)>(key)
    });
    ctx.data_mut(|d| {
        d.insert_temp(Id::new("picture-status"), status);
        d.insert_temp(
            Id::new("optics"),
            Light {
                sharp,
                soft,
                uv,
                dim,
            },
        );
    });
    let mut strength = 1.;
    if let Some((old, stamp)) = transition
        && ui.style().animation_time > 0.
        && !crate::optics::Frame::get(ctx).light
        && now - stamp < 0.28
    {
        ui.painter()
            .image(old.sharp, rect, old.uv, Color32::from_gray(old.dim));
        strength = emath::easing::quadratic_in_out(((now - stamp) / 0.28).clamp(0., 1.) as f32);
        ctx.request_repaint();
    }
    ui.painter().image(
        sharp,
        rect,
        uv,
        Color32::from_gray(dim).gamma_multiply(strength),
    );
}

/// Let following surfaces refract a picture placed at `area` on the screen.
/// Returns the wallpaper state for `restore`.
#[cfg(windows)]
pub fn scene(ctx: &Context, sharp: TextureId, soft: TextureId, area: Rect) -> Option<Light> {
    let screen = ctx.screen_rect();
    let size = area.size().max(Vec2::splat(1.));
    let uv = |p: Pos2| ((p - area.min) / size).to_pos2();
    let light = Light {
        sharp,
        soft,
        uv: Rect::from_min_max(uv(screen.min), uv(screen.max)),
        dim: 225,
    };
    ctx.data_mut(|d| {
        let key = Id::new("optics");
        let previous = d.get_temp(key);
        d.insert_temp(key, light);
        previous
    })
}
#[cfg(windows)]
pub fn restore(ctx: &Context, light: Option<Light>) {
    ctx.data_mut(|d| match light {
        Some(light) => d.insert_temp(Id::new("optics"), light),
        None => d.remove::<Light>(Id::new("optics")),
    });
}

pub fn set_finish(ui: &Ui, tint: Color32, frost: u8) {
    let key = ui.layer_id().id.with("finish");
    ui.ctx().data_mut(|d| d.insert_temp(key, (tint, frost)));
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
            .filter(|p| r.expand(155.).contains(*p))
    } else {
        None
    };
    let mut mesh = Mesh::default();
    contour(r, radius, |position, normal| {
        let u = (position.x - r.left()) / r.width();
        let direction = pointer.map_or(vec2(-0.57, -0.82), |p| {
            let shift = ((p - r.center()) / r.size()).clamp(Vec2::splat(-0.6), Vec2::splat(0.6));
            (vec2(-0.57, -0.82) + shift * 0.62).normalized()
        });
        let dot = normal.dot(direction);
        let falloff = if normal.y < 0. { 1. - u } else { u };
        let specular = dot.max(0.).powi(3) + 0.68 * (-dot).max(0.).powi(4);
        let glint = pointer.map_or(0., |p| (1. - p.distance(position) / 110.).max(0.).powi(3));
        let light = strength * (0.16 + specular * (0.25 + 0.82 * falloff)) + 135. * glint;
        for (inset, alpha) in [
            (0., 0.),
            (px * 0.7, 1.),
            (px + 0.6, 0.22),
            (2.6 + px, 0.),
            (4.8 + px, 0.095),
            (8. + px, 0.),
        ] {
            let v = (light * alpha) as u8;
            mesh.colored_vertex(
                position - normal * inset.min(radius),
                Color32::from_rgba_premultiplied(v, v, v, v),
            );
        }
    });
    stitch(&mut mesh, 6);
    ui.painter().add(mesh);
}

fn refract(ui: &Ui, r: Rect, radius: f32, power: f32, frost: u8) {
    let ctx = ui.ctx();
    let Some(light) = ctx.data(|d| d.get_temp::<Light>(Id::new("optics"))) else {
        return;
    };
    let t = ctx
        .layer_transform_to_global(ui.layer_id())
        .unwrap_or_default();
    let screen = ctx.screen_rect();
    let sample =
        |pos: Pos2| light.uv.min + light.uv.size() * ((t * pos - screen.min) / screen.size());
    let mut body = Mesh::with_texture(light.soft);
    let mut rim = Mesh::with_texture(light.sharp);
    let focus = if ui.style().animation_time > 0. {
        ctx.pointer_hover_pos().map(|p| t.inverse() * p)
    } else {
        None
    };
    let base = light.dim as f32 / 255.;
    // A rounded bevel folds the sampled field back on itself. The smooth
    // centre stays planar, so text laid over the glass remains undistorted.
    const PROFILE: [(f32, f32, f32); 8] = [
        (0., -0.16, 0.),
        (0.035, -0.32, 0.92),
        (0.085, 1.72, 0.94),
        (0.16, 1.08, 0.82),
        (0.27, 0.51, 0.57),
        (0.42, 0.22, 0.30),
        (0.62, 0.05, 0.08),
        (0.8, 0., 0.),
    ];
    contour(r, radius, |p, n| {
        let glow = focus.map_or(0., |f| (1. - f.distance(p) / 165.).max(0.).powi(2));
        let curve = radius * power * (1. + 0.37 * glow);
        for (depth, offset, amount) in PROFILE {
            let pos = p - n * (depth * radius);
            let uv = sample(pos - n * (curve * offset));
            let alpha = (amount * 255.) as u8;
            let v = (alpha as f32 * (base + 0.22 + glow * 0.12).min(1.)) as u8;
            rim.vertices.push(epaint::Vertex {
                pos,
                uv,
                color: Color32::from_rgba_premultiplied(v, v, v, alpha),
            });
        }
        body.vertices.push(epaint::Vertex {
            pos: p,
            uv: sample(p),
            color: Color32::from_gray(
                (light.dim as f32 * [0.90, 0.75, 0.49][frost as usize]) as u8,
            ),
        });
    });
    let n = body.vertices.len() as u32;
    body.vertices.push(epaint::Vertex {
        pos: r.center(),
        uv: sample(r.center()),
        color: body.vertices[0].color,
    });
    for i in 0..n {
        body.add_triangle(i, (i + 1) % n, n);
    }
    stitch(&mut rim, PROFILE.len() as u32);
    ui.painter().add(body);
    ui.painter().add(rim);
}

fn backing(kind: Surface) -> Color32 {
    match kind {
        Surface::Panel | Surface::Bar => Color32::from_rgba_unmultiplied(24, 24, 25, 170),
        Surface::Well => Color32::from_rgba_unmultiplied(11, 11, 12, 225),
        Surface::Control(a) => Color32::from_white_alpha((20. + 26. * a) as u8),
        Surface::Lens => Color32::from_white_alpha(46),
        Surface::Pearl => Color32::from_gray(232),
    }
}

/// Body density carries legibility. The shader thins it towards the rim, where
/// refraction is strongest and no text is placed.
fn optical(
    kind: Surface,
    radius: u8,
    dim: u8,
    tint: Color32,
    frost: u8,
) -> crate::optics::Material {
    let gray = |v: f32, a: f32| [v, v, v * 1.02, a];
    let (depth, rim, coat) = match kind {
        Surface::Panel => (2.1, 0.80, gray(0.085, [0.30, 0.52, 0.74][frost as usize])),
        Surface::Bar => (1.35, 0.85, gray(0.10, 0.42)),
        Surface::Control(a) => (
            1.0,
            0.50 + 0.25 * a,
            gray(0.235 + 0.17 * a, 0.66 + 0.04 * a),
        ),
        Surface::Lens => (1.25, 1.10, gray(0.52, 0.40)),
        Surface::Well => (0., 0.55, gray(0.05, 0.62)),
        Surface::Pearl => (0.8, 0.45, gray(0.90, 0.965)),
    };
    let tinted = matches!(kind, Surface::Panel | Surface::Well | Surface::Control(_));
    let [r, g, b, a] = tint.to_srgba_unmultiplied().map(|v| v as f32 / 255.);
    crate::optics::Material {
        radius: radius as f32,
        depth,
        dim: dim as f32 / 255.,
        diffusion: [1.05, 0.95, 0.62][frost as usize],
        clarity: [0.38, 0., 0.][frost as usize],
        rim,
        recessed: matches!(kind, Surface::Well),
        coat,
        tint: [r, g, b, if tinted { a } else { 0. }],
    }
}

pub fn surface(ui: &Ui, r: Rect, radius: u8, kind: Surface) {
    if !ui.is_rect_visible(r) || !r.is_positive() {
        return;
    }
    let (tint, frost) = ui
        .ctx()
        .data(|d| d.get_temp::<(Color32, u8)>(ui.layer_id().id.with("finish")))
        .unwrap_or((Color32::TRANSPARENT, 1));
    let (texture, strength) = match kind {
        Surface::Panel => (
            field(ui.ctx(), "frost", |x, y| {
                graphite(
                    21. + 19. * (1. - y).powi(3) * (1. - 0.72 * x) + 6. * (x * y).powi(2),
                    153,
                )
            }),
            142.,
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
                    162,
                )
            }),
            117. + active * 60.,
        ),
        Surface::Bar => (
            field(ui.ctx(), "bar", |x, y| {
                graphite(19. + 18. * (1. - y).powi(4) + 6. * x, 108)
            }),
            161.,
        ),
        Surface::Lens => (
            field(ui.ctx(), "lens", |x, y| {
                graphite(
                    67. + 30. * (1. - y).powi(5) + 24. * y.powi(6) + 13. * (1. - x),
                    108,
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
    let floating = matches!(kind, Surface::Panel | Surface::Bar);
    let frame = crate::optics::Frame::get(ui.ctx());
    if !frame.light && !matches!(kind, Surface::Well) {
        let shadow = epaint::Shadow {
            offset: [0, if floating { 9 } else { 2 }],
            blur: if floating { 30 } else { 8 },
            spread: 0,
            color: Color32::from_black_alpha(if floating { 92 } else { 44 }),
        };
        ui.painter().add(shadow.as_shape(r, radius));
    }
    let radius = radius.min((r.width().min(r.height()) * 0.5) as u8);
    // Slim tracks and unfocused windows use the simple path below.
    if radius > 1
        && !frame.light
        && r.height() >= 20.
        && let Some(program) = frame.program
        && let Some(light) = ui.ctx().data(|d| d.get_temp::<Light>(Id::new("optics")))
    {
        // Transitions replay the outgoing page without its GL callbacks. This
        // backing stands in for the lens there and is covered by it here.
        ui.painter()
            .rect_filled(r.shrink(1.), radius.saturating_sub(1), backing(kind));
        program.paint(
            ui,
            r,
            [light.sharp, light.soft],
            light.uv,
            optical(kind, radius, light.dim, tint, frost),
        );
        return;
    }
    let power = match kind {
        Surface::Lens => 1.35,
        Surface::Bar => 1.12,
        Surface::Panel => 1.,
        Surface::Control(a) => 0.54 + 0.42 * a,
        Surface::Well => 0.5,
        Surface::Pearl => 0.,
    };
    let mut classic = false;
    // Recessed wells are nearly opaque. Avoid a second backdrop pass there.
    if radius > 1
        && !matches!(kind, Surface::Well | Surface::Pearl)
        && let Some(light) = ui.ctx().data(|d| d.get_temp::<Light>(Id::new("optics")))
    {
        let diffusion = [0.90, 0.75, 0.49][frost as usize];
        if frame.light || r.height() < 20. {
            let ctx = ui.ctx();
            let screen = ctx.screen_rect();
            let area = ctx
                .layer_transform_to_global(ui.layer_id())
                .unwrap_or_default()
                * r;
            let map = |p: Pos2| light.uv.min + light.uv.size() * ((p - screen.min) / screen.size());
            let uv = Rect::from_min_max(map(area.min), map(area.max));
            ui.painter().add(
                RectShape::filled(
                    r,
                    radius,
                    Color32::from_gray((light.dim as f32 * diffusion) as u8),
                )
                .with_texture(light.soft, uv),
            );
        } else {
            refract(ui, r, radius as f32, power, frost);
            classic = true;
        }
    }
    ui.painter().add(
        RectShape::filled(
            r,
            radius,
            Color32::from_white_alpha(if panel {
                [166, 235, 255][frost as usize]
            } else {
                255
            }),
        )
        .with_texture(texture, Rect::from_min_max(Pos2::ZERO, pos2(1., 1.))),
    );
    if matches!(kind, Surface::Panel | Surface::Well | Surface::Control(_)) {
        ui.painter().rect_filled(r, radius, tint);
    }
    if let Surface::Control(active) = kind {
        ui.painter()
            .rect_filled(r, radius, Color32::from_white_alpha((active * 6.) as u8));
    }
    if classic {
        edge(ui, r, radius as f32, strength, true);
    } else {
        ui.painter().rect_stroke(
            r,
            radius,
            Stroke::new(1_f32, Color32::from_white_alpha((strength * 0.24) as u8)),
            StrokeKind::Inside,
        );
    }
}

/// A recessed track with a continuous pearl fill. Share one gradient across
/// all levels so changing the width never rebuilds a texture.
pub fn meter(ui: &Ui, r: Rect, amount: f32) {
    if !ui.is_rect_visible(r) {
        return;
    }
    surface(ui, r, 7, Surface::Well);
    let mut fill = r.shrink(2.);
    fill.set_width(fill.width() * amount.clamp(0., 1.));
    if fill.width() < 0.5 {
        return;
    }

    let radius = fill.width().min(fill.height()) * 0.5;
    let pearl = field(ui.ctx(), "meter-pearl", |x, y| {
        let reflection = (-((y - 0.19) / 0.14).powi(2)).exp();
        let tip = x.powi(8);
        graphite(174. + 58. * reflection + 36. * y.powi(3) + 42. * tip, 215)
    });
    ui.painter()
        .rect_filled(fill.expand(1.), radius + 1., Color32::from_white_alpha(29));
    ui.painter().add(
        RectShape::filled(fill, radius, Color32::WHITE)
            .with_texture(pearl, Rect::from_min_max(Pos2::ZERO, pos2(1., 1.))),
    );
    if !crate::optics::Frame::get(ui.ctx()).light {
        edge(ui, fill, radius, 220., true);
    }
}

#[cfg(test)]
mod picture_tests {
    use super::*;
    #[test]
    fn only_backgrounds_in_use_stay_loaded() {
        let dir = std::env::temp_dir().join(format!("vesper-paper-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let paths: Vec<_> = (0..4).map(|i| dir.join(format!("{i}.png"))).collect();
        for p in &paths {
            image::RgbImage::new(64, 36).save(p).unwrap();
        }
        let ctx = Context::default();
        ctx.style_mut(|s| s.animation_time = 0.);
        let frame = |paths: &[&std::path::Path]| {
            let mut ready = true;
            let _ = ctx.run(RawInput::default(), |ctx| {
                for p in paths {
                    ready &= matches!(picture(ctx, p), Picture::Ready(..));
                }
                tidy(ctx);
            });
            ready
        };
        let loaded = |p: &std::path::Path| {
            ctx.data(|d| d.get_temp::<Picture>(Id::new(("wallpaper", p))).is_some())
        };
        for p in &paths {
            // A page can use its own picture beside the background.
            for _ in 0..400 {
                if frame(&[p, &paths[0]]) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            for _ in 0..4 {
                assert!(frame(&[p, &paths[0]]), "A picture in use was unloaded");
            }
        }
        assert!(loaded(&paths[0]) && loaded(&paths[3]));
        assert!(!loaded(&paths[1]) && !loaded(&paths[2]));
        for _ in 0..4 {
            frame(&[&paths[0]]);
        }
        assert!(loaded(&paths[0]) && !loaded(&paths[3]));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
