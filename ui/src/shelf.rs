//! How clips of different shapes lie in the Library. Every tile has the shape
//! of its clip, and every row is as wide as the page.
use super::*;

/// The shape of nearly every clip.
pub const WIDE: f32 = 16. / 9.;
const GAP: f32 = 16.;
/// Room for the words under a tile.
pub const WORDS: f32 = 69.;
/// How high a row wants to be when an upright clip is in it. Those are narrow,
/// and lower they would be too small to see.
const TALL: f32 = 330.;

pub struct Line {
    /// Its clips, by their place in the list.
    pub clips: std::ops::Range<usize>,
    /// From the top of the first row.
    pub top: f32,
    pub height: f32,
}
/// How wide a tile is for its height. Nothing gets thinner than a phone.
fn shown(shape: f32) -> f32 {
    shape.clamp(9. / 16., WIDE)
}
/// Put clips of these shapes in rows, `across` wide ones to a row.
pub fn lines(shapes: &[f32], width: f32, across: usize) -> Vec<Line> {
    let usual = (width / across as f32 - GAP) / WIDE;
    let (mut found, mut from, mut top) = (vec![], 0, 0.);
    while from < shapes.len() {
        let (mut to, mut sum, mut upright) = (from, 0., false);
        let height = loop {
            sum += shown(shapes[to]);
            upright |= shapes[to] < 1.;
            to += 1;
            let goal = if upright { TALL.max(usual) } else { usual };
            let full = (width - (to - from) as f32 * GAP) / sum;
            // Filled, so it takes the height that fits exactly.
            if full <= goal + 0.5 {
                break full;
            }
            // The last row stays as it is.
            if to == shapes.len() {
                break goal;
            }
        };
        let height = height.clamp(150., 400.);
        found.push(Line {
            clips: from..to,
            top,
            height,
        });
        top += height + WORDS;
        from = to;
    }
    found
}
/// Where the tiles of a row are. `left` is that of the row.
pub fn tiles<'a>(
    line: &'a Line,
    shapes: &'a [f32],
    left: f32,
    top: f32,
) -> impl Iterator<Item = (usize, Rect)> + 'a {
    let mut x = left;
    line.clips.clone().map(move |i| {
        let w = line.height * shown(shapes[i]);
        let r = rect(x, top, w, line.height);
        x += w + GAP;
        (i, r)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const UP: f32 = 9. / 16.;
    #[test]
    fn wide_clips_lie_as_before() {
        for (width, across) in [(1342., 3), (1900., 4), (1342., 2)] {
            let shapes = vec![WIDE; 10];
            let all = lines(&shapes, width, across);
            assert_eq!(all.len(), 10_usize.div_ceil(across));
            let tile = width / across as f32 - GAP;
            for line in &all {
                assert!((line.height - tile / WIDE).abs() < 0.6, "{}", line.height);
            }
            let (_, r) = tiles(&all[1], &shapes, 25., 0.).next().unwrap();
            assert!((r.width() - tile).abs() < 1. && r.left() == 25.);
        }
    }
    #[test]
    fn every_shape_keeps_itself_and_rows_are_full() {
        let shapes = [
            WIDE, UP, WIDE, UP, UP, UP, WIDE, 1., WIDE, WIDE, WIDE, 0.8, UP, UP, UP, UP, UP, UP,
            UP, WIDE,
        ];
        let width = 1342.;
        let all = lines(&shapes, width, 3);
        let mut next = 0;
        for (n, line) in all.iter().enumerate() {
            assert_eq!(line.clips.start, next);
            next = line.clips.end;
            let mut right = 0.;
            for (i, r) in tiles(line, &shapes, 0., line.top) {
                assert!((r.aspect_ratio() - shapes[i]).abs() < 0.01);
                assert!(r.width() > 150., "{} {}", shapes[i], r.width());
                assert!(r.left() >= right);
                right = r.right();
            }
            assert!(right <= width + 1.);
            // All but the last reach from one side to the other.
            if n + 1 < all.len() {
                assert!(right > width - GAP - 1.5, "row {n} ends at {right}");
                assert!(all[n + 1].top >= line.top + line.height + WORDS - 0.1);
            }
        }
        assert_eq!(next, shapes.len());
        assert!(lines(&[], width, 3).is_empty());
    }
}
