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

fn part(path: &Path, fps: i64, home: &Path) -> Result<Part, String> {
    let about = videos::about(path, fps).map_err(|e| why(e, path))?;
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
        let name = file_name(&format!("{}:{fps}", part.clip));
        let place = home.join("converted").join(name);
        let (ready, poster) = (
            place.with_extension("mp4"),
            place.with_extension("first.mp4"),
        );
        let made = place.parent().unwrap();
        std::fs::create_dir_all(made).map_err(|e| why(e.into(), path))?;
        if !ready.is_file() && !poster.is_file() {
            videos::poster(path, fps, &poster).map_err(|e| why(e, path))?;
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
        let strip = Strip {
            title: title.into(),
            fps,
            parts: vec![part(first, fps, home)?],
        };
        (home.join("timelines").join(format!("{now}.strip")), strip)
    };
    let mut spans = vec![];
    for file in next {
        let from = strip.frames();
        strip.parts.push(part(file, strip.fps, home)?);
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
            0 => String::new(),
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
            } else if self.project.as_ref().is_some_and(|p| p.path == now.line)
                && let Some(clip) = read(&now.line)
                && let Some(p) = &mut self.project
            {
                p.clip = clip;
                self.renew(ctx);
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
            "first": part.path, "next": [], "target": target, "rate": strip.fps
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
        let whole = Strip::open(&p.path).is_some_and(|s| s.whole());
        if !whole {
            self.note = "Wait until every clip is converted".into();
        }
        whole
    }
}
