//! Built-in backgrounds, drawn by code. Each one has bright lines or curves
//! on a dark base, because those are what a glass edge visibly bends.
use eframe::egui::*;

pub const NAMES: [&str; 12] = [
    "Graphite", "Glacier", "Orchid", "Ember", "Aurora", "Nebula", "Lagoon", "Prism", "Velvet",
    "Contour", "Eclipse", "Dusk",
];
const SIZE: [usize; 2] = [1600, 900];
const WIDE: f32 = SIZE[0] as f32 / SIZE[1] as f32;
/// Small pictures for the choices in Settings, in rows of this many.
const COLUMNS: usize = 4;
const SMALL: [usize; 2] = [240, 135];

type Rgb = [f32; 3];
fn ridge(d: f32, w: f32) -> f32 {
    1. / (1. + (d / w).powi(2))
}
fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let t = t.clamp(0., 1.);
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}
fn add(a: Rgb, b: Rgb, amount: f32) -> Rgb {
    std::array::from_fn(|i| a[i] + b[i] * amount)
}
fn smooth(a: f32, b: f32, v: f32) -> f32 {
    let t = ((v - a) / (b - a)).clamp(0., 1.);
    t * t * (3. - 2. * t)
}
fn hash(x: i32, y: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77);
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
    (h ^ (h >> 15)) as f32 / u32::MAX as f32
}
fn noise(x: f32, y: f32) -> f32 {
    let (i, j) = (x.floor(), y.floor());
    let ease = |t: f32| t * t * t * (t * (t * 6. - 15.) + 10.);
    let (u, v) = (ease(x - i), ease(y - j));
    let at = |a: i32, b: i32| hash(i as i32 + a, j as i32 + b);
    let top = at(0, 0) + (at(1, 0) - at(0, 0)) * u;
    let low = at(0, 1) + (at(1, 1) - at(0, 1)) * u;
    top + (low - top) * v
}
fn clouds(mut x: f32, mut y: f32, octaves: usize) -> f32 {
    let (mut sum, mut size, mut whole) = (0., 0.5, 0.);
    for _ in 0..octaves {
        sum += noise(x, y) * size;
        whole += size;
        size *= 0.5;
        // Turning each octave hides the grid.
        (x, y) = (1.6 * x - 1.2 * y + 17.3, 1.2 * x + 1.6 * y + 5.1);
    }
    sum / whole
}
/// A few small stars. `y` runs from 0 to 1.
fn stars(x: f32, y: f32, cells: f32) -> f32 {
    let (u, v) = (x * cells, y * cells);
    let (i, j) = (u.floor() as i32, v.floor() as i32);
    let bright = hash(i + 71, j - 9);
    if bright < 0.82 {
        return 0.;
    }
    let at = vec2(0.2 + 0.6 * hash(i, j), 0.2 + 0.6 * hash(i - 31, j + 57));
    let d = (vec2(u.fract(), v.fract()) - at).length();
    ((bright - 0.82) / 0.18).powi(3) * ridge(d, 0.045).powi(2)
}

