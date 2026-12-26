//! Several clips on one timeline. Each stays where it is, see strip.rs.
use super::*;
use strip::{Part, Strip};
use work::{Fail, append as videos};

/// Clips that are on their way to the timeline, or now ready for it.
pub(super) struct Adding {
    done: Receiver<Result<Added, String>>,
    /// The clip or timeline that is being edited, if any.
    to: Option<PathBuf>,
    title: String,
}
struct Added {
    path: PathBuf,
    /// The pictures of each new clip on the timeline.
    spans: Vec<[i64; 2]>,
    clip: Clip,
}
/// A clip from elsewhere that is being converted.
pub(super) struct Converting {
    job: join::Job,
    line: PathBuf,
    target: PathBuf,
}
fn why(fail: Fail, path: &Path) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let name = recorder::short(&name, 24);
    match fail {
        Fail::Io(e) if e.kind() == std::io::ErrorKind::NotFound => format!("{name} is not there"),
        Fail::Io(_) => format!("{name} cannot be read"),
        Fail::Space => "Not enough free space for this".into(),
        _ => format!("{name} is not a video that Vesper can use"),
    }
}
/// The longest timeline, in seconds.
const LONGEST: f64 = 3600.;

fn part(path: &Path, (fps, frame): (i64, edit::Frame), home: &Path) -> Result<Part, String> {
    let about = videos::about(path, fps, frame).map_err(|e| why(e, path))?;
    let (clip, _) = identity(path).ok_or_else(|| why(Fail::Bad("Gone"), path))?;
    let mut part = Part {
        path: path.into(),
        frames: about.frames,
        names: about.names,
        ready: None,
        poster: None,
        clip,
    };
    if !about.fits {
        let shape = match (frame.upright, frame.lines) {
            (false, 1080) => String::new(),
            (true, 1080) => ":upright".into(),
            (up, lines) => format!(":{lines}{}", if up { "u" } else { "" }),
        };
        let name = file_name(&format!("{}:{fps}{shape}", part.clip));
        let place = home.join("converted").join(name);
        let (ready, poster) = (
            place.with_extension("mp4"),
            place.with_extension("first.mp4"),
        );
        let made = place.parent().unwrap();
        std::fs::create_dir_all(made).map_err(|e| why(e.into(), path))?;
        if !ready.is_file() && !poster.is_file() {
            videos::poster(path, (fps, frame), &poster).map_err(|e| why(e, path))?;
        }
        (part.ready, part.poster) = (Some(ready), Some(poster));
    }
    Ok(part)
}
/// Put clips behind those of a timeline, or behind the only one so far.
fn build(home: &Path, first: &Path, title: &str, next: &[PathBuf]) -> Result<Added, String> {
    let (path, mut strip) = if strip::is(first) {
        let strip = Strip::open(first).ok_or("This timeline cannot be read")?;
        (first.to_path_buf(), strip)
    } else {
        let fps = videos::rate(first).map_err(|e| why(e, first))?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |t| t.as_nanos());
        let frame = videos::frame(first).map_err(|e| why(e, first))?;
        let strip = Strip {
            title: title.into(),
            fps,
            upright: frame.upright,
            lines: frame.lines,
            parts: vec![part(first, (fps, frame), home)?],
        };
        (home.join("timelines").join(format!("{now}.strip")), strip)
    };
    let mut spans = vec![];
    for file in next {
        let from = strip.frames();
        strip
            .parts
            .push(part(file, (strip.fps, strip.frame()), home)?);
        spans.push([from, strip.frames()]);
    }
    if strip.frames() as f64 / strip.fps as f64 > LONGEST {
        return Err("Together they are too long".into());
    }
    let failed = |e: std::io::Error| why(e.into(), &path);
    std::fs::create_dir_all(path.parent().unwrap()).map_err(failed)?;
    strip.store(&path).map_err(failed)?;
    // What was pressed and filmed goes along.
    let lengths = (strip.parts.iter())
        .map(|p| (p.path.clone(), [0., p.frames as f64 / strip.fps as f64]))
        .collect::<Vec<_>>();
    work::carry_inputs(&details::notes_file(), &path, &lengths);
    let clip = read(&path).ok_or("This timeline cannot be read")?;
    Ok(Added { path, spans, clip })
}
/// Like `inspect`, for a timeline.
pub(super) fn read(path: &Path) -> Option<Clip> {
    let strip = Strip::open(path)?;
    let row = strip::row(path)?;
    let names = strip.names();
    let mut end = 0;
    let mut reels = vec![];
    for part in &strip.parts {
        end += part.frames;
        let own = if part.pending() {
            None
        } else {
            Some(inspect(part.file())?)
        };
        let stream = |name: &String| {
            let own = own.as_ref()?;
            let at = own.names.iter().position(|n| n == name)?;
            Some(own.streams[at])
        };
        reels.push(listen::Reel {
            path: part.file().into(),
            end,
            streams: (names.iter())
                .map(|n| stream(n).unwrap_or(listen::Source::NONE))
                .collect(),
        });
    }
    let keys = (row.stream.packets.iter().zip(0..))
        .filter(|(p, _)| p.key)
        .map(|(_, i)| i)
        .collect();
    Some(Clip {
        fps: strip.fps as u32,
        frame: strip.frame(),
        frames: strip.frames(),
        keys,
        names,
        streams: vec![],
        reels,
    })
}
/// The waveforms and levels of a timeline, from those of its clips. Each is
/// only read once, whatever it is used for.
pub(super) fn sounds(home: &Path, path: &Path, stop: &AtomicBool, send: &dyn Fn(Loaded)) {
    let Some(strip) = Strip::open(path) else {
        return;
    };
    let names = strip.names();
    let mut waves = vec![vec![]; names.len()];
    let mut levels = vec![(0., 0.); names.len()];
    let mut frames = 0;
    for part in &strip.parts {
        frames += part.frames;
        let own = (!part.pending()).then(|| listened(home, part.file(), stop));
        if stop.load(Ordering::Relaxed) {
            return;
        }
        let own = own.flatten();
        let end = (frames as f64 / strip.fps as f64 * PEAKS as f64).round() as usize;
        for (i, name) in names.iter().enumerate() {
            let at = |k: &Kept| k.clip.names.iter().position(|n| n == name);
            let found = own.as_ref().and_then(|(k, w)| Some((k, w, at(k)?)));
            let start: usize = waves[i].len();
            if let Some((kept, all, at)) = found {
                waves[i].extend(all[at].iter().take(end.saturating_sub(start)));
                let much = part.frames as f32;
                levels[i].0 += kept.weights[at] * much;
                levels[i].1 += much;
            }
            waves[i].resize(end, 0);
        }
        // Show what is there while the rest is read.
        for (i, wave) in waves.iter().enumerate() {
            send(Loaded::Wave(i, wave.clone()));
        }
    }
    let usual = usual_weights(&names);
    let all = levels.iter().zip(usual);
    let all = all.map(|((sum, much), usual)| if *much > 0. { sum / much } else { usual });
    send(Loaded::Weights(all.collect()));
}

