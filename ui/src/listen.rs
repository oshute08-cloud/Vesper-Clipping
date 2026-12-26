//! Hear an edit's own levels, mutes and fades while it plays. The native mixer
//! reads the separate tracks and follows the picture's clock.
use super::*;
use edit::Edit;
use std::{ffi::c_void, os::windows::ffi::OsStrExt, path::Path, ptr::NonNull, sync::Arc};

unsafe extern "C" {
    fn vesper_listen_new(
        paths: *const *const u16,
        ends: *const i64,
        streams: *const Source,
        clips: i32,
        count: i32,
    ) -> *mut c_void;
    fn vesper_listen_free(p: *mut c_void);
    fn vesper_listen_run(p: *mut c_void);
    fn vesper_listen_stop(p: *mut c_void);
    fn vesper_listen_plan(p: *mut c_void, gains: *const f32, pieces: *const Piece, count: i32);
    fn vesper_listen_songs(p: *mut c_void, tapes: *const *const u16, songs: *const Song, n: i32);
    fn vesper_listen_follow(p: *mut c_void, position: f64, rolling: i32, still: f64);
    fn vesper_listen_state(p: *mut c_void, error: *mut f64) -> i32;
    #[cfg(test)]
    fn vesper_listen_render(p: *mut c_void, from: i64, out: *mut f32, count: i32) -> i32;
}
const MOST: usize = TRACKS.len();

/// A separate track: its audio stream number, and the encoder's lead-in to skip.
#[repr(C)]
#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Source {
    pub stream: u32,
    pub padding: u32,
}
/// A clip on the timeline: its file, the picture after its last one, and its
/// stream for every track of the timeline.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Reel {
    pub path: std::path::PathBuf,
    pub end: i64,
    pub streams: Vec<Source>,
}
impl Source {
    /// The clip does not have this track.
    pub const NONE: Self = Self {
        stream: u32::MAX,
        padding: 0,
    };
}
/// One kept range in source samples, laid out as in listen.cpp.
#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
struct Piece {
    from: i64,
    to: i64,
    rise: [i64; MOST],
    fall: [i64; MOST],
    /// The finished sample it starts on, and its speed.
    out: f64,
    rate: f64,
    /// Volumes at the start and after the first `swell` samples.
    from_loud: [f32; MOST],
    loud: [f32; MOST],
    swell: i64,
}
/// A song in finished samples, laid out as in listen.cpp.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
struct Song {
    at: i64,
    from: i64,
    end: i64,
    rise: i64,
    fall: i64,
    level: f32,
    clip: f32,
}
/// The same numbers as the exporter's filters.
fn song(song: &crate::edit::Song, all: f64) -> Song {
    let sample = |seconds: f64| (seconds * 48000.).round() as i64;
    let start = f64::from(song.at).min(all);
    let end = song.end(all).max(start);
    Song {
        at: sample(start),
        from: sample(song.from.into()),
        end: sample(end),
        rise: sample(if song.at > 0. { 0.15 } else { 0.02 }),
        fall: sample(f64::from(song.fade).min(end - start).max(0.001)),
        level: song.level as f32 / 100.,
        clip: song.clip as f32 / 100.,
    }
}
/// Samples in which the volume glides at the start of a piece.
pub fn swell(samples: i64) -> i64 {
    ((crate::edit::SWELL * 48000.) as i64).min(samples).max(1)
}
/// The same rounding as the exporter.
fn sample(frame: i64, fps: u32) -> i64 {
    (frame as f64 * 48000. / f64::from(fps)).round() as i64
}
/// The pieces to hear while `current` plays. A moment can be there more than
/// once, but the mixer only knows the recording's time. So it gets the piece on
/// screen, what goes on from it, and any others that share no moment with them.
fn heard(edit: &Edit, current: usize) -> Vec<usize> {
    let count = edit.spans.len();
    let chain = (current + 1..count).take_while(|&i| edit.joins(i));
    let mut kept: Vec<usize> = (current..count.min(current + 1)).chain(chain).collect();
    for i in 0..count {
        let [a, b] = edit.spans[i];
        let shared = |&k: &usize| a < edit.spans[k][1] && edit.spans[k][0] < b;
        if !kept.iter().any(shared) {
            kept.push(i);
        }
    }
    kept
}
/// In the order of the recording. `out` tells their place in the edit.
fn pieces(edit: &Edit, fps: u32, current: usize) -> Vec<Piece> {
    let pace = edit.pace(fps);
    let mut all: Vec<_> = (heard(edit, current).into_iter())
        .map(|i| {
            let [a, b] = edit.spans[i];
            let (from, to) = (sample(a, fps), sample(b, fps));
            let mut piece = Piece {
                from,
                to,
                rise: [0; MOST],
                fall: [0; MOST],
                out: (pace.start(i) + edit.still(i)) * 48000.,
                rate: edit.speed(i),
                from_loud: [1.; MOST],
                loud: [1.; MOST],
                swell: swell(to - from),
            };
            for track in 0..edit.sounds.len().min(MOST) {
                let [rise, fall] = edit.fade(i, track);
                piece.rise[track] = sample(a + rise, fps) - from;
                piece.fall[track] = to - sample(b - fall, fps);
                [piece.from_loud[track], piece.loud[track]] = edit.swell(i, track);
            }
            piece
        })
        .collect();
    all.sort_by_key(|p| p.from);
    all
}

