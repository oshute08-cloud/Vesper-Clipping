//! Suggest where something happened, from how loud each sound track is
//! compared with the rest of the same clip. Nothing is sent anywhere, and a
//! suggestion never changes a clip by itself.

/// Waveform peaks per second, as Studio reads them.
pub const PEAKS: usize = 200;
/// Quarter second steps.
const STEP: usize = PEAKS / 4;
/// Two suggestions are at least this many seconds apart.
const APART: f32 = 7.;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Moment {
    /// Seconds from the start of the clip.
    pub at: f32,
    /// How far above the clip's usual level, in noise widths.
    pub score: f32,
    pub reason: String,
}

fn middle(values: &mut [f32]) -> f32 {
    if values.is_empty() {
        return 0.;
    }
    let half = values.len() / 2;
    *values.select_nth_unstable_by(half, f32::total_cmp).1
}
/// How unusual each quarter second of one track is, never below zero.
fn surprise(wave: &[u8]) -> Vec<f32> {
    let level: Vec<f32> = wave
        .chunks(STEP)
        .map(|w| {
            let power = w.iter().map(|&v| f32::from(v).powi(2)).sum::<f32>() / w.len() as f32;
            // Decibels above a floor, so silence is not infinitely quiet.
            10. * (power + 4.).log10()
        })
        .collect();
    let usual = middle(&mut level.clone());
    let mut spread: Vec<f32> = level.iter().map(|v| (v - usual).abs()).collect();
    // A steady track still needs a clear rise before it counts.
    let width = (middle(&mut spread) * 1.4826).max(2.5);
    let raw: Vec<f32> = level.iter().map(|v| (v - usual) / width).collect();
    (0..raw.len())
        .map(|i| {
            let near = &raw[i.saturating_sub(1)..(i + 2).min(raw.len())];
            (near.iter().sum::<f32>() / near.len() as f32).max(0.)
        })
        .collect()
}
/// The most unusual moments, best first. `names` match the waves.
pub fn find(names: &[String], waves: &[Vec<u8>], most: usize) -> Vec<Moment> {
    let tracks: Vec<_> = names
        .iter()
        .zip(waves)
        .map(|(name, wave)| (name.as_str(), surprise(wave)))
        .collect();
    let count = tracks.iter().map(|t| t.1.len()).max().unwrap_or(0);
    let score = |i: usize| {
        tracks
            .iter()
            .map(|(name, s)| {
                let weight = match *name {
                    "Discord" => 0.7,
                    // A loud song is not a moment.
                    "Media" => 0.,
                    _ => 1.,
                };
                weight * s.get(i).copied().unwrap_or(0.)
            })
            .sum::<f32>()
    };
    let scores: Vec<f32> = (0..count).map(score).collect();
    let mut order: Vec<usize> = (0..count).filter(|&i| scores[i] >= 2.2).collect();
    order.sort_by(|a, b| scores[*b].total_cmp(&scores[*a]));
    let mut found: Vec<Moment> = vec![];
    for i in order {
        let at = i as f32 * STEP as f32 / PEAKS as f32;
        if found.len() >= most {
            break;
        }
        if found.iter().any(|m| (m.at - at).abs() < APART) {
            continue;
        }
        let loud: Vec<&str> = tracks
            .iter()
            .filter(|(name, s)| *name != "Media" && s.get(i).is_some_and(|v| *v >= 1.2))
            .map(|(name, _)| match *name {
                "Mic" => "voice",
                "Discord" => "friends",
                _ => "game",
            })
            .collect();
        let reason = if loud.is_empty() {
            "Louder than usual".into()
        } else {
            format!("Loud {}", loud.join(" and "))
        };
        found.push(Moment {
            at,
            score: scores[i],
            reason,
        });
    }
    found
}
/// Source ranges around the moments, in order and without overlaps.
pub fn ranges(moments: &[Moment], fps: f64, frames: i64, before: f64, after: f64) -> Vec<[i64; 2]> {
    let mut spans: Vec<[i64; 2]> = moments
        .iter()
        .map(|m| {
            let at = f64::from(m.at);
            [
                (((at - before) * fps) as i64).clamp(0, frames),
                (((at + after) * fps) as i64).clamp(0, frames),
            ]
        })
        .filter(|s| s[1] > s[0])
        .collect();
    spans.sort_unstable();
    let mut joined: Vec<[i64; 2]> = vec![];
    for [a, b] in spans {
        match joined.last_mut() {
            Some(last) if a <= last[1] => last[1] = last[1].max(b),
            _ => joined.push([a, b]),
        }
    }
    joined
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Noise with a loud part.
    fn track(seconds: usize, base: u8, loud: &[(usize, usize, u8)]) -> Vec<u8> {
        let mut seed = 7_u32;
        (0..seconds * PEAKS)
            .map(|i| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                let level = loud
                    .iter()
                    .find(|(a, b, _)| (a * PEAKS..b * PEAKS).contains(&i))
                    .map_or(base, |l| l.2);
                level / 2 + ((seed >> 16) % u32::from(level / 2 + 1)) as u8
            })
            .collect()
    }
    fn names(n: &[&str]) -> Vec<String> {
        n.iter().map(|n| (*n).to_owned()).collect()
    }
    #[test]
    fn loud_parts_are_found_with_their_reason() {
        let game = track(60, 20, &[(40, 42, 200)]);
        let mic = track(60, 4, &[(12, 14, 150), (40, 42, 150)]);
        let found = find(&names(&["Game", "Mic"]), &[game, mic], 5);
        assert_eq!(found.len(), 2);
        assert!((40.0..42.).contains(&found[0].at) && (12.0..14.).contains(&found[1].at));
        assert_eq!(found[0].reason, "Loud game and voice");
        assert_eq!(found[1].reason, "Loud voice");
    }
    #[test]
    fn steady_or_silent_clips_have_no_moments() {
        for base in [0, 12, 120, 255] {
            assert!(find(&names(&["Game"]), &[track(45, base, &[])], 5).is_empty());
        }
        assert!(find(&[], &[], 5).is_empty());
        assert!(find(&names(&["Game"]), &[vec![]], 5).is_empty());
    }
    #[test]
    fn ranges_join_and_stay_inside_the_clip() {
        let m = |at| Moment {
            at,
            score: 3.,
            reason: String::new(),
        };
        let spans = ranges(&[m(30.), m(1.), m(34.)], 10., 360, 4., 3.);
        assert_eq!(spans, [[0, 40], [260, 360]]);
        assert!(ranges(&[], 10., 360, 4., 3.).is_empty());
    }
}
