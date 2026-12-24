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
/// The export worker accepts this many separate cuts.
pub const MOST_PIECES: usize = 64;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Edit {
    /// Kept source ranges in order. Each end is exclusive.
    pub spans: Vec<[i64; 2]>,
    pub sounds: Vec<Sound>,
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
            copy: false,
        }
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
        true
    }
    /// Remove a piece and close the gap.
    pub fn remove(&mut self, index: usize) -> bool {
        if self.spans.len() < 2 {
            return false;
        }
        self.spans.remove(index);
        true
    }
    /// Drop everything before an edit frame.
    pub fn start_at(&mut self, at: i64) {
        let (i, frame) = self.source(at);
        self.spans.drain(..i);
        self.spans[0][0] = frame;
    }
    /// Drop everything after an edit frame.
    pub fn end_at(&mut self, at: i64) {
        let (i, frame) = self.source(at);
        self.spans.truncate(i + 1);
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
        joined(self.spans.iter().map(|&[a, b]| {
            let key = keys.partition_point(|&k| k <= a);
            [key.checked_sub(1).map_or(0, |i| keys[i]), b]
        }))
    }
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
        Edit {
            spans: spans.to_vec(),
            ..Edit::new(1000, &[])
        }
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
            assert!(!Edit { spans, ..e.clone() }.fits(500, &names));
        }
    }
}
