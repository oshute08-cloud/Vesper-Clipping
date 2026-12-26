//! Save an edit to its own clip. The new video takes the place and the name of
//! the clip. The recording itself is never touched: it moves to a folder of
//! its own, where Studio finds it to go on editing or to bring it back.
use super::*;
use crate::work;
use std::io;

/// Beside the clips. Library does not list what is in it.
const ORIGINALS: &str = "Originals";

/// What the export queue has to know, so it also works after a restart.
#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Save {
    /// The clip in Library that gets the changes.
    pub target: PathBuf,
    pub edit: Edit,
}
/// A swap of files that runs in the background.
pub(super) struct Swap {
    done: Receiver<Result<PathBuf, &'static str>>,
    target: PathBuf,
    /// The clip's name, size and time before, for its title and star.
    was: String,
    /// Bring the original back, instead of changing the clip.
    back: bool,
}
/// Where the video of an order waits until it can take its place.
pub fn waiting(folder: &Path, name: &str) -> PathBuf {
    folder.join(format!("{name}.saved"))
}
/// Move a clip to the Recycle Bin, and its recording along with it if there
/// is one.
pub fn discard(clip: &Path) -> bool {
    let home = library::settings().join("studio");
    let origin = origin::kept(&home, clip).filter(|o| is_original(&o.source));
    let gone = details::recycle(clip);
    if let Some(origin) = origin.filter(|_| gone) {
        details::recycle(&origin.source);
        origin::forget(&home, clip);
    }
    gone
}
fn is_original(path: &Path) -> bool {
    path.parent()
        .and_then(Path::file_name)
        .is_some_and(|n| n == ORIGINALS)
}
/// A free place for a recording that makes room.
fn retreat(clip: &Path) -> io::Result<PathBuf> {
    let folder = clip.parent().ok_or(io::ErrorKind::NotFound)?;
    let folder = folder.join(ORIGINALS);
    std::fs::create_dir_all(&folder)?;
    let stem = clip
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    // Another name, because what was pressed and filmed is kept by name.
    (1..1000)
        .map(|n| match n {
            1 => format!("{stem} original.mp4"),
            n => format!("{stem} original {n}.mp4"),
        })
        .map(|name| folder.join(name))
        .find(|p| !p.exists())
        .ok_or(io::ErrorKind::AlreadyExists.into())
}
/// Forget what was pressed and filmed. It is part of the picture now.
fn forget(notes: &Path, clip: &Path) {
    let kinds = [webcam::Kind::Webcam, webcam::Kind::Light];
    let files = kinds.into_iter().map(|k| webcam::file(notes, k, clip));
    for file in files.chain([inputs::file(notes, clip)]).flatten() {
        let _ = std::fs::remove_file(file);
    }
}
/// Put a finished video in the place of the clip. Gives the recording that it
/// was made from. When anything fails the clip is as it was.
fn place(order: &export::Order, made: &Path, notes: &Path) -> io::Result<PathBuf> {
    let target = &order
        .save
        .as_ref()
        .ok_or(io::ErrorKind::InvalidInput)?
        .target;
    let time = |frame: i64| frame as f64 / f64::from(order.fps);
    let whole = [0., time(order.frames)];
    let original = if order.source == *target {
        let original = retreat(target)?;
        work::carry_inputs(notes, &original, &[(target.clone(), whole)]);
        if let Err(e) = work::publish(target, &original) {
            forget(notes, &original);
            return Err(e);
        }
        if let Err(e) = work::publish(made, target) {
            let _ = work::publish(&original, target);
            forget(notes, &original);
            return Err(e);
        }
        original
    } else {
        // An earlier result. The recording and the edit can make it again.
        if target.exists() && !details::recycle(target) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        work::publish(made, target)?;
        order.source.clone()
    };
    if order.look.is_some() {
        forget(notes, target);
    } else {
        let spans = (order.spans.iter())
            .map(|s| (original.clone(), s.map(time)))
            .collect::<Vec<_>>();
        work::carry_inputs(notes, target, &spans);
    }
    Ok(original)
}
/// Put the recording back in the place of the clip.
fn restore(original: &Path, target: &Path, seconds: f64, notes: &Path) -> io::Result<PathBuf> {
    if target.exists() && !details::recycle(target) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    work::publish(original, target)?;
    forget(notes, target);
    work::carry_inputs(notes, target, &[(original.into(), [0., seconds])]);
    forget(notes, original);
    Ok(target.into())
}

