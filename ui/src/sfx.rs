//! A few sound effects, made by code, so nothing has to be downloaded.
use std::{
    f64::consts::TAU,
    path::{Path, PathBuf},
};

pub const NAMES: [(&str, &str); 5] = [
    ("Whoosh", "for a fast cut"),
    ("Boom", "deep and long"),
    ("Hit", "short and hard"),
    ("Riser", "ends at the playhead"),
    ("Pop", "for text"),
];
const RATE: f64 = 48000.;
/// Seconds before the playhead at which it has to start.
pub fn lead(name: &str) -> f64 {
    if name == "Riser" { 2. } else { 0. }
}

struct Noise(u32);
impl Noise {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        f64::from(self.0) / f64::from(u32::MAX) * 2. - 1.
    }
}
/// Lets one part of the spectrum through, which can move.
#[derive(Default)]
struct Band(f64, f64);
impl Band {
    fn pass(&mut self, input: f64, hertz: f64, width: f64) -> f64 {
        let f = 2. * (std::f64::consts::PI * hertz / RATE).sin();
        self.0 += f * self.1;
        let high = input - self.0 - width * self.1;
        self.1 += f * high;
        self.1
    }
}
/// Left and right samples, not louder than 0.8.
fn make(name: &str) -> Vec<[f64; 2]> {
    let mut noise = [Noise(0x9e37_79b9), Noise(0x1234_5678)];
    let mut band = [Band::default(), Band::default()];
    let mut phase = 0.;
    let seconds = match name {
        "Whoosh" => 0.75,
        "Boom" => 1.8,
        "Hit" => 0.4,
        "Riser" => 2.05,
        _ => 0.14,
    };
    let count = (seconds * RATE) as usize;
    let mut out: Vec<[f64; 2]> = (0..count)
        .map(|i| {
            let t = i as f64 / RATE;
            let part = t / seconds;
            let mut sweep = |hertz: f64| {
                phase += TAU * hertz / RATE;
                phase.sin()
            };
            let mut air = |hertz: f64, width: f64| -> [f64; 2] {
                std::array::from_fn(|c| band[c].pass(noise[c].next(), hertz, width))
            };
            match name {
                "Whoosh" => {
                    let rise = (part * std::f64::consts::PI).sin();
                    let [l, r] = air(300. + 3200. * rise * rise, 0.5);
                    let loud = rise.powf(2.2);
                    // Passes from left to right.
                    let side = 0.25 + 0.5 * part;
                    [l * loud * (1. - side), r * loud * side]
                }
                "Boom" => {
                    let low = sweep(36. + 90. * (-9. * t).exp());
                    let [l, r] = air(180., 1.2);
                    let body = low * (-2.4 * t).exp() * 1.6;
                    let dust = (-14. * t).exp() * 0.9;
                    [(body + l * dust).tanh(), (body + r * dust).tanh()]
                }
                "Hit" => {
                    let low = sweep(58. + 160. * (-26. * t).exp());
                    let [l, r] = air(2600., 1.1);
                    let body = low * (-11. * t).exp() * 1.8;
                    let snap = (-48. * t).exp() * 1.4;
                    [(body + l * snap).tanh(), (body + r * snap).tanh()]
                }
                "Riser" => {
                    let up = (t / 2.).min(1.);
                    let hum = sweep(110. * 4_f64.powf(up));
                    let [l, r] = air(400. * 14_f64.powf(up), 0.6);
                    let loud = up * up;
                    // Tremble faster towards the end.
                    let pulse = 0.75 + 0.25 * (TAU * (4. * t + 3.5 * t * t)).sin();
                    [l, r].map(|v| (v * 0.9 + hum * 0.22) * loud * pulse)
                }
                _ => {
                    let v = sweep(360. + 900. * part) * (-26. * t).exp();
                    [v, v]
                }
            }
        })
        .collect();
    let most = out
        .iter()
        .flatten()
        .fold(1e-9, |m: f64, v: &f64| m.max(v.abs()));
    for (i, both) in out.iter_mut().enumerate() {
        // Neither end may click.
        let edge = (i as f64 / 96.).min((count - 1 - i) as f64 / 960.).min(1.);
        *both = both.map(|v| v / most * 0.8 * edge);
    }
    out
}
/// The file of an effect, made when it is first wanted.
pub fn file(home: &Path, name: &str) -> std::io::Result<PathBuf> {
    let folder = home.join("effects");
    let path = folder.join(format!("{name}.wav"));
    if path.is_file() {
        return Ok(path);
    }
    std::fs::create_dir_all(&folder)?;
    let sound = make(name);
    let size = sound.len() as u32 * 4;
    let mut out = b"RIFF".to_vec();
    out.extend((36 + size).to_le_bytes());
    out.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
    out.extend((RATE as u32).to_le_bytes());
    out.extend((RATE as u32 * 4).to_le_bytes());
    out.extend(b"\x04\0\x10\0data");
    out.extend(size.to_le_bytes());
    for v in sound.iter().flatten() {
        out.extend(((v * 32767.) as i16).to_le_bytes());
    }
    std::fs::write(&path, out)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    /// How much of a sound lies below a frequency, from its zero crossings.
    fn pitch(sound: &[[f64; 2]]) -> f64 {
        let crossings = sound
            .windows(2)
            .filter(|w| (w[0][0] < 0.) != (w[1][0] < 0.));
        crossings.count() as f64 / 2. / (sound.len() as f64 / RATE)
    }
    #[test]
    fn effects_are_clean_and_sound_as_named() {
        for (name, _) in NAMES {
            let sound = make(name);
            let most = sound.iter().flatten().fold(0_f64, |m, v| m.max(v.abs()));
            assert!((0.5..=0.8001).contains(&most), "{name} {most}");
            for both in [sound[0], sound[sound.len() - 1]] {
                assert!(both.iter().all(|v| v.abs() < 0.01), "{name} clicks");
            }
            assert!(sound.iter().flatten().all(|v| v.is_finite()));
        }
        assert!(pitch(&make("Boom")[12000..]) < 70.);
        assert!(pitch(&make("Whoosh")) > 700.);
        let riser = make("Riser");
        assert!(pitch(&riser[72000..90000]) > 2. * pitch(&riser[2000..20000]));
        // The loudest part of a riser is where it ends.
        let loud = |a: usize, b: usize| {
            riser[a..b].iter().flatten().map(|v| v * v).sum::<f64>() / (b - a) as f64
        };
        assert!(loud(84000, 95000) > 8. * loud(24000, 35000));
    }
}
