//! A song for Studio. FFmpeg decodes it once into a small folder, so playback
//! only reads what it needs and any audio file works. Nothing stays in memory
//! but its waveform.
use super::*;
use std::{
    io::{Read, Seek, SeekFrom, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
};

/// Longer songs are cut for the preview. The export reads the file itself.
const LONGEST: usize = 20 * 60;
/// Decoded songs kept on disk. Each takes about 11 megabytes a minute.
const KEPT: usize = 12;
const RATE: usize = 48000;
/// Peaks a second, as in the recorded tracks.
const PEAKS: usize = moments::PEAKS;

pub struct Tune {
    pub file: PathBuf,
    pub tape: PathBuf,
    pub peaks: Vec<u8>,
    /// Seconds into the song where its beats are likely.
    pub beats: Vec<f32>,
    /// Beats a minute, when the song has a steady one.
    pub pace: Option<f32>,
}
impl Tune {
    pub fn seconds(&self) -> f32 {
        self.peaks.len() as f32 / PEAKS as f32
    }
    /// Decode a song, or find it decoded. None for files without sound.
    pub fn load(file: &Path, folder: &Path, stop: &AtomicBool) -> Option<Self> {
        let id = studio::identity(file)?.0;
        let folder = folder.join("songs");
        std::fs::create_dir_all(&folder).ok()?;
        let tape = folder
            .join(studio::file_name(&id))
            .with_extension("samples");
        if !tape.is_file() {
            decode(file, &tape, stop)?;
            prune(&folder, &tape);
        }
        let (peaks, energy) = survey(&tape, stop)?;
        let (pace, beats) = beats(&energy);
        (!peaks.is_empty()).then(|| Self {
            file: file.to_owned(),
            tape,
            peaks,
            beats,
            pace,
        })
    }
}
fn decode(file: &Path, tape: &Path, stop: &AtomicBool) -> Option<()> {
    use windows_sys::Win32::System::Threading::{BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW};
    let part = tape.with_extension(format!("{}.tmp", std::process::id()));
    let result = (|| {
        let mut child = Command::new(recorder::root().join(".tools/ffmpeg.exe"))
            .args([
                "-v",
                "error",
                "-nostdin",
                "-vn",
                "-protocol_whitelist",
                "file",
                "-i",
            ])
            .arg(file)
            .args(["-map", "0:a:0", "-ac", "2", "-ar", "48000", "-t"])
            .args([&LONGEST.to_string(), "-f", "s16le", "pipe:1"])
            .creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let mut pipe = child.stdout.take()?;
        let mut out = std::fs::File::create(&part).ok()?;
        let mut block = vec![0; 1 << 16];
        let mut all = 0;
        let whole = loop {
            if stop.load(Ordering::Relaxed) {
                break false;
            }
            match pipe.read(&mut block) {
                Ok(0) => break true,
                Ok(n) if out.write_all(&block[..n]).is_ok() => all += n,
                _ => break false,
            }
        };
        if !whole {
            let _ = child.kill();
        }
        drop(pipe);
        (child.wait().ok()?.success() && whole && all > 0).then_some(())
    })();
    if result.is_none() || std::fs::rename(&part, tape).is_err() {
        let _ = std::fs::remove_file(&part);
        return None;
    }
    Some(())
}
fn prune(folder: &Path, newest: &Path) {
    let Ok(all) = std::fs::read_dir(folder) else {
        return;
    };
    let mut old: Vec<_> = all
        .flatten()
        .filter(|f| f.path() != newest && f.path().extension().is_some_and(|e| e == "samples"))
        .filter_map(|f| Some((f.metadata().ok()?.modified().ok()?, f.path())))
        .collect();
    old.sort_unstable();
    for (_, path) in old.iter().rev().skip(KEPT - 1) {
        let _ = std::fs::remove_file(path);
    }
}
/// The loudest sample in each window, and how much bass and total energy.
fn survey(tape: &Path, stop: &AtomicBool) -> Option<(Vec<u8>, Vec<f32>)> {
    let mut file = std::fs::File::open(tape).ok()?;
    file.seek(SeekFrom::Start(0)).ok()?;
    let window = RATE / PEAKS * 4;
    let mut block = vec![0; window * 200];
    let (mut peaks, mut energy) = (vec![], vec![]);
    let mut low = 0_f32;
    loop {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        let mut held = 0;
        while held < block.len() {
            match file.read(&mut block[held..]).ok()? {
                0 => break,
                n => held += n,
            }
        }
        for part in block[..held].chunks(window) {
            let (mut most, mut sum) = (0, 0_f32);
            for s in part.as_chunks::<4>().0 {
                let left = i16::from_le_bytes([s[0], s[1]]);
                let right = i16::from_le_bytes([s[2], s[3]]);
                most = most.max(left.unsigned_abs()).max(right.unsigned_abs());
                let mono = (f32::from(left) + f32::from(right)) / 65536.;
                // Kick drums mostly live below 150 Hz.
                low += (mono - low) * 0.0195;
                sum += low * low + mono * mono * 0.08;
            }
            peaks.push((most >> 7).min(255) as u8);
            energy.push(sum);
        }
        if held < block.len() {
            return Some((peaks, energy));
        }
    }
}
/// A steady pulse in a song: its beats a minute and their places.
fn beats(energy: &[f32]) -> (Option<f32>, Vec<f32>) {
    let rate = PEAKS as f32;
    if energy.len() < PEAKS * 4 {
        return (None, vec![]);
    }
    // Sudden rises, compared with how lively the song is around them.
    let loud: Vec<f32> = energy.iter().map(|e| (1. + e * 400.).ln()).collect();
    let mut rise = vec![0_f32; loud.len()];
    for i in 2..loud.len() {
        rise[i] = (loud[i] - loud[i - 1].max(loud[i - 2])).max(0.);
    }
    let mean = rise.iter().sum::<f32>() / rise.len() as f32;
    if mean <= 1e-6 {
        return (None, vec![]);
    }
    rise.iter_mut().for_each(|r| *r = (*r / mean).min(12.));
    let smooth: Vec<f32> = (0..rise.len())
        .map(|i| {
            let at = |k: isize| {
                let i = i as isize + k;
                rise.get(i.max(0) as usize).copied().unwrap_or(0.)
            };
            at(-1) * 0.5 + at(0) + at(1) * 0.5
        })
        .collect();
    let read = |x: f32| {
        let i = x as usize;
        let t = x - i as f32;
        match (smooth.get(i), smooth.get(i + 1)) {
            (Some(a), Some(b)) => a + (b - a) * t,
            _ => 0.,
        }
    };
    // Try every tempo and offset over the first minutes.
    let reach = smooth.len().min(PEAKS * 90) as f32;
    let base = smooth[..reach as usize].iter().sum::<f32>() / reach;
    let mut best = (0_f32, 0_f32, 0_f32);
    let mut tempo = 70_f32;
    while tempo <= 180. {
        let step = rate * 60. / tempo;
        let offsets = step.ceil() as usize;
        for o in 0..offsets {
            let (mut sum, mut n, mut x) = (0., 0., o as f32);
            while x < reach {
                sum += read(x);
                n += 1.;
                x += step;
            }
            // People tap along at around 120.
            let taste = (-(tempo / 120.).log2().powi(2) * 0.9).exp();
            let score = (sum / n / base - 1.) * (0.6 + 0.4 * taste);
            if score > best.0 {
                best = (score, tempo, o as f32);
            }
        }
        tempo += 0.25;
    }
    let (score, tempo, first) = best;
    if score < 0.7 {
        return (None, vec![]);
    }
    // Follow the pulse, so a tempo that is slightly off cannot run away.
    let step = rate * 60. / tempo;
    let (mut x, mut found) = (first, vec![]);
    while x < smooth.len() as f32 {
        let near = (-3..=3)
            .map(|k| x + k as f32)
            .filter(|p| *p >= 0.)
            .max_by(|a, b| {
                let score = |p: f32| read(p) - (p - x).abs() * 0.2;
                score(*a).total_cmp(&score(*b))
            })
            .unwrap_or(x);
        if read(near) > 1.5 {
            x += (near - x) * 0.4;
        }
        found.push(x / rate);
        x += step;
    }
    (Some(tempo), found)
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Energy with a hit on every beat and some noise between them.
    fn drums(tempo: f32, seconds: usize) -> Vec<f32> {
        let mut seed = 7_u32;
        let mut out: Vec<f32> = (0..seconds * PEAKS)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 24) as f32 / 256. * 0.02
            })
            .collect();
        let mut at = 0.3;
        while at < seconds as f32 - 0.1 {
            let i = (at * PEAKS as f32).round() as usize;
            for k in 0..6 {
                if let Some(o) = out.get_mut(i + k) {
                    *o += 0.5 * 0.6_f32.powi(k as i32);
                }
            }
            at += 60. / tempo;
        }
        out
    }
    #[test]
    fn a_steady_beat_is_found() {
        for tempo in [92., 128., 150.] {
            let (pace, found) = beats(&drums(tempo, 60));
            assert!((pace.unwrap() - tempo).abs() < 1., "{pace:?} {tempo}");
            let worst = found.iter().skip(4).map(|b| {
                let n = (b - 0.3) * tempo / 60.;
                (n - n.round()).abs() * 60. / tempo
            });
            assert!(worst.fold(0., f32::max) < 0.04);
        }
        assert_eq!(beats(&[0.; 4000]).0, None);
        let noise = drums(1., 60);
        assert_eq!(beats(&noise[100..]).0, None);
    }
}
