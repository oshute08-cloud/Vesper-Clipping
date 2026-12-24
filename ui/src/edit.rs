//! The decisions in one Studio edit. Frames count from zero. "Source" frames
//! belong to the recording, "edit" frames to the shortened result.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sound {
    pub name: String,
    pub muted: bool,
    /// Percent of the recorded level.
    pub level: u32,
}
/// Fade in and fade out lengths, in frames from the edges of a piece.
pub type Fade = [i64; 2];
/// One exported range and the fades of each sound track inside it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Part {
    pub span: [i64; 2],
    pub fades: Vec<Fade>,
}
/// The export worker accepts this many separate cuts.
pub const MOST_PIECES: usize = 64;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Edit {
    /// Kept source ranges in order. Each end is exclusive.
    pub spans: Vec<[i64; 2]>,
    pub sounds: Vec<Sound>,
    /// Fades by piece, then by sound track. Edits saved before fades have none.
    #[serde(default)]
    fades: Vec<Vec<Fade>>,
    /// Keep the recorded picture packets and start cuts on keyframes.
    pub copy: bool,
}
impl Edit {
    pub fn new(frames: i64, names: &[String]) -> Self {
        Self {
            spans: vec![[0, frames]],
            sounds: names
                .iter()
                .map(|name| Sound {
                    name: name.clone(),
                    muted: false,
                    level: 100,
                })
                .collect(),
            fades: vec![vec![[0; 2]; names.len()]],
            copy: false,
        }
    }
    /// Replace every piece and drop the fades.
    pub fn set_spans(&mut self, spans: Vec<[i64; 2]>) {
        self.fades = vec![vec![[0; 2]; self.sounds.len()]; spans.len()];
        self.spans = spans;
    }
    /// Give an edit saved before fades its empty ones.
    pub fn upgraded(mut self) -> Self {
        if self.fades.is_empty() {
            self.set_spans(self.spans.clone());
        }
        self
    }
    /// Saved edits are only used with a clip they fit.
    pub fn fits(&self, frames: i64, names: &[String]) -> bool {
        let mut end = 0;
        !self.spans.is_empty()
            && self.spans.len() <= MOST_PIECES
            && self.spans.iter().all(|&[a, b]| {
                let ok = end <= a && a < b && b <= frames;
                end = b;
                ok
            })
            && self.sounds.iter().map(|s| &s.name).eq(names)
            && self.sounds.iter().all(|s| s.level <= 200)
            && (self.fades.is_empty()
                || self.fades.len() == self.spans.len()
                    && self.fades.iter().all(|f| {
                        f.len() == self.sounds.len()
                            && f.iter().flatten().all(|n| (0..=frames).contains(n))
                    }))
    }
    /// The fades in effect. A trimmed piece can be shorter than its fades,
    /// which return when it grows again.
    pub fn fade(&self, piece: usize, track: usize) -> Fade {
        let [a, b] = self.spans[piece];
        let [rise, fall] = self.fades[piece][track];
        let rise = rise.min(b - a);
        [rise, fall.min(b - a - rise)]
    }
    /// Set one fade. It stops at the other fade of the same piece.
    pub fn set_fade(&mut self, piece: usize, track: usize, end: bool, frames: i64) {
        let [a, b] = self.spans[piece];
        let mut fade = self.fade(piece, track);
        let other = fade[usize::from(!end)];
        fade[usize::from(end)] = frames.clamp(0, b - a - other);
        self.fades[piece][track] = fade;
    }
    /// How much of a track is left by its fades at a source position.
    pub fn faded(&self, piece: usize, track: usize, source: f64) -> f32 {
        let [a, b] = self.spans[piece];
        let [rise, fall] = self.fade(piece, track);
        let part = |from_edge: f64, length: i64| {
            if length > 0 {
                (from_edge / length as f64).clamp(0., 1.)
            } else {
                1.
            }
        };
        (part(source - a as f64, rise) * part(b as f64 - source, fall)) as f32
    }
    /// Playback gain of each track, matching the export. `heard` is zero for
    /// the Mix, or one more than a track. `weights` are the recorded Mix levels.
    pub fn gains(&self, weights: &[f32], heard: usize) -> Vec<f32> {
        let mixed = self.sounds.iter().filter(|s| !s.muted).count() > 1;
        self.sounds
            .iter()
            .enumerate()
            .map(|(i, s)| {
                if s.muted || (heard > 0 && heard != i + 1) {
                    return 0.;
                }
                let weight = if heard == 0 && mixed { weights[i] } else { 1. };
                weight * s.level as f32 / 100.
            })
            .collect()
    }
    pub fn len(&self) -> i64 {
        self.spans.iter().map(|s| s[1] - s[0]).sum()
    }
    /// The piece holding an edit frame, and that frame in the source.
    pub fn source(&self, at: i64) -> (usize, i64) {
        let mut left = at.clamp(0, self.len() - 1);
        for (i, &[a, b]) in self.spans.iter().enumerate() {
            if left < b - a {
                return (i, a + left);
            }
            left -= b - a;
        }
        unreachable!("the frame is inside the edit")
    }
    /// Where a source position lies in the edit. Removed ones move to the next
    /// kept frame, or to the last one.
    pub fn place(&self, source: f64) -> f64 {
        let mut before = 0.;
        for &[a, b] in &self.spans {
            let (a, b) = (a as f64, b as f64);
            if source < b {
                return before + (source - a).max(0.);
            }
            before += b - a;
        }
        before - 1.
    }
    pub fn keeps(&self, source: i64) -> bool {
        self.spans.iter().any(|&[a, b]| a <= source && source < b)
    }
    pub fn split(&mut self, at: i64) -> bool {
        let (i, frame) = self.source(at);
        let [a, b] = self.spans[i];
        if frame == a || self.spans.len() >= MOST_PIECES {
            return false;
        }
        self.spans[i] = [a, frame];
        self.spans.insert(i + 1, [frame, b]);
        // The outer edges keep their fades and the new ones have none.
        let mut right = self.fades[i].clone();
        for (left, right) in self.fades[i].iter_mut().zip(&mut right) {
            left[1] = 0;
            right[0] = 0;
        }
        self.fades.insert(i + 1, right);
        true
    }
    /// Remove a piece and close the gap.
    pub fn remove(&mut self, index: usize) -> bool {
        if self.spans.len() < 2 {
            return false;
        }
        self.spans.remove(index);
        self.fades.remove(index);
        true
    }
    /// Drop everything before an edit frame.
    pub fn start_at(&mut self, at: i64) {
        let (i, frame) = self.source(at);
        self.spans.drain(..i);
        self.fades.drain(..i);
        self.spans[0][0] = frame;
    }
    /// Drop everything after an edit frame.
    pub fn end_at(&mut self, at: i64) {
        let (i, frame) = self.source(at);
        self.spans.truncate(i + 1);
        self.fades.truncate(i + 1);
        self.spans[i][1] = frame + 1;
    }
    /// Move one edge of a piece without crossing its neighbours.
    pub fn trim(&mut self, index: usize, end: bool, source: i64, frames: i64) {
        let low = if index > 0 {
            self.spans[index - 1][1]
        } else {
            0
        };
        let high = self.spans.get(index + 1).map_or(frames, |s| s[0]);
        let span = &mut self.spans[index];
        if end {
            span[1] = source.clamp(span[0] + 1, high);
        } else {
            span[0] = source.clamp(low, span[1] - 1);
        }
    }
    /// The ranges to export. A split alone is not a cut.
    pub fn cuts(&self) -> Vec<[i64; 2]> {
        joined(self.spans.iter().copied())
    }
    /// The ranges to export when every cut must start on a keyframe.
    pub fn copied(&self, keys: &[i64]) -> Vec<[i64; 2]> {
        joined(self.spans.iter().map(|&[a, b]| [keyframe(keys, a), b]))
    }
    /// Every piece with its fades, or nothing when there are none. `keys` are
    /// given when cuts move back to keyframes. The added sound joins the fade
    /// in, so it cannot play at full level before the fade starts.
    pub fn parts(&self, keys: Option<&[i64]>) -> Vec<Part> {
        let mut end = 0;
        let parts: Vec<_> = self
            .spans
            .iter()
            .enumerate()
            .map(|(i, &[a, b])| {
                let start = keys.map_or(a, |k| keyframe(k, a)).max(end);
                end = b;
                let fades = (0..self.sounds.len())
                    .map(|track| {
                        let [rise, fall] = self.fade(i, track);
                        [if rise > 0 { rise + a - start } else { 0 }, fall]
                    })
                    .collect();
                Part {
                    span: [start, b],
                    fades,
                }
            })
            .collect();
        let any = parts.iter().any(|p| p.fades.iter().any(|f| *f != [0; 2]));
        if any { parts } else { vec![] }
    }
}
/// The last keyframe at or before a frame.
fn keyframe(keys: &[i64], frame: i64) -> i64 {
    let after = keys.partition_point(|&k| k <= frame);
    after.checked_sub(1).map_or(0, |i| keys[i])
}
fn joined(spans: impl Iterator<Item = [i64; 2]>) -> Vec<[i64; 2]> {
    let mut out: Vec<[i64; 2]> = vec![];
    for [a, b] in spans {
        match out.last_mut() {
            Some(last) if a <= last[1] => last[1] = b.max(last[1]),
            _ => out.push([a, b]),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn edit(spans: &[[i64; 2]]) -> Edit {
        let mut e = Edit::new(1000, &["Game".to_owned(), "Mic".to_owned()]);
        e.set_spans(spans.to_vec());
        e
    }
    #[test]
    fn fades_stay_with_their_edges() {
        let mut e = edit(&[[0, 1000]]);
        assert!(e.parts(None).is_empty());
        e.set_fade(0, 0, false, 100);
        e.set_fade(0, 0, true, 200);
        assert_eq!((e.fade(0, 0), e.fade(0, 1)), ([100, 200], [0, 0]));
        assert_eq!(e.faded(0, 0, 50.), 0.5);
        assert_eq!(e.faded(0, 0, 500.), 1.);
        assert_eq!(e.faded(0, 0, 900.), 0.5);
        assert!(e.split(400));
        assert_eq!((e.fade(0, 0), e.fade(1, 0)), ([100, 0], [0, 200]));
        // A short piece shortens the fade, which returns with its length.
        e.trim(1, false, 950, 1000);
        assert_eq!(e.fade(1, 0), [0, 50]);
        e.trim(1, false, 400, 1000);
        assert_eq!(e.fade(1, 0), [0, 200]);
        // The two fades of a piece never overlap.
        e.set_fade(1, 0, false, 5000);
        assert_eq!(e.fade(1, 0), [400, 200]);
        assert!(e.remove(0));
        assert_eq!(e.fade(0, 0), [400, 200]);
        e.set_spans(vec![[0, 10], [20, 30]]);
        assert!(e.parts(None).is_empty() && e.fits(1000, &["Game".into(), "Mic".into()]));
    }
    #[test]
    fn copied_starts_are_part_of_the_fade() {
        let keys = [0, 120, 240];
        let mut e = edit(&[[0, 100], [150, 200], [210, 300]]);
        e.set_fade(1, 1, false, 20);
        e.set_fade(2, 0, false, 30);
        let spans = |parts: Vec<Part>| parts.iter().map(|p| p.span).collect::<Vec<_>>();
        assert_eq!(spans(e.parts(None)), e.spans);
        let parts = e.parts(Some(&keys));
        assert_eq!(parts[1].fades, [[0, 0], [50, 0]]);
        // The third start would reach back into the second piece.
        assert_eq!(parts[2].span, [200, 300]);
        assert_eq!(parts[2].fades, [[40, 0], [0, 0]]);
        assert_eq!(joined(spans(parts).into_iter()), e.copied(&keys));
    }
    #[test]
    fn playback_gains_follow_the_export() {
        let mut e = edit(&[[0, 10]]);
        assert_eq!(e.gains(&[1., 0.4], 0), [1., 0.4]);
        e.sounds[1].level = 150;
        assert_eq!(e.gains(&[1., 0.5], 0), [1., 0.75]);
        assert_eq!(e.gains(&[1., 0.5], 2), [0., 1.5]);
        // One remaining track is exported by itself, not at its Mix level.
        e.sounds[0].muted = true;
        assert_eq!(e.gains(&[1., 0.5], 0), [0., 1.5]);
        assert_eq!(e.gains(&[1., 0.5], 1), [0., 0.]);
    }
    #[test]
    fn edits_saved_before_fades_still_open() {
        let names = ["Game".to_owned()];
        let old = r#"{"spans":[[0,5],[7,9]],"sounds":[{"name":"Game","muted":false,"level":80}],"copy":true}"#;
        let e: Edit = serde_json::from_str(old).unwrap();
        assert!(e.fits(9, &names));
        let e = e.upgraded();
        assert!(e.fits(9, &names) && e.fade(1, 0) == [0, 0] && e.parts(None).is_empty());
    }
    #[test]
    fn frames_map_between_the_edit_and_its_source() {
        let e = edit(&[[10, 20], [50, 60]]);
        assert_eq!(e.len(), 20);
        assert_eq!(e.source(0), (0, 10));
        assert_eq!(e.source(9), (0, 19));
        assert_eq!(e.source(10), (1, 50));
        assert_eq!(e.source(99), (1, 59));
        for at in 0..20 {
            assert_eq!(e.place(e.source(at).1 as f64), at as f64);
        }
        // Removed frames move to the next kept one.
        assert_eq!(e.place(0.), 0.);
        assert_eq!(e.place(30.), 10.);
        assert_eq!(e.place(900.), 19.);
        assert!(e.keeps(19) && !e.keeps(20) && !e.keeps(49));
    }
    #[test]
    fn split_and_delete_close_the_gap() {
        let mut e = edit(&[[0, 1000]]);
        assert!(!e.split(0) && !e.remove(0));
        assert!(e.split(300) && e.split(600));
        assert!(!e.split(300));
        // Splitting alone changes nothing in the result.
        assert_eq!(e.cuts(), [[0, 1000]]);
        assert!(e.remove(1));
        assert_eq!(e.cuts(), [[0, 300], [600, 1000]]);
        assert_eq!(e.len(), 700);
    }
    #[test]
    fn trimming_never_crosses_a_neighbour() {
        let mut e = edit(&[[100, 200], [300, 400]]);
        e.trim(1, false, 50, 1000);
        assert_eq!(e.spans[1], [200, 400]);
        e.trim(1, false, 900, 1000);
        assert_eq!(e.spans[1], [399, 400]);
        e.trim(0, true, 900, 1000);
        assert_eq!(e.spans[0], [100, 399]);
        e.trim(1, true, 5000, 1000);
        assert_eq!(e.spans[1], [399, 1000]);
        let mut e = edit(&[[0, 100], [200, 300], [400, 500]]);
        e.start_at(150);
        assert_eq!(e.spans, [[250, 300], [400, 500]]);
        e.end_at(9);
        assert_eq!(e.spans, [[250, 260]]);
    }
    #[test]
    fn copying_extends_starts_back_to_keyframes() {
        let keys = [0, 120, 240, 360];
        assert_eq!(edit(&[[130, 300]]).copied(&keys), [[120, 300]]);
        assert_eq!(edit(&[[120, 300]]).copied(&keys), [[120, 300]]);
        // An extended start can meet the piece before it.
        let e = edit(&[[0, 130], [200, 300]]);
        assert_eq!(e.copied(&keys), [[0, 300]]);
        assert_eq!(
            edit(&[[0, 100], [250, 300]]).copied(&keys),
            [[0, 100], [240, 300]]
        );
    }
    #[test]
    fn saved_edits_must_fit_their_clip() {
        let names = ["Game".to_owned()];
        let e = Edit::new(500, &names);
        assert!(e.fits(500, &names) && !e.fits(499, &names) && !e.fits(500, &[]));
        for spans in [vec![], vec![[5, 5]], vec![[0, 50], [40, 60]]] {
            let mut e = e.clone();
            e.set_spans(spans);
            assert!(!e.fits(500, &names));
        }
        let mut e = e;
        e.fades.push(vec![[0; 2]]);
        assert!(!e.fits(500, &names));
    }
}