/// The original four: folded light in one colour.
fn ribbons(x: f32, y: f32, base: Rgb, accent: Rgb, split: f32) -> Rgb {
    let x = x / WIDE;
    // `split` bends red, green and blue by different amounts.
    let bands = |shift: f32| {
        let y = y + shift;
        let a = y - 0.075 - 0.57 * (x - 0.73).powi(2) + 0.076 * (6.4 * x).sin();
        let b = x - 1.04 + 0.53 * y - 0.19 * y * y;
        let c = y - 1.06 + 0.67 * x - 0.14 * (5. * x).sin();
        let bloom = ridge(a, 0.14) * 0.64 + ridge(b, 0.13) * 0.62 + ridge(c, 0.23) * 0.48;
        let silk = 0.61 * ridge(a, 0.013)
            + 0.45 * ridge(b, 0.016)
            + 0.25 * ridge(c, 0.024)
            + 0.27 * ridge(a + 0.032, 0.004)
            + 0.15 * ridge(c - 0.045, 0.005);
        (bloom, silk)
    };
    if split == 0. {
        let (bloom, silk) = bands(0.);
        return std::array::from_fn(|i| 11. + base[i] * bloom + accent[i] * silk);
    }
    std::array::from_fn(|i| {
        let (bloom, silk) = bands(split * (i as f32 - 1.));
        9. + base[i] * bloom + accent[i] * silk
    })
}
fn aurora(x: f32, y: f32) -> Rgb {
    let mut c = add([5., 9., 19.], [6., 18., 34.], y);
    c = add(c, [190., 205., 230.], stars(x, y, 34.) * (1. - y));
    for (i, (base, size, power)) in [(0.50, 0.30, 0.95), (0.70, 0.36, 0.75), (0.34, 0.20, 0.45)]
        .into_iter()
        .enumerate()
    {
        let k = i as f32;
        let bend = clouds(x * 1.3 + k * 9., k * 4., 3) - 0.5;
        let edge = base
            + 0.13 * (1.9 * x + 2.1 * k).sin()
            + 0.05 * (4.7 * x + 1.3 * k).sin()
            + 0.24 * bend;
        let up = edge - y;
        let body = if up > 0. {
            smooth(0., 0.03, up) * (-up / size).exp()
        } else {
            (up / 0.012).exp() * 0.12
        };
        let rays = noise(x * 46. + bend * 26., k * 7.) * 0.6
            + noise(x * 130. + bend * 60., k * 3. + 5.) * 0.4;
        let light = body * (0.32 + 0.95 * rays * rays) * power;
        let hue = mix([88., 255., 178.], [138., 92., 255.], up / (size * 1.25));
        c = add(c, hue, light);
        c = add(
            c,
            [200., 255., 225.],
            ridge(up - 0.012, 0.007) * 0.32 * power * rays,
        );
    }
    c
}
fn nebula(x: f32, y: f32) -> Rgb {
    let q = clouds(x * 1.7 + 2., y * 1.7 + 7., 5);
    let r = clouds(x * 1.7 + 2.6 * q + 1.3, y * 1.7 + 2.6 * q + 4.1, 6);
    let glow = smooth(0.40, 0.80, r);
    let mut c = [7., 8., 18.];
    c = add(
        c,
        mix([30., 52., 150.], [214., 74., 160.], (q - 0.32) * 2.8),
        glow * 0.85,
    );
    // Thin bright filaments where the gas folds.
    c = add(
        c,
        [255., 196., 170.],
        ridge(r - 0.63, 0.012) * 0.55 * smooth(0.45, 0.62, q),
    );
    c = add(c, [120., 170., 255.], ridge(r - 0.47, 0.008) * 0.22);
    add(
        c,
        [235., 238., 255.],
        stars(x, y, 30.) + 0.5 * stars(x + 4., y, 61.),
    )
}
fn lagoon(x: f32, y: f32) -> Rgb {
    // Light through moving water, held still.
    let p = vec2(x * 3.5 - 250.3, y * 3.5 - 250.9);
    let mut i = p;
    let mut sum = 1.;
    for n in 0..5 {
        let t = 8.6 * (1. - 3.5 / (n as f32 + 1.));
        i = p + vec2(
            (t - i.x).cos() + (t + i.y).sin(),
            (t - i.y).sin() + (t + i.x).cos(),
        );
        let d = vec2(
            p.x / ((i.x + t).sin() / 0.005),
            p.y / ((i.y + t).cos() / 0.005),
        );
        sum += 1. / d.length();
    }
    let light = (1.17 - (sum / 5.).powf(1.4)).abs().powi(8).min(1.4);
    let deep = mix(
        [6., 62., 84.],
        [3., 18., 44.],
        y * 0.75 + 0.35 * clouds(x, y, 2),
    );
    let c = add(deep, [96., 214., 208.], light * 0.62);
    add(c, [235., 255., 240.], (light - 0.55).max(0.) * 0.7)
}
fn velvet(x: f32, y: f32) -> Rgb {
    let soft = clouds(x * 1.1 + 3., y * 1.1, 3);
    let u = y * 0.9 + 0.52 * x + 0.20 * (2.3 * x + 1.4 * (1.6 * y).sin()).sin();
    let fold = (u * 19. + 7. * soft).sin() * 0.5 + 0.5;
    let small = (u * 43. + 15. * soft).sin() * 0.5 + 0.5;
    let shade = (0.16 + 0.84 * fold.powf(1.7)) * (0.66 + 0.34 * small);
    let mut c = add([17., 4., 11.], [140., 20., 56.], shade);
    c = add(c, [255., 138., 150.], fold.powi(14) * 0.34);
    add(c, [255., 214., 214.], fold.powi(110) * 0.38)
}
fn contour(x: f32, y: f32) -> Rgb {
    let land = |x: f32, y: f32| clouds(x * 1.45 + 5., y * 1.45 + 1., 3) * 19.;
    let h = land(x, y);
    let e = 0.0016;
    let slope = vec2(land(x + e, y) - h, land(x, y + e) - h).length() / e;
    // The distance to the nearest line, in parts of the picture height.
    let line = |every: f32| {
        let v = h / every;
        (v - v.round()).abs() * every / slope.max(1.5)
    };
    let hue = mix([54., 128., 138.], [246., 206., 150.], (h - 6.) / 8.);
    let c = add([10., 13., 16.], hue, 0.05 + 0.10 * smooth(5., 15., h));
    let c = add(c, hue, 0.42 * ridge(line(1.), 0.0011));
    let c = add(c, hue, 0.75 * ridge(line(5.), 0.0019));
    add(c, hue, 0.12 * ridge(line(5.), 0.012))
}
fn eclipse(x: f32, y: f32) -> Rgb {
    let from = vec2(x - 1.20, y - 0.44);
    let d = from.length() - 0.262;
    let angle = from.angle();
    let sky = add([6., 7., 13.], [14., 24., 58.], (1. - from.length()).max(0.));
    if d < 0. {
        let c = add([5., 5., 8.], [90., 110., 170.], ridge(d, 0.006) * 0.4);
        return c;
    }
    let (s, t) = angle.sin_cos();
    let streaks = clouds(t * 5. + 20., s * 5. + d * 1.6, 4);
    let fine = clouds(t * 21. + 50., s * 21. + d * 0.8, 3);
    let crown = (-d / (0.05 + 0.26 * streaks * streaks)).exp() * (0.45 + 0.85 * fine);
    let mut c = add(
        sky,
        mix([255., 216., 178.], [92., 126., 232.], d / 0.34),
        crown * 0.86,
    );
    c = add(c, [255., 240., 220.], ridge(d, 0.0045));
    // The last bead of sunlight.
    let bead = (from - Vec2::angled(-0.72) * 0.264).length();
    c = add(c, [255., 244., 226.], ridge(bead, 0.014).powf(1.2) * 1.3);
    add(
        c,
        [220., 226., 255.],
        stars(x, y, 30.) * smooth(0.1, 0.4, d),
    )
}
fn dusk(x: f32, y: f32) -> Rgb {
    let horizon = 0.60;
    let t = y / horizon;
    let mut c = if t < 0.55 {
        mix([15., 13., 42.], [86., 36., 104.], t / 0.55)
    } else {
        mix([86., 36., 104.], [246., 128., 84.], (t - 0.55) / 0.45)
    };
    let sun = vec2(x - 0.62, (y - horizon + 0.02) * 1.1).length();
    c = add(c, [255., 190., 120.], ridge(sun, 0.12) * 0.55);
    c = add(c, [235., 225., 255.], stars(x, y, 30.) * (1. - t).max(0.));
    // Long thin clouds.
    let veil = clouds(x * 1.2 + 9., y * 15., 4);
    c = add(
        c,
        [255., 150., 130.],
        smooth(0.55, 0.8, veil) * 0.26 * smooth(0.2, 0.8, t),
    );
    for k in 0..5 {
        let k = k as f32;
        let ridge_at = 0.575
            + 0.088 * k
            + (0.052 - 0.004 * k) * ((1.5 + 0.35 * k) * x + 2.4 * k + 0.6).sin()
            + 0.06 * (clouds(x * 1.4 + 11. * k, 3. * k, 3) - 0.5);
        let below = y - ridge_at;
        if below > 0. {
            let body = mix([116., 48., 86.], [14., 10., 28.], k * 0.27 + below * 1.3);
            // Light catches the crest and the wind lines behind it.
            let near = (1. - (x - 0.62).abs() * 0.55).max(0.15);
            let wind = (below * 330. + 7. * clouds(x * 5., y * 9. + k, 2))
                .sin()
                .max(0.);
            c = add(
                body,
                [255., 168., 112.],
                (-below / 0.010).exp() * 0.75 * near,
            );
            c = add(
                c,
                [220., 110., 100.],
                wind.powi(3) * (-below / 0.07).exp() * 0.12 * near,
            );
        }
    }
    c
}

