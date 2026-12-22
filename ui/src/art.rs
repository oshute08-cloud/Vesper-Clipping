//! Original demo stills. Generated once at launch, no player or screen access.
use eframe::egui::*;
fn noise(n: u32) -> f32 {
    let mut v = n.wrapping_mul(0x9e3779b9);
    v ^= v >> 16;
    v = v.wrapping_mul(0x7feb352d);
    (v ^ (v >> 15)) as f32 / u32::MAX as f32
}
fn ridge(x: f32, seed: u32) -> f32 {
    let mut y = 0.;
    for k in 0..9 {
        let scale = (1 << k) as f32;
        let p = (x + 0.1) * scale * 5.;
        let i = seed + p as u32;
        y += (noise(i) * (1. - p.fract()) + noise(i + 1) * p.fract() - 0.5) / scale.powf(0.83);
    }
    y
}
fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t.clamp(0., 1.))
}
pub fn still(ctx: &Context, index: usize) -> TextureHandle {
    let (w, h) = (960, 540);
    let (top, glow, horizon, ink, sun) = [
        (
            [48., 49., 76.],
            [255., 148., 78.],
            [247., 194., 134.],
            [12., 17., 26.],
            0.67,
        ),
        (
            [23., 73., 116.],
            [250., 211., 152.],
            [180., 214., 231.],
            [12., 35., 49.],
            0.36,
        ),
        (
            [42., 29., 80.],
            [245., 91., 104.],
            [255., 163., 113.],
            [20., 15., 42.],
            0.72,
        ),
        (
            [8., 32., 54.],
            [60., 204., 175.],
            [147., 235., 208.],
            [8., 18., 34.],
            0.48,
        ),
        (
            [115., 64., 59.],
            [255., 172., 76.],
            [255., 219., 142.],
            [36., 21., 31.],
            0.24,
        ),
    ][index];
    let mut img = ColorImage::new([w, h], Color32::BLACK);
    let seed = index as u32 * 231;
    for i in 0..w {
        let x = i as f32 / w as f32;
        let dx = (x - sun) * 1.78;
        let layers: [f32; 6] = std::array::from_fn(|k| {
            let t = k as f32;
            0.48 + t * 0.082 + ridge(x, seed + 73 * k as u32) * 0.19
                - (x - sun).abs() * (0.15 + t * 0.063)
        });
        for j in 0..h {
            let y = j as f32 / h as f32;
            let d = (dx * dx + (y - 0.37).powi(2)).sqrt();
            let mut c = mix(top, horizon, y * 1.97);
            c = mix(
                c,
                glow,
                0.7 * (-d * 2.).exp() + 0.08 * ridge(y * 4. + x * 0.65, seed),
            );
            c = mix(
                c,
                [255., 244., 194.],
                if d < 0.068 {
                    1.
                } else {
                    0.56 * (-d * 6.).exp()
                },
            );
            for (k, edge) in layers.iter().enumerate() {
                if y >= *edge {
                    let t = k as f32 / 5.;
                    c = mix(
                        horizon,
                        ink,
                        0.31 + t * 0.68 - (y - edge).min(0.13) * (1. - t) * 1.3,
                    );
                    c = mix(c, glow, (1. - t) * 0.5 * (-d * 3.).exp());
                }
            }
            let grain = noise((j * w + i) as u32) * 7. - 3.5;
            let [r, g, b] = c.map(|v| (v + grain) as u8);
            img[(i, j)] = Color32::from_rgb(r, g, b);
        }
    }
    for i in 0..370 {
        let x = (noise(i + seed) * w as f32) as i32;
        let u = x as f32 / w as f32;
        let base = ((0.96 - 0.42 * (u - sun).abs() + ridge(u, seed + 15) * 0.11) * h as f32) as i32;
        let height = (noise(i + 357) * noise(i + 977) * 160. + 24.) as i32;
        let [r, g, b] = ink.map(|v| (v * 0.72) as u8);
        for y in (base - height).max(0)..h as i32 {
            let t = (y - base + height) as f32 / height as f32;
            let span = if t > 1. {
                7
            } else {
                (t * height as f32
                    * 0.19
                    * (0.3 + 0.5 * noise(y as u32 + i) + 0.4 * (t * 9.).fract()))
                    as i32
            };
            for a in (x - span).max(0)..=(x + span).min(w as i32 - 1) {
                img[(a as usize, y as usize)] = Color32::from_rgb(r, g, b);
            }
        }
    }
    ctx.load_texture(format!("ridge{index}"), img, TextureOptions::LINEAR)
}