impl Studio {
    /// Put clips on the timeline of `first`, in the background.
    pub(super) fn append(
        &mut self,
        ctx: &Context,
        first: PathBuf,
        title: String,
        next: Vec<PathBuf>,
        editing: bool,
    ) {
        self.note = match next.len() {
            0 => "Opening the video…".into(),
            1 => "Adding the clip…".into(),
            n => format!("Adding {n} clips…"),
        };
        let (tx, done) = mpsc::channel();
        self.adding = Some(Adding {
            done,
            to: editing.then(|| first.clone()),
            title: title.clone(),
        });
        let home = self.own_home();
        let ctx = ctx.clone();
        self.adder.run(move || {
            let _ = tx.send(build(&home, &first, &title, &next));
            ctx.request_repaint();
        });
    }
    /// Where timelines are kept. Reviews without a home use another place.
    fn own_home(&self) -> PathBuf {
        if self.home.as_os_str().is_empty() {
            return std::env::temp_dir().join("vesper-review");
        }
        self.home.clone()
    }
    /// Take over clips that are ready for the timeline.
    pub(super) fn added(&mut self, ctx: &Context) {
        let Some(result) = self.adding.as_ref().map(|a| a.done.try_recv()) else {
            return;
        };
        let result = match result {
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => Err("These videos cannot be put together".into()),
            Ok(result) => result,
        };
        let adding = self.adding.take().unwrap();
        let added = match result {
            Ok(added) => added,
            Err(why) => {
                self.note = why;
                return;
            }
        };
        let count = added.spans.len();
        let here = self.project.as_ref().map(|p| &p.path);
        if here != adding.to.as_ref() {
            // Another clip was opened meanwhile.
            self.note = "The timeline is under Timelines".into();
            return;
        }
        if here.is_some() {
            self.grow(ctx, added);
        } else {
            let Some((clip, _)) = identity(&added.path) else {
                return;
            };
            let first = added.spans.first().map_or(added.clip.frames, |s| s[0]);
            let names = &added.clip.names;
            let mut edit = Edit::new(first, names);
            for [from, to] in &added.spans {
                match edit.clone().extended(*from, *to, names) {
                    Some(longer) => edit = longer,
                    None => break,
                }
            }
            let _ = library::store(&self.home.join(file_name(&clip)), &Saved { clip, edit });
            self.bookmarks.clear();
            self.open(added.path, adding.title);
        }
        self.note = match count {
            0 => return,
            1 => "Clip added at the end".into(),
            n => format!("{n} clips added at the end"),
        };
    }
    /// The open project goes on with a longer timeline. Undo still works.
    fn grow(&mut self, ctx: &Context, added: Added) {
        self.finish();
        let Some((id, bytes)) = identity(&added.path) else {
            return;
        };
        let Some(p) = &mut self.project else {
            return;
        };
        let names = added.clip.names.clone();
        for edit in p.undo.iter_mut().chain(&mut p.redo) {
            *edit = edit.clone().renamed(&names);
        }
        let old = p.edit.clone().renamed(&names);
        let mut edit = old.clone();
        for [from, to] in &added.spans {
            let Some(longer) = edit.clone().extended(*from, *to, &names) else {
                self.note = format!("A timeline holds {} pieces", edit::MOST_PIECES);
                break;
            };
            edit = longer;
        }
        if edit != old {
            p.undo.push(old);
            p.redo.clear();
        }
        if p.id != id {
            (p.key, p.id) = (id.clone(), id);
        }
        (p.path, p.bytes) = (added.path.clone(), bytes);
        p.weights = (usual_weights(&names), false);
        (p.clip, p.edit) = (added.clip, edit);
        let title = p.title.clone();
        self.heard = self.heard.min(names.len());
        self.know(&added.path);
        self.settle_files();
        self.chosen = Some((added.path, title));
        if !self.home.as_os_str().is_empty() {
            let _ = library::store(&self.home.join("last.json"), &self.chosen);
        }
        self.save();
        self.renew(ctx);
    }
    /// The files behind the timeline changed. Show it from them now.
    fn renew(&mut self, ctx: &Context) {
        let Some((path, _)) = &self.chosen else {
            return;
        };
        self.spare = None;
        self.sound = None;
        if let Some(movie) = &self.movie {
            // The old one stays until the new one shows the same picture.
            self.coming = movie.park().of(path.clone()).wake();
        } else if let Some(parked) = self.parked.take() {
            self.parked = Some(parked.of(path.clone()));
            return;
        }
        self.stop.store(true, Ordering::Relaxed);
        self.fetch(ctx);
    }
    /// Change over to the new player once it is ready.
    pub(super) fn turn_over(&mut self) {
        let Some(coming) = &mut self.coming else {
            return;
        };
        coming.advance(None);
        if coming.failed() {
            self.coming = None;
            self.note = library::UNPLAYABLE.into();
        } else if coming.resting().is_some()
            && let Some(movie) = &mut self.movie
        {
            let mut coming = self.coming.take().unwrap();
            coming.succeed(movie);
            *movie = coming;
            self.sound = None;
        }
    }
    /// Convert the clips from elsewhere, one after another.
    pub(super) fn convert(&mut self, ctx: &Context) {
        if let Some(now) = &self.converting {
            let (message, code) = now.job.report();
            let Some(code) = code else {
                self.progress = message;
                return;
            };
            let now = self.converting.take().unwrap();
            self.progress.clear();
            if code != 0 {
                self.unfit.push(now.target);
                self.note = match code {
                    3 => "Not enough free space to convert a clip".into(),
                    _ => "One of the clips cannot be converted".into(),
                };
            }
            self.stale = Some(now.line);
        }
        if self.stale.is_some() && self.adding.is_none() {
            let line = self.stale.take();
            if let Some(p) = self
                .project
                .as_ref()
                .filter(|p| Some(&p.path) == line.as_ref())
            {
                // Take the converted one instead of its picture.
                let (path, title) = (p.path.clone(), p.title.clone());
                let note = std::mem::take(&mut self.note);
                self.append(ctx, path, title, vec![], true);
                self.note = note;
            }
            return;
        }
        let Some(p) = self.project.as_ref().filter(|p| strip::is(&p.path)) else {
            return;
        };
        if p.clip.reels.iter().all(|r| r.path.is_file()) {
            return;
        }
        let Some(strip) = Strip::open(&p.path) else {
            return;
        };
        let next = (strip.parts.iter())
            .find(|p| p.pending() && p.ready.as_ref().is_some_and(|r| !self.unfit.contains(r)));
        let Some(part) = next else {
            return;
        };
        let target = part.ready.clone().unwrap();
        let name = part.path.file_name().unwrap_or_default().to_string_lossy();
        let wish = serde_json::json!({
            "first": part.path, "next": [], "target": target, "rate": strip.fps,
            "frame": strip.frame()
        });
        let job = join::Job::launch_for(
            "",
            ctx,
            "append",
            vec![],
            wish.to_string().into_bytes(),
            format!("Converting {}…", recorder::short(&name, 20)),
            |_| "",
        );
        self.converting = Some(Converting {
            job,
            line: p.path.clone(),
            target,
        });
    }
    /// Whether every clip is there to be exported. Says why not.
    pub(super) fn whole(&mut self) -> bool {
        let Some(p) = self.project.as_ref().filter(|p| strip::is(&p.path)) else {
            return true;
        };
        let Some(strip) = Strip::open(&p.path) else {
            self.note = "This timeline cannot be read".into();
            return false;
        };
        let whole = strip.holds(&p.edit.spans);
        if !whole {
            self.note = if strip.missing().is_empty() {
                "Wait until every clip is converted".into()
            } else {
                "A clip of this timeline is not where it was. Open it again to find it".into()
            };
        }
        whole
    }
    /// Read the index of a timeline before its player needs it. The window
    /// goes on meanwhile.
    pub(super) fn primed(&mut self, ctx: &Context) -> bool {
        let Some((path, _)) = self.chosen.clone().filter(|(p, _)| strip::is(p)) else {
            return true;
        };
        if let Some(rx) = &self.priming {
            if matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)) {
                return false;
            }
            self.priming = None;
            return true;
        }
        if strip::known(&path) {
            return true;
        }
        let (tx, rx) = mpsc::channel();
        self.priming = Some(rx);
        let ctx = ctx.clone();
        self.adder.run(move || {
            let _ = tx.send(strip::row(&path).is_some());
            ctx.request_repaint();
        });
        false
    }
    /// Whether the clips of the chosen timeline are all there.
    pub(super) fn look_for_clips(&mut self) {
        self.lost.clear();
        let Some((path, _)) = self.chosen.as_ref().filter(|(p, _)| strip::is(p)) else {
            return;
        };
        let Some(strip) = Strip::open(path) else {
            self.note = "This timeline cannot be read".into();
            return;
        };
        self.lost = strip.missing();
        if let Some(&first) = self.lost.first() {
            let name = strip.parts[first].path.file_name().unwrap_or_default();
            let name = recorder::short(&name.to_string_lossy(), 26);
            self.note = match self.lost.len() {
                1 => format!("{name} is not where it was"),
                n => format!("{name} and {} more are not where they were", n - 1),
            };
        }
    }
    /// Point the timeline at a clip that was moved, and at others beside it.
    pub(super) fn find_clip(&mut self, folder: bool) {
        let picked = if folder {
            player::folder(Some(self.owner))
        } else {
            player::pick(self.owner, 7)
        };
        if let Ok(Some(picked)) = picked {
            self.found_at(&picked);
        }
    }
    pub(super) fn found_at(&mut self, picked: &Path) {
        let Some((path, title)) = self.chosen.clone() else {
            return;
        };
        let Some(mut strip) = Strip::open(&path) else {
            return;
        };
        let beside = match picked.is_dir() {
            true => Some(picked),
            false => picked.parent(),
        };
        let mut found = 0;
        let (fps, frame) = (strip.fps, strip.frame());
        for (n, &i) in self.lost.iter().enumerate() {
            let part = &mut strip.parts[i];
            let moved = beside
                .zip(part.path.file_name())
                .map(|(d, name)| d.join(name));
            // The chosen file can have another name now.
            let named = (n == 0 && picked.is_file()).then(|| picked.to_path_buf());
            // Moving or copying keeps the size, so no other video passes.
            let size = part.clip.rsplit(':').nth(1);
            let same = |file: &PathBuf| {
                let bytes = file.metadata().map_or(0, |m| m.len()).to_string();
                size == Some(&*bytes)
                    && videos::about(file, fps, frame)
                        .is_ok_and(|a| a.frames == part.frames && a.names == part.names)
            };
            if let Some(file) = named
                .into_iter()
                .chain(moved)
                .find(|f| f.is_file() && same(f))
            {
                part.path = file;
                found += 1;
            }
        }
        if found == 0 {
            self.note = "That is not the clip this timeline had".into();
            return;
        }
        if let Err(e) = strip.store(&path) {
            self.note = why(e.into(), &path);
            return;
        }
        self.open(path, title);
    }
    /// The button and the menu with every timeline. True once one was chosen.
    pub(super) fn timelines(&mut self, ui: &mut Ui, r: Rect) -> bool {
        let id = ui.id().with("timelines");
        if button(ui, r, "Timelines", false) {
            self.lines = strip::all(&self.own_home().join("timelines"))
                .into_iter()
                .take(7)
                .map(|(path, s)| {
                    let seconds = s.frames() / s.fps;
                    let clips = match s.parts.len() {
                        1 => "1 clip".to_owned(),
                        n => format!("{n} clips"),
                    };
                    let about = format!("{clips}   {:02}:{:02}", seconds / 60, seconds % 60);
                    (path, recorder::short(&s.title, 24), about)
                })
                .collect();
            bloom::toggle(ui.ctx(), id, r);
        }
        let here = self.project.as_ref().map(|p| p.path.clone());
        let open = here.as_ref().is_some_and(|p| strip::is(p));
        let mut list: Vec<_> = (self.lines.iter())
            .map(|(path, title, about)| {
                bloom::Choice::new(title, about, Some(path) == here.as_ref())
            })
            .collect();
        list.push(bloom::Choice::new("New timeline", "choose clips", false));
        if open {
            list.push(bloom::Choice::new(
                "Remove this one",
                "its clips stay",
                false,
            ));
        }
        let Some(picked) = bloom::menu(ui, id, 380., &list) else {
            return false;
        };
        if let Some((path, title, _)) = self.lines.get(picked).cloned() {
            if Some(&path) != here.as_ref() {
                self.open(path, title);
            }
        } else if picked == self.lines.len() {
            self.leave();
            self.choose();
        } else if let Some(path) = here {
            let saved = self
                .home
                .join(file_name(&self.project.as_ref().unwrap().key));
            self.leave();
            if details::recycle(&path) {
                details::recycle(&saved);
                self.tidy();
                self.note = "The timeline is in the Recycle Bin. Its clips stay".into();
            } else {
                self.note = "This timeline could not be removed".into();
            }
        }
        true
    }
    /// Made up timelines, for review renders. The last one has lost a clip.
    pub fn pose_lines(&mut self, lost: bool) {
        let folder = self.own_home().join("timelines");
        if !self.lost.is_empty() || folder.join("3.strip").is_file() && !lost {
            return;
        }
        let part = |name: &str, frames| Part {
            path: folder.join(name),
            clip: format!("{name}:1:1"),
            frames,
            names: vec!["Game".into()],
            ready: None,
            poster: None,
        };
        let made = [
            ("Montage of the week", 5, 21_600),
            ("Two aces on Oregon", 2, 14_400),
            ("Overtime goals", 3, 18_000),
        ];
        for (i, (title, count, frames)) in made.into_iter().enumerate() {
            let strip = Strip {
                title: title.into(),
                fps: 120,
                upright: false,
                lines: 1080,
                parts: (0..count)
                    .map(|n| part(&format!("Vesper-1-{n}.mp4"), frames / count))
                    .collect(),
            };
            let _ = std::fs::create_dir_all(&folder);
            let _ = strip.store(&folder.join(format!("{}.strip", i + 1)));
        }
        if lost {
            self.leave();
            self.chosen = Some((folder.join("2.strip"), "Two aces on Oregon".into()));
            self.look_for_clips();
        }
    }
    /// Close the project, with nothing in its place.
    fn leave(&mut self) {
        self.close();
        self.parked = None;
        self.project = None;
        self.chosen = None;
        self.origin = None;
        self.note.clear();
    }
    /// Remove converted clips that no timeline uses any more.
    fn tidy(&mut self) {
        let home = self.own_home();
        self.adder.run(move || {
            let parts = strip::all(&home.join("timelines")).into_iter();
            let used: Vec<_> = parts
                .flat_map(|(_, s)| s.parts)
                .flat_map(|p| [p.ready, p.poster])
                .flatten()
                .collect();
            let made = std::fs::read_dir(home.join("converted"));
            for file in made.into_iter().flatten().flatten() {
                // A converted clip can have its light in a file beside it.
                let name = file.file_name().to_string_lossy().into_owned();
                let kept = |u: &PathBuf| {
                    let stem = u.file_stem().unwrap_or_default().to_string_lossy();
                    name.starts_with(stem.split('.').next().unwrap_or_default())
                };
                if !used.iter().any(kept) {
                    // A player can still have it open. Then it goes next time.
                    let _ = std::fs::remove_file(file.path());
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Private memory of this program in megabytes.
    fn memory() -> usize {
        use windows_sys::Win32::System::{
            ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
            Threading::GetCurrentProcess,
        };
        unsafe {
            let mut all: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
            let size = size_of_val(&all) as u32;
            GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut all).cast(), size);
            all.PrivateUsage >> 20
        }
    }
    /// Times and memory with clips from VESPER_TIMELINE_CLIPS, separated by
    /// semicolons. They are only read.
    #[test]
    #[ignore = "Windows desktop and real clips"]
    fn how_long_adding_takes() {
        let clips = std::env::var_os("VESPER_TIMELINE_CLIPS").unwrap();
        let clips: Vec<_> = std::env::split_paths(&clips).collect();
        let home = PathBuf::from(std::env::var_os("VESPER_TIMELINE_TEST").unwrap());
        let ctx = Context::default();
        let mut s = Studio {
            home,
            ..Studio::default()
        };
        let parts = |s: &Studio| {
            let p = s.project.as_ref();
            p.map_or(0, |p| p.clip.reels.len().max(1))
        };
        for (i, clip) in clips.iter().enumerate() {
            let start = Instant::now();
            if i == 0 {
                s.open(clip.clone(), "Clip".into());
            } else {
                s.gather(&ctx, vec![clip.clone()]);
            }
            let (mut slowest, mut shown, mut calm) = (0, None, 0);
            let settled = |s: &Studio| {
                s.converting.is_none()
                    && s.adding.is_none()
                    && s.stale.is_none()
                    && s.coming.is_none()
            };
            // Until everything of the last one has been given back, too.
            while shown.is_none() || calm < 1200 {
                calm = if settled(&s) { calm + 1 } else { 0 };
                let step = Instant::now();
                player::Player::pump();
                s.tick(&ctx, true);
                if let Some(movie) = &mut s.movie {
                    movie.advance(None);
                }
                s.warm();
                slowest = slowest.max(step.elapsed().as_millis());
                let there = s.movie.as_ref().is_some_and(|m| m.resting().is_some());
                if parts(&s) == i + 1 && there && s.coming.is_none() && shown.is_none() {
                    shown = Some(start.elapsed().as_millis());
                }
                assert!(start.elapsed().as_secs() < 100, "{}", s.note);
                std::thread::sleep(Duration::from_millis(2));
            }
            println!(
                "{}: on the timeline after {} ms, longest step {slowest} ms, {} MB",
                clip.file_name().unwrap().to_string_lossy(),
                shown.unwrap(),
                memory()
            );
        }
    }
    /// `lab/timeline_check.py` makes the clips: numbered pictures at 120 a
    /// second, 480 each. The third is from elsewhere.
    #[test]
    #[ignore = "Windows desktop and the clips of lab/timeline_check.py"]
    fn clips_are_added_and_play_in_place() {
        let folder = PathBuf::from(std::env::var_os("VESPER_TIMELINE_TEST").unwrap());
        let ctx = Context::default();
        let mut s = Studio {
            home: folder.join("home"),
            ..Studio::default()
        };
        fn step(s: &mut Studio, ctx: &Context) {
            player::Player::pump();
            s.tick(ctx, true);
            if let Some(movie) = &mut s.movie {
                movie.advance(None);
            }
            s.warm();
            std::thread::sleep(Duration::from_millis(2));
        }
        fn wait(s: &mut Studio, ctx: &Context, what: &str, done: impl Fn(&Studio) -> bool) -> f64 {
            let start = Instant::now();
            while !done(s) {
                step(s, ctx);
                assert!(start.elapsed().as_secs() < 60, "{what}: {}", s.note);
            }
            let took = start.elapsed().as_secs_f64();
            println!("{what}: {:.0} ms", took * 1000.);
            took
        }
        fn movie_about(s: &Studio) -> String {
            s.movie.as_ref().unwrap().about()
        }
        let frames = |s: &Studio| s.project.as_ref().map_or(0, |p| p.clip.frames);
        let rests = |s: &Studio| {
            s.coming.is_none() && s.movie.as_ref().is_some_and(|m| m.resting().is_some())
        };
        s.open(folder.join("one.mp4"), "One".into());
        wait(&mut s, &ctx, "opened", |s| frames(s) == 480 && rests(s));
        s.change(|e| {
            e.split(200);
        });
        // The levels are zero, so the check is not heard.
        s.change(|e| e.sounds.iter_mut().for_each(|t| t.level = 0));
        s.gather(&ctx, vec![folder.join("two.mp4")]);
        let near = wait(&mut s, &ctx, "added a Vesper clip", |s| {
            frames(s) == 960 && rests(s)
        });
        assert!(near < 2., "{near}");
        s.gather(&ctx, vec![folder.join("three.mov")]);
        wait(&mut s, &ctx, "added one from elsewhere", |s| {
            frames(s) == 1440 && rests(s)
        });
        let look = |s: &mut Studio, frame: i64| {
            s.movie.as_mut().unwrap().show_frame(frame);
            let start = Instant::now();
            while s.movie.as_ref().unwrap().resting() != Some(frame) {
                step(s, &ctx);
                assert!(start.elapsed().as_secs() < 10, "frame {frame}");
            }
            (
                s.movie.as_ref().unwrap().number(),
                start.elapsed().as_millis(),
            )
        };
        // Until it is converted, its first picture stands in.
        if s.converting.is_some() {
            assert_eq!(look(&mut s, 1300).0, 2000);
        }
        wait(&mut s, &ctx, "converted it", |s| {
            let Some(p) = &s.project else { return false };
            Strip::open(&p.path).unwrap().holds(&[[0, 1440]]) && s.converting.is_none() && rests(s)
        });
        let shown = |i: i64| match i / 480 {
            0 => i,
            1 => 1000 + i - 480,
            _ => 2000 + (i - 960) / 2,
        };
        let mut slowest = 0;
        for frame in [0, 479, 480, 481, 959, 960, 1439, 700, 1201, 3, 1000, 478] {
            let (number, took) = look(&mut s, frame);
            assert_eq!(number, shown(frame), "frame {frame}");
            slowest = slowest.max(took);
        }
        println!("slowest jump: {slowest} ms");
        wait(&mut s, &ctx, "waveforms", |s| {
            s.waves.len() == 2 && s.waves.iter().all(|w| w.len() == 2400)
        });
        // Play over both joins. Every picture is the right one, and the sound
        // stays with it.
        let play = |s: &mut Studio, from: i64, until: i64| {
            s.go(from);
            let start = Instant::now();
            while s.movie.as_ref().unwrap().resting().is_none() {
                step(s, &ctx);
                let movie = s.movie.as_ref().unwrap();
                assert!(start.elapsed().as_secs() < 5, "{}", movie.about());
            }
            s.toggle();
            let start = Instant::now();
            let (mut last, mut seen, mut gap, mut off) = (Instant::now(), -1, (0, 0), 0_f64);
            let mut all = vec![];
            loop {
                step(s, &ctx);
                let movie = s.movie.as_ref().unwrap();
                if movie.rolling() && movie.shown() != seen {
                    if seen >= 0 {
                        let stop = last.elapsed().as_millis();
                        gap = gap.max((stop, movie.shown()));
                        all.push(stop);
                    }
                    (seen, last) = (movie.shown(), Instant::now());
                    let number = movie.number();
                    assert!((number - shown(seen)).abs() <= 1, "{seen} shows {number}");
                }
                let error = s.sound.as_ref().map_or(0., |l| l.error());
                if start.elapsed().as_millis() > 700 {
                    off = off.max(error.abs());
                }
                if s.position() as i64 >= until {
                    break;
                }
                if std::env::var_os("VESPER_TIMELINE_TRACE").is_some() {
                    println!("{} {}", start.elapsed().as_millis(), movie_about(s));
                }
                assert!(
                    start.elapsed().as_secs() < 30,
                    "stuck at {seen}: {}",
                    movie_about(s)
                );
            }
            s.pause();
            all.sort_unstable();
            let usual = all[all.len() / 2];
            println!(
                "played {from} to {until}: {} pictures, one every {usual} ms, longest stop {} ms \
                 before {}, sound off by {:.1} ms",
                all.len() + 1,
                gap.0,
                gap.1,
                off * 1000.
            );
            assert!(gap.0 < 120 && off < 0.03 && !s.plain);
        };
        play(&mut s, 20, 440);
        play(&mut s, 300, 1300);
        // Pieces in another order jump between the files.
        println!("moving pieces");
        s.change(|e| e.set_spans(vec![[1000, 1300], [100, 300], [600, 800]]));
        println!("moved");
        play(&mut s, 60, 640);
        // Undo leads all the way back to the first clip alone.
        while s.project.as_ref().is_some_and(|p| !p.undo.is_empty()) {
            s.step_back(false);
        }
        assert_eq!(s.project.as_ref().unwrap().edit.spans, [[0, 480]]);
        s.step_back(true);
        s.step_back(true);
        s.step_back(true);
        assert_eq!(s.project.as_ref().unwrap().edit.len(), 960);
        // Everything is there again after a restart.
        s.close();
        let mut s = Studio::load(folder.join("home"));
        let (path, title) = s.chosen.clone().unwrap();
        assert!(strip::is(&path) && title == "One");
        s.open(path, title);
        wait(&mut s, &ctx, "opened again", |s| {
            frames(s) == 1440 && rests(s)
        });
        assert_eq!(s.project.as_ref().unwrap().edit.len(), 960);
        // A clip was moved. Another video in its place is not taken for it.
        let (path, title) = s.chosen.clone().unwrap();
        s.leave();
        let away = folder.join("away");
        std::fs::create_dir_all(&away).unwrap();
        std::fs::rename(folder.join("two.mp4"), away.join("other name.mp4")).unwrap();
        s.open(path.clone(), title);
        assert_eq!(s.lost, [1]);
        assert!(s.note.contains("two.mp4"), "{}", s.note);
        step(&mut s, &ctx);
        assert!(s.movie.is_none() && s.project.is_none());
        s.found_at(&folder.join("three.mov"));
        assert_eq!(s.lost, [1]);
        s.found_at(&away.join("other name.mp4"));
        assert!(s.lost.is_empty(), "{}", s.note);
        wait(&mut s, &ctx, "found it", |s| frames(s) == 1440 && rests(s));
        assert_eq!(look(&mut s, 600).0, 1120);
        // The original of a converted clip can go. An unused one is no loss.
        std::fs::remove_file(folder.join("three.mov")).unwrap();
        s.look_for_clips();
        assert!(s.lost.is_empty() && s.whole());
        let strip = Strip::open(&path).unwrap();
        s.leave();
        let ready = strip.parts[2].ready.clone().unwrap();
        s.tidy();
        std::thread::sleep(Duration::from_millis(300));
        assert!(ready.is_file(), "still used");
        std::fs::remove_file(&path).unwrap();
        for _ in 0..40 {
            step(&mut s, &ctx);
        }
        s.tidy();
        std::thread::sleep(Duration::from_millis(500));
        assert!(!ready.is_file(), "no timeline uses it any more");
    }
}