fn shade(kind: usize, x: f32, y: f32) -> Rgb {
    match kind {
        1 => ribbons(x, y, [38., 120., 156.], [175., 246., 232.], 0.),
        2 => ribbons(x, y, [95., 66., 151.], [246., 178., 232.], 0.),
        3 => ribbons(x, y, [145., 64., 49.], [251., 192., 123.], 0.),
        4 => aurora(x, y),
        5 => nebula(x, y),
        6 => lagoon(x, y),
        7 => ribbons(x, y, [92., 92., 108.], [255., 255., 255.], 0.017),
        8 => velvet(x, y),
        9 => contour(x, y),
        10 => eclipse(x, y),
        11 => dusk(x, y),
        _ => ribbons(x, y, [85., 85., 86.], [191., 192., 193.], 0.),
    }
}
type Strip = Box<dyn FnOnce() + Send>;
/// Threads for drawing, kept for good. The graphics driver holds on to memory
/// for every thread that starts, and one look at all backgrounds took 192.
fn crew() -> &'static (usize, std::sync::mpsc::Sender<Strip>) {
    use std::sync::{Arc, Mutex, OnceLock, mpsc};
    static CREW: OnceLock<(usize, mpsc::Sender<Strip>)> = OnceLock::new();
    CREW.get_or_init(|| {
        let count = std::thread::available_parallelism().map_or(4, |n| n.get().min(16));
        let (tx, rx) = mpsc::channel::<Strip>();
        let rx = Arc::new(Mutex::new(rx));
        for _ in 0..count {
            let rx = rx.clone();
            std::thread::spawn(move || {
                loop {
                    let next = rx.lock().unwrap().recv();
                    let Ok(strip) = next else {
                        return;
                    };
                    strip();
                }
            });
        }
        (count, tx)
    })
}
/// Draw a background with every processor, so changing it never stutters.
fn draw(kind: usize, [w, h]: [usize; 2]) -> ColorImage {
    let (count, queue) = crew();
    let rows = h.div_ceil(count * 4);
    let (tx, rx) = std::sync::mpsc::channel();
    let parts = h.div_ceil(rows);
    for part in 0..parts {
        let tx = tx.clone();
        let strip = move || {
            let from = part * rows;
            let size = (h - from).min(rows) * w;
            let mut pixels = Vec::with_capacity(size);
            for i in 0..size {
                let (px, py) = (i % w, from + i / w);
                let at = |v: usize, n: usize| (v as f32 + 0.5) / n as f32;
                let c = shade(kind, at(px, w) * WIDE, at(py, h));
                // Break up 8-bit steps in the long dark gradients.
                let grain = hash(px as i32, py as i32);
                let [r, g, b] = c.map(|v| (v + grain) as u8);
                pixels.push(Color32::from_rgb(r, g, b));
            }
            let _ = tx.send((part, pixels));
        };
        queue.send(Box::new(strip)).expect("the crew never leaves");
    }
    drop(tx);
    let mut image = ColorImage::new([w, h], Color32::BLACK);
    for (part, pixels) in rx {
        let from = part * rows * w;
        image.pixels[from..from + pixels.len()].copy_from_slice(&pixels);
    }
    image
}
/// The same picture as seen through frosted glass.
fn frost(sharp: &ColorImage) -> ColorImage {
    let [w, h] = sharp.size;
    let raw: Vec<u8> = sharp.pixels.iter().flat_map(|p| p.to_array()).collect();
    let raw = image::RgbaImage::from_raw(w as u32, h as u32, raw).expect("picture size");
    let small = image::imageops::thumbnail(&raw, 400, 225);
    let soft = image::imageops::blur(&small, 4.6);
    ColorImage::from_rgba_unmultiplied([400, 225], soft.as_raw())
}