struct Handle(NonNull<c_void>);
// The native side locks everything shared between its thread and this one.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { vesper_listen_free(self.0.as_ptr()) }
    }
}
pub struct Listener {
    handle: Arc<Handle>,
    sent: (Vec<f32>, Vec<Piece>),
    sung: Vec<(std::path::PathBuf, Song)>,
}
impl Listener {
    fn new(reels: &[Reel], fps: u32) -> Option<Self> {
        let count = reels.first()?.streams.len();
        if reels.iter().any(|r| r.streams.len() != count) {
            return None;
        }
        let wide = |r: &Reel| -> Vec<u16> { r.path.as_os_str().encode_wide().chain([0]).collect() };
        let paths: Vec<_> = reels.iter().map(wide).collect();
        let paths: Vec<_> = paths.iter().map(|p| p.as_ptr()).collect();
        let ends: Vec<_> = reels.iter().map(|r| sample(r.end, fps)).collect();
        let streams: Vec<_> = reels.iter().flat_map(|r| r.streams.clone()).collect();
        let handle = unsafe {
            vesper_listen_new(
                paths.as_ptr(),
                ends.as_ptr(),
                streams.as_ptr(),
                reels.len() as i32,
                count as i32,
            )
        };
        Some(Self {
            handle: Arc::new(Handle(NonNull::new(handle)?)),
            sent: (vec![], vec![]),
            sung: vec![],
        })
    }
    /// Read the tracks on the kept thread until this is dropped.
    pub fn start(reels: &[Reel], fps: u32, thread: &mut worker::Worker) -> Option<Self> {
        let listener = Self::new(reels, fps)?;
        let handle = listener.handle.clone();
        thread.run(move || unsafe { vesper_listen_run(handle.0.as_ptr()) });
        Some(listener)
    }
    pub fn plan(&mut self, edit: &Edit, fps: u32, gains: Vec<f32>, current: usize) {
        let plan = (gains, pieces(edit, fps, current));
        if plan != self.sent {
            unsafe {
                vesper_listen_plan(
                    self.handle.0.as_ptr(),
                    plan.0.as_ptr(),
                    plan.1.as_ptr(),
                    plan.1.len() as i32,
                );
            }
            self.sent = plan;
        }
    }
    /// Play these prepared songs along. Each has its samples in a file.
    pub fn sing(&mut self, edit: &Edit, fps: u32, tapes: &[(&crate::edit::Song, &Path)]) {
        let all = edit.pace(fps).length();
        let wanted: Vec<_> = (tapes.iter())
            .map(|(s, tape)| (tape.to_path_buf(), song(s, all)))
            .collect();
        if wanted != self.sung {
            let wide = |p: &std::path::PathBuf| -> Vec<u16> {
                p.as_os_str().encode_wide().chain([0]).collect()
            };
            let names: Vec<_> = wanted.iter().map(|(p, _)| wide(p)).collect();
            let names: Vec<_> = names.iter().map(|n| n.as_ptr()).collect();
            let songs: Vec<_> = wanted.iter().map(|(_, s)| *s).collect();
            let p = self.handle.0.as_ptr();
            unsafe { vesper_listen_songs(p, names.as_ptr(), songs.as_ptr(), songs.len() as i32) }
            self.sung = wanted;
        }
    }
    /// Report where the picture is, in source seconds.
    /// `still` is how long the picture will go on standing still, if it does.
    /// Songs play on then.
    pub fn follow(&self, position: f64, rolling: bool, still: f64) {
        let p = self.handle.0.as_ptr();
        unsafe { vesper_listen_follow(p, position, i32::from(rolling), still) }
    }
    fn state(&self) -> (i32, f64) {
        let mut error = 0.;
        let state = unsafe { vesper_listen_state(self.handle.0.as_ptr(), &mut error) };
        (state, error)
    }
    pub fn failed(&self) -> bool {
        self.state().0 < 0
    }
    /// How far the sound is behind the picture, for checks.
    #[cfg(test)]
    pub fn error(&self) -> f64 {
        self.state().1
    }
}
impl Drop for Listener {
    fn drop(&mut self) {
        // The thread frees the rest once it has noticed.
        unsafe { vesper_listen_stop(self.handle.0.as_ptr()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repeated_moment_is_heard_where_it_plays() {
        let mut edit = Edit::new(1000, &["Game".to_owned()]);
        edit.set_spans(vec![[0, 600], [420, 600], [600, 900], [950, 1000]]);
        let which = |i| {
            let mut kept = heard(&edit, i);
            kept.sort_unstable();
            kept
        };
        assert_eq!((which(0), which(1)), (vec![0, 2, 3], vec![1, 2, 3]));
        // Without a repeat the plan never changes while playing.
        edit.set_spans(vec![[500, 600], [0, 100], [100, 300]]);
        assert!((0..3).all(|i| pieces(&edit, 60, i) == pieces(&edit, 60, 0)));
    }
    /// VESPER_LISTEN_ORDER holds an export order. Writes the sound playback
    /// would make for it to VESPER_LISTEN_OUT, cut like the export.
    #[test]
    #[ignore]
    fn render_like_the_export() {
        let read = |name: &str| std::path::PathBuf::from(std::env::var_os(name).unwrap());
        let order: serde_json::Value =
            serde_json::from_slice(&std::fs::read(read("VESPER_LISTEN_ORDER")).unwrap()).unwrap();
        let edit: Edit = serde_json::from_value(order["edit"].clone()).unwrap();
        let edit = edit.upgraded();
        let weights: Vec<f32> = serde_json::from_value(order["weights"].clone()).unwrap();
        let path = std::path::PathBuf::from(order["source"].as_str().unwrap());
        let heard = order["heard"].as_u64().unwrap() as usize;
        let sources = [1, 2, 3].map(|stream| Source {
            stream,
            padding: 1024,
        });
        let reel = Reel {
            path,
            end: i64::MAX >> 20,
            streams: sources.to_vec(),
        };
        let mut listener = Listener::new(&[reel], 120).unwrap();
        let tapes: Vec<std::path::PathBuf> =
            serde_json::from_value(order["tapes"].clone()).unwrap_or_default();
        let tapes: Vec<_> = (edit.look.songs.iter())
            .zip(tapes.iter().map(|t| &**t))
            .collect();
        listener.sing(&edit, 120, &tapes);
        let mut out = vec![];
        for i in 0..edit.spans.len() {
            listener.plan(&edit, 120, edit.gains(&weights, heard), i);
            let own = (edit.pace(120).start(i) + edit.still(i)) * 48000.;
            let piece = (listener.sent.1.iter())
                .find(|p| p.out == own)
                .copied()
                .unwrap();
            let count = ((piece.to - piece.from) as f64 / piece.rate).round() as usize;
            let mut block = vec![0_f32; count * 2];
            let handle = listener.handle.0.as_ptr();
            let ok = unsafe {
                vesper_listen_render(handle, piece.from, block.as_mut_ptr(), count as i32)
            };
            assert_eq!(ok, 1);
            out.extend(block.iter().flat_map(|v| v.to_le_bytes()));
        }
        std::fs::write(read("VESPER_LISTEN_OUT"), out).unwrap();
    }
}