impl Studio {
    /// The clip that this edit can be saved to. A timeline of several clips
    /// has none.
    pub(super) fn saves_to(&self) -> Option<&Path> {
        let p = self.project.as_ref()?;
        let gif = p.edit.share && p.edit.look.gif;
        let opened = self.opened.as_deref()?;
        (!gif && !strip::is(&p.path) && !strip::is(opened) && opened.is_file()).then_some(opened)
    }
    /// The recording behind this clip was put aside earlier.
    pub(super) fn has_original(&self) -> bool {
        let p = self.project.as_ref();
        p.is_some_and(|p| is_original(&p.path)) && self.swap.is_none()
    }
    /// Whether there is anything to save.
    pub(super) fn changed(&self) -> bool {
        self.project.as_ref().is_some_and(|p| {
            let plain = Edit::new(p.clip.frames, &p.clip.names);
            p.edit.share || p.edit.spans != plain.spans || !p.edit.untouched()
        })
    }
    /// Go on with the exports, and with clips that get their changes.
    pub fn exports(&mut self, ctx: &Context, lib: &mut library::Library) {
        let gaming = self.queue.waits() && lib.details.game_open().is_some();
        self.queue.tick(ctx, gaming);
        if self.swap.is_none() {
            if let Some(save) = self.queue.finished.as_ref().and_then(|o| o.save.as_ref()) {
                lib.release(&save.target);
            }
            self.settle(ctx);
        }
        if let Some((path, was, now)) = self.swapped() {
            lib.replaced(&path, &was, &now, ctx);
        }
    }
    /// A finished video is ready to take the place of its clip.
    fn settle(&mut self, ctx: &Context) {
        let Some(order) = self.queue.finished.take() else {
            return;
        };
        let Some(save) = &order.save else {
            return;
        };
        let Some(made) = work::name_of(&order).map(|n| waiting(&order.folder, &n)) else {
            return;
        };
        // Nothing here may hold the files that change places.
        self.close();
        let was = identity(&save.target).map_or(String::new(), |(id, _)| id);
        let (tx, done) = mpsc::channel();
        self.swap = Some(Swap {
            done,
            target: save.target.clone(),
            was,
            back: false,
        });
        let (home, ctx) = (self.home.clone(), ctx.clone());
        std::thread::spawn(move || {
            let save = order.save.as_ref().unwrap();
            let result = place(&order, &made, &details::notes_file());
            if let Ok(source) = &result
                && let (Some((clip, _)), Some((own, _))) =
                    (identity(source), identity(&save.target))
            {
                let video = save.target.file_name().unwrap_or_default();
                let origin = origin::Origin {
                    video: video.to_string_lossy().into(),
                    source: source.clone(),
                    clip,
                    edit: save.edit.clone(),
                    own,
                };
                origin::remember(&home, &origin);
            }
            let _ = tx
                .send(result.map_err(|_| "The clip is in use. Close other players and try again"));
            ctx.request_repaint();
        });
    }
    /// Bring the untouched recording back into Library.
    pub(super) fn restore(&mut self, ctx: &Context) {
        let (Some(p), Some(target)) = (&self.project, self.opened.clone()) else {
            return;
        };
        let (original, seconds) = (p.path.clone(), p.clip.frames as f64 / f64::from(p.clip.fps));
        self.close();
        let was = identity(&target).map_or(String::new(), |(id, _)| id);
        let (tx, done) = mpsc::channel();
        self.swap = Some(Swap {
            done,
            target: target.clone(),
            was,
            back: true,
        });
        let (home, ctx) = (self.home.clone(), ctx.clone());
        std::thread::spawn(move || {
            let result = restore(&original, &target, seconds, &details::notes_file());
            if result.is_ok() {
                origin::forget(&home, &target);
            }
            let _ = tx
                .send(result.map_err(|_| "The clip is in use. Close other players and try again"));
            ctx.request_repaint();
        });
    }
    /// Go on once the files have changed places. Gives the clip with its
    /// earlier and its new name, size and time.
    fn swapped(&mut self) -> Option<(PathBuf, String, String)> {
        let result = match self.swap.as_ref()?.done.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(_) => Err("The clip could not be saved"),
            Ok(result) => result,
        };
        let swap = self.swap.take()?;
        let source = match result {
            Ok(source) => source,
            Err(why) => {
                self.queue.say(why);
                return None;
            }
        };
        let (now, _) = identity(&swap.target)?;
        // The page may show another clip by now.
        if self.opened.as_ref() == Some(&swap.target) {
            let title = (self.chosen.as_ref()).map_or(String::new(), |(_, t)| t.clone());
            if swap.back {
                self.open(swap.target.clone(), title);
                self.note = "The original clip is back".into();
            } else if let Some(p) = &mut self.project
                && let Some((id, bytes)) = identity(&source)
            {
                // The edit goes on, from the recording in its new place.
                let video = swap.target.file_name().unwrap_or_default();
                p.key = origin::key(&video.to_string_lossy());
                (p.path, p.id, p.bytes) = (source.clone(), id, bytes);
                self.chosen = Some((source.clone(), title));
                self.parked = self.parked.take().map(|parked| parked.of(source.clone()));
                self.know(&source);
                self.settle_files();
                self.save();
            }
        }
        Some((swap.target, swap.was, now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn order(source: &Path, target: &Path) -> export::Order {
        export::Order {
            title: "Clip".into(),
            source: source.into(),
            folder: target.parent().unwrap().into(),
            bytes: 8,
            fps: 60,
            frames: 600,
            spans: vec![[60, 300]],
            sounds: vec![],
            parts: vec![],
            copy: false,
            look: None,
            game: String::new(),
            tell: None,
            later: false,
            save: Some(Save {
                target: target.into(),
                edit: Edit::new(600, &[]),
            }),
        }
    }
    #[test]
    fn the_recording_survives_every_save() {
        let dir = std::env::temp_dir().join(format!("vesper-save-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let notes = dir.join("notes").join("clip-notes.jsonl");
        let (clip, made) = (dir.join("Vesper-1-1.mp4"), dir.join("new.saved"));
        let read = |p: &Path| std::fs::read_to_string(p).unwrap();
        std::fs::write(&clip, "original").unwrap();
        std::fs::write(&made, "first edit").unwrap();
        let original = place(&order(&clip, &clip), &made, &notes).unwrap();
        assert_eq!(
            (read(&clip), read(&original)),
            ("first edit".into(), "original".into())
        );
        assert!(is_original(&original) && !made.exists());
        // Changed once more, from the same recording.
        std::fs::write(&made, "second edit").unwrap();
        assert_eq!(
            place(&order(&original, &clip), &made, &notes).unwrap(),
            original
        );
        assert_eq!(
            (read(&clip), read(&original)),
            ("second edit".into(), "original".into())
        );
        // Without a new video nothing moves.
        let other = dir.join("Vesper-2-1.mp4");
        std::fs::write(&other, "other").unwrap();
        assert!(place(&order(&other, &other), &made, &notes).is_err());
        assert_eq!(read(&other), "other");
        assert_eq!(restore(&original, &clip, 10., &notes).unwrap(), clip);
        assert_eq!(read(&clip), "original");
        assert!(!original.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
    /// From the button to the clip in Library and back, with the real exporter.
    #[test]
    #[ignore = "Run by lab/save_check.py, which makes the clip"]
    fn changes_are_saved_and_taken_back() {
        let folder = PathBuf::from(std::env::var_os("VESPER_SAVE_TEST").unwrap());
        let clip = folder.join("Vesper-1798000000000000000-1.mp4");
        let ctx = Context::default();
        let mut lib = library::Library::load();
        let mut s = Studio::load(folder.join("home"));
        let frames = |p: &Path| work::mp4::read(p).unwrap()[0].packets.len();
        let tracks = |p: &Path| work::mp4::read(p).unwrap().len();
        let mut until = |s: &mut Studio, what: &str, ready: &dyn Fn(&Studio) -> bool| {
            let start = std::time::Instant::now();
            while !ready(s) {
                assert!(
                    start.elapsed().as_secs() < 40,
                    "{what}: {} {}",
                    s.note,
                    s.queue.status()
                );
                s.tick(&ctx, true);
                s.exports(&ctx, &mut lib);
                std::thread::sleep(Duration::from_millis(5));
            }
            println!("{what}: {} ms", start.elapsed().as_millis());
        };
        let loaded = |s: &Studio| s.project.is_some() && s.movie.is_some();
        let idle = |s: &Studio| !s.queue.busy() && s.queue.finished.is_none() && s.swap.is_none();
        s.open(clip.clone(), "One".into());
        until(&mut s, "opened", &loaded);
        assert_eq!((frames(&clip), tracks(&clip), s.changed()), (480, 4, false));
        assert_eq!(s.saves_to(), Some(&*clip));
        s.change(|e| e.set_spans(vec![[37, 277]]));
        s.export(&folder, true, false);
        until(&mut s, "saved", &idle);
        let original = s.project.as_ref().unwrap().path.clone();
        assert!(is_original(&original) && s.has_original());
        assert_eq!(
            (frames(&clip), tracks(&clip), frames(&original)),
            (240, 4, 480)
        );
        // The same edit goes on, and is saved again from the recording.
        until(&mut s, "went on", &loaded);
        assert_eq!(s.project.as_ref().unwrap().edit.spans, [[37, 277]]);
        s.change(|e| e.set_spans(vec![[37, 97]]));
        s.export(&folder, true, false);
        until(&mut s, "saved again", &idle);
        assert_eq!((frames(&clip), frames(&original)), (60, 480));
        assert_eq!(s.project.as_ref().unwrap().path, original);
        // Opened from Library later, everything can still be changed.
        s.close();
        let mut s = Studio::load(folder.join("home"));
        s.open(clip.clone(), "One".into());
        until(&mut s, "opened again", &loaded);
        let p = s.project.as_ref().unwrap();
        assert_eq!((p.edit.spans.clone(), p.clip.frames), (vec![[37, 97]], 480));
        // With a look it becomes a finished video, still under its own name.
        s.change(|e| {
            e.share = true;
            e.look.shape = "tall".into();
        });
        s.export(&folder, true, false);
        until(&mut s, "saved with a look", &idle);
        let made = &work::mp4::read(&clip).unwrap()[0];
        assert_eq!(
            (made.width, made.height, frames(&original)),
            (1080, 1920, 480)
        );
        s.restore(&ctx);
        until(&mut s, "taken back", &|s| idle(s) && loaded(s));
        assert_eq!((frames(&clip), tracks(&clip)), (480, 4));
        assert!(!original.exists() && !s.has_original());
        assert_eq!(s.project.as_ref().unwrap().path, clip);
        // Nothing is left over beside the clip.
        let left: Vec<_> = (std::fs::read_dir(&folder).unwrap().flatten())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".saved") || n.starts_with('.') || n.starts_with("Edit-"))
            .collect();
        assert!(left.is_empty(), "{left:?}");
    }
}