#[derive(Clone)]
struct Pair {
    kind: usize,
    sharp: TextureHandle,
    soft: TextureHandle,
    since: f64,
}
/// The textures of one background. The one before it stays for the fade.
pub fn textures(ctx: &Context, kind: usize) -> (TextureId, TextureId) {
    let key = Id::new("papers");
    let mut kept = ctx
        .data(|d| d.get_temp::<Vec<Pair>>(key))
        .unwrap_or_default();
    if let Some(pair) = kept.iter().find(|p| p.kind == kind) {
        return (pair.sharp.id(), pair.soft.id());
    }
    let sharp = draw(kind, SIZE);
    let soft = frost(&sharp);
    let pair = Pair {
        kind,
        sharp: ctx.load_texture("paper", sharp, TextureOptions::LINEAR),
        soft: ctx.load_texture("paper-haze", soft, TextureOptions::LINEAR),
        since: ctx.input(|i| i.time),
    };
    let ids = (pair.sharp.id(), pair.soft.id());
    if kept.len() > 1 {
        kept.remove(0);
    }
    kept.push(pair);
    ctx.data_mut(|d| d.insert_temp(key, kept));
    ids
}

/// A small picture of every background, kept while someone looks at them.
#[derive(Clone)]
struct Samples(TextureHandle, u64);
pub fn sample(ui: &Ui, kind: usize, r: Rect, radius: u8) {
    let ctx = ui.ctx();
    let key = Id::new("paper-samples");
    let pass = ctx.cumulative_pass_nr();
    let texture = match ctx.data(|d| d.get_temp::<Samples>(key)) {
        Some(Samples(texture, _)) => texture,
        None => {
            let [w, h] = SMALL;
            let rows = NAMES.len().div_ceil(COLUMNS);
            let mut all = ColorImage::new([w * COLUMNS, h * rows], Color32::BLACK);
            for kind in 0..NAMES.len() {
                let one = draw(kind, SMALL);
                let (left, top) = (kind % COLUMNS * w, kind / COLUMNS * h);
                for y in 0..h {
                    let to = (top + y) * w * COLUMNS + left;
                    all.pixels[to..to + w].copy_from_slice(&one.pixels[y * w..(y + 1) * w]);
                }
            }
            ctx.load_texture("paper-samples", all, TextureOptions::LINEAR)
        }
    };
    let rows = NAMES.len().div_ceil(COLUMNS);
    let cell = vec2(1. / COLUMNS as f32, 1. / rows as f32);
    let at = vec2((kind % COLUMNS) as f32, (kind / COLUMNS) as f32) * cell;
    // Crop to the shape of the choice instead of squeezing the picture.
    let part = vec2(1., (WIDE * r.height() / r.width()).min(1.));
    let whole = Rect::from_min_size(at.to_pos2(), cell);
    let uv = Rect::from_center_size(whole.center(), cell * part).shrink(0.002);
    ui.painter().add(
        epaint::RectShape::filled(r, radius, Color32::from_gray(225))
            .with_texture(texture.id(), uv),
    );
    ctx.data_mut(|d| d.insert_temp(key, Samples(texture, pass)));
}
/// Drop the small pictures once nobody looks at them. Call once per frame.
pub fn tidy(ctx: &Context) {
    let key = Id::new("paper-samples");
    let pass = ctx.cumulative_pass_nr();
    let now = ctx.input(|i| i.time);
    ctx.data_mut(|d| {
        // The fade from the last background is over by now.
        let papers = Id::new("papers");
        if let Some(mut kept) = d.get_temp::<Vec<Pair>>(papers)
            && kept.len() > 1
            && now - kept[kept.len() - 1].since > 1.5
        {
            kept.remove(0);
            d.insert_temp(papers, kept);
        }
        if d.get_temp::<Samples>(key)
            .is_some_and(|Samples(_, last)| pass - last > 2)
        {
            d.remove::<Samples>(key);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_background_is_dark_enough_for_text_and_has_something_to_bend() {
        for (kind, name) in NAMES.iter().enumerate() {
            let image = draw(kind, [320, 180]);
            let light = |c: &Color32| {
                0.21 * f32::from(c.r()) + 0.72 * f32::from(c.g()) + 0.07 * f32::from(c.b())
            };
            let all: Vec<f32> = image.pixels.iter().map(light).collect();
            let mean = all.iter().sum::<f32>() / all.len() as f32;
            let peak = all.iter().copied().fold(0., f32::max);
            let detail = all.windows(2).map(|w| (w[0] - w[1]).abs()).sum::<f32>();
            let detail = detail / all.len() as f32;
            println!("{name:9} mean {mean:5.1}  peak {peak:5.1}  detail {detail:4.2}");
            assert!((14. ..95.).contains(&mean), "{name} {mean}");
            assert!(peak > 110. && detail > 0.4, "{name} {peak} {detail}");
        }
    }
    #[test]
    #[ignore = "Writes pictures to runs/papers"]
    fn show_backgrounds() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../runs/papers");
        std::fs::create_dir_all(&dir).unwrap();
        for (kind, name) in NAMES.iter().enumerate() {
            let start = std::time::Instant::now();
            let sharp = draw(kind, SIZE);
            let drawn = start.elapsed();
            let soft = frost(&sharp);
            println!("{name:9} {drawn:?} + {:?}", start.elapsed() - drawn);
            for (part, image) in [("", &sharp), ("-haze", &soft)] {
                let bytes: Vec<u8> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
                image::save_buffer(
                    dir.join(format!("{kind:02}{part}.png")),
                    &bytes,
                    image.size[0] as u32,
                    image.size[1] as u32,
                    image::ColorType::Rgba8,
                )
                .unwrap();
            }
        }
    }
}
