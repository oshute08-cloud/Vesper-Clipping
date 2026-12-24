//! Edit one recorded clip. The project holds decisions, never media, and the
//! recording is only read. Leaving the page releases the decoder and waveforms.
use super::*;
use edit::{Edit, Sound};
use player::{InLayer, Scrub, icon_button};
use std::{
    io::Read,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
};

/// Waveform peaks per second, and the sample rate they are taken from.
const PEAKS: usize = 200;
const COARSE: usize = 8000;
const LANE: f32 = 44.;
/// The timeline never zooms in further than this many frames.
const CLOSEST: f64 = 60.;

/// What an edit needs to know about its recording.
struct Clip {
    fps: u32,
    frames: i64,
    keys: Vec<i64>,
    names: Vec<String>,
    /// The audio streams of the separate tracks.
    streams: Vec<listen::Source>,
}
enum Loaded {
    Clip(Option<Clip>),
    Wave(usize, Vec<u8>),
    Weights(Vec<f32>),
}
struct Project {
    path: PathBuf,
    title: String,
    /// Name, size and time of the recording, like Library favourites.
    id: String,
    bytes: u64,
    clip: Clip,
    edit: Edit,
    /// Level of each track in the recorded Mix, and whether it was measured.
    weights: (Vec<f32>, bool),
    undo: Vec<Edit>,
    redo: Vec<Edit>,
}
#[derive(serde::Serialize, serde::Deserialize)]
struct Saved {
    clip: String,
    edit: Edit,
}
/// A piece edge being dragged: piece, end, first pointer place and frame.
struct Grip {
    piece: usize,
    end: bool,
    x: f32,
    from: i64,
}
/// A fade handle being dragged: piece, track, end, first pointer place and
/// fade length.
struct Pull {
    piece: usize,
    track: usize,
    end: bool,
    x: f32,
    from: i64,
}
/// Progress of a review run.
#[derive(Default)]
pub struct Trial {
    stage: usize,
    since: Option<Instant>,
    /// Most removed frames played after a cut, and the frame it stopped on.
    over: i64,
    end: i64,
}
#[derive(Default)]
pub struct Studio {
    /// Where edits are saved. Empty in tests, which never write.
    home: PathBuf,
    /// The clip on the page, or about to be.
    chosen: Option<(PathBuf, String)>,
    project: Option<Project>,
    pub movie: Option<player::Player>,
    parked: Option<player::Parked>,
    waves: Vec<Vec<u8>>,
    loading: Option<Receiver<Loaded>>,
    /// Stops the loader when its results are no longer wanted.
    stop: Arc<AtomicBool>,
    worker: worker::Worker,
    /// First visible edit frame and the number shown. Zero shows everything.
    view: (f64, f64),
    scrub: Option<Scrub>,
    grip: Option<Grip>,
    pull: Option<Pull>,
    /// Plays the edit's own levels and fades. The player itself stays silent.
    sound: Option<listen::Listener>,
    speaker: worker::Worker,
    /// The tracks cannot be mixed, so the player's own sound is used.
    plain: bool,
    /// Checks run without sound.
    quiet: bool,
    /// Zero hears the Mix, others one separate track.
    heard: usize,
    /// The edit before a drag, which becomes one undo step.
    before: Option<Edit>,
    note: String,
    pub queue: export::Queue,
}

fn tool(name: &str) -> Command {
    let mut command = Command::new(recorder::root().join(".tools").join(name));
    command
        .args(["-v", "error", "-protocol_whitelist", "file", "-f", "mov"])
        .creation_flags(0x0800_0000)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    command
}
/// Read the layout of a Vesper recording. Other files return None.
fn inspect(path: &Path) -> Option<Clip> {
    let read = |select: &str, entries: &str, format: &str| {
        let mut probe = tool("ffprobe.exe");
        if !select.is_empty() {
            probe.args(["-select_streams", select]);
        }
        probe
            .args(["-show_entries", entries, "-of", format])
            .arg(path);
        let output = probe.output().ok()?;
        output.status.success().then_some(output.stdout)
    };
    let data = read(
        "",
        "stream=codec_type,codec_name,width,height,has_b_frames,avg_frame_rate,initial_padding:stream_tags=handler_name",
        "json",
    )?;
    let data: serde_json::Value = serde_json::from_slice(&data).ok()?;
    let (video, audio) = data["streams"].as_array()?.split_first()?;
    let fps = video["avg_frame_rate"]
        .as_str()?
        .strip_suffix("/1")?
        .parse()
        .ok()?;
    if video["codec_name"] != "h264"
        || video["width"] != 1920
        || video["height"] != 1080
        || video["has_b_frames"] != 0
        || ![30, 60, 120, 144, 240].contains(&fps)
    {
        return None;
    }
    let mut names = vec![];
    let mut streams = vec![];
    for (i, stream) in audio.iter().enumerate() {
        let name = stream["tags"]["handler_name"].as_str()?;
        if stream["codec_type"] != "audio" || !(TRACKS.contains(&name) || (i == 0 && name == "Mix"))
        {
            return None;
        }
        if name != "Mix" {
            names.push(name.to_owned());
            streams.push(listen::Source {
                stream: i as u32,
                padding: stream["initial_padding"].as_u64().unwrap_or(0) as u32,
            });
        }
    }
    let packets = read("v:0", "packet=flags", "csv=p=0")?;
    let mut frames = 0;
    let mut keys = vec![];
    for line in packets.split(|b| *b == b'\n').filter(|l| l.len() > 1) {
        if line[0] == b'K' {
            keys.push(frames);
        }
        frames += 1;
    }
    (frames > 0 && keys.first() == Some(&0)).then_some(Clip {
        fps,
        frames,
        keys,
        names,
        streams,
    })
}
/// The loudest sample in each short window, from 0 to 255.
fn waveform(path: &Path, stream: u32, stop: &AtomicBool) -> Option<Vec<u8>> {
    let mut child = tool("ffmpeg.exe")
        .args(["-nostdin", "-i"])
        .arg(path)
        .args(["-map", &format!("0:a:{stream}"), "-ac", "1", "-ar"])
        .args([&COARSE.to_string(), "-f", "s16le", "pipe:1"])
        .stdout(Stdio::piped())
        .spawn()
        .ok()?;
    let mut pipe = child.stdout.take()?;
    let window = COARSE / PEAKS * 2;
    let mut peaks = vec![];
    let mut block = vec![0; window * 400];
    let mut held = 0;
    loop {
        if stop.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        let n = pipe.read(&mut block[held..]).ok()?;
        held += n;
        let whole = if n == 0 { held } else { held - held % window };
        peaks.extend(block[..whole].chunks(window).map(|w| {
            let loudest = w
                .as_chunks()
                .0
                .iter()
                .map(|s| i16::from_le_bytes(*s).unsigned_abs())
                .max();
            (loudest.unwrap_or(0) >> 7).min(255) as u8
        }));
        block.copy_within(whole..held, 0);
        held -= whole;
        if n == 0 {
            break;
        }
    }
    child.wait().ok()?.success().then_some(peaks)
}
/// The levels an export uses to make the Mix again, until they are measured.
fn usual_weights(names: &[String]) -> Vec<f32> {
    let game = names.iter().any(|n| n == "Game");
    names
        .iter()
        .map(|n| if game && n == "Discord" { 0.5 } else { 1. })
        .collect()
}
/// Ask the exporter how loud each track is in the recorded Mix.
fn weights(path: &Path, names: &[String], stop: &AtomicBool) -> Option<Vec<f32>> {
    use windows_sys::Win32::System::Threading::{BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW};
    let python = PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
        .join(r"Python\pythoncore-3.12-64\python.exe");
    let mut child = Command::new(python)
        .creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS)
        .current_dir(recorder::root())
        .args(["-B", "lab/export_edit.py", "--weights"])
        .arg(path)
        .args(names)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let status = loop {
        if stop.load(Ordering::Relaxed) {
            // The worker ends itself and FFmpeg once its input closes.
            drop(child.stdin.take());
        }
        if let Some(status) = child.try_wait().ok()? {
            break status;
        }
        std::thread::sleep(Duration::from_millis(40));
    };
    let mut out = vec![];
    child.stdout.take()?.read_to_end(&mut out).ok()?;
    let found: Vec<f32> = serde_json::from_slice(&out).ok()?;
    (status.success() && found.len() == names.len()).then_some(found)
}
fn identity(path: &Path) -> Option<(String, u64)> {
    let data = path.metadata().ok()?;
    let time = data.modified().ok()?;
    let time = time.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
    let name = path.file_name()?.to_string_lossy();
    Some((format!("{name}:{}:{time}", data.len()), data.len()))
}
/// A stable file name for an edit (64-bit FNV-1a).
fn file_name(id: &str) -> String {
    let hash = id.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("{hash:016x}.json")
}
fn time(frames: f64, fps: f64) -> String {
    let hundredths = (frames.max(0.) / fps * 100. + 1e-6) as i64;
    format!(
        "{:02}:{:02}.{:02}",
        hundredths / 6000,
        hundredths / 100 % 60,
        hundredths % 100
    )
}

impl Studio {
    pub fn load(home: PathBuf) -> Self {
        let chosen = library::read::<(PathBuf, String)>(&home.join("last.json"))
            .filter(|(path, _)| path.is_file());
        Self {
            queue: export::Queue::load(home.join("exports.json")),
            chosen,
            home,
            ..Self::default()
        }
    }
    pub fn open(&mut self, path: PathBuf, title: String) {
        self.close();
        self.project = None;
        self.parked = None;
        self.view = (0., 0.);
        self.heard = 0;
        self.note.clear();
        self.chosen = Some((path, title));
        if !self.home.as_os_str().is_empty() {
            // Only a shortcut back to this clip, so a failure is harmless.
            let _ = library::store(&self.home.join("last.json"), &self.chosen);
        }
        self.parked = self
            .chosen
            .as_ref()
            .map(|(path, _)| player::Parked::fresh(path.clone()));
    }
    /// Release the decoder and waveforms. The edit and playhead stay.
    pub fn close(&mut self) {
        self.finish();
        self.scrub = None;
        self.sound = None;
        if std::mem::take(&mut self.plain)
            && let Some(movie) = &mut self.movie
        {
            // Try the mixer again next time.
            movie.silence();
        }
        if let Some(movie) = self.movie.take() {
            self.parked = Some(movie.park());
        }
        self.stop.store(true, Ordering::Relaxed);
        self.loading = None;
        self.waves = vec![];
    }
    /// Reopen the clip when the page is visible again.
    fn wake(&mut self, ctx: &Context) {
        if let Some(parked) = self.parked.take() {
            self.movie = parked.wake();
            if self.movie.is_none() {
                self.note = library::UNPLAYABLE.into();
                return;
            }
            self.fetch(ctx);
        }
    }
    fn fetch(&mut self, ctx: &Context) {
        let Some((path, _)) = self.chosen.clone() else {
            return;
        };
        let known = self.project.as_ref().map(|p| {
            let names = if p.weights.1 {
                vec![]
            } else {
                p.clip.names.clone()
            };
            (p.clip.streams.clone(), names)
        });
        let (tx, rx) = mpsc::channel();
        self.loading = Some(rx);
        self.stop = Arc::default();
        let stop = self.stop.clone();
        let ctx = ctx.clone();
        self.worker.run(move || {
            let (streams, names) = known.unwrap_or_else(|| {
                let clip = inspect(&path);
                let found = clip
                    .as_ref()
                    .map_or_else(Default::default, |c| (c.streams.clone(), c.names.clone()));
                let _ = tx.send(Loaded::Clip(clip));
                ctx.request_repaint();
                found
            });
            for (i, source) in streams.into_iter().enumerate() {
                let Some(wave) = waveform(&path, source.stream, &stop) else {
                    return;
                };
                let _ = tx.send(Loaded::Wave(i, wave));
                ctx.request_repaint();
            }
            // A single track has no Mix.
            if names.len() > 1
                && let Some(found) = weights(&path, &names, &stop)
            {
                let _ = tx.send(Loaded::Weights(found));
                ctx.request_repaint();
            }
        });
    }
    fn receive(&mut self) {
        while let Some(message) = self.loading.as_ref().and_then(|rx| rx.try_recv().ok()) {
            match message {
                Loaded::Wave(i, wave) => {
                    self.waves.resize(self.waves.len().max(i + 1), vec![]);
                    self.waves[i] = wave;
                }
                Loaded::Weights(found) => {
                    if let Some(p) = &mut self.project {
                        p.weights = (found, true);
                    }
                }
                Loaded::Clip(None) => {
                    self.note = "Studio opens unchanged Vesper recordings for now.".into();
                }
                Loaded::Clip(Some(clip)) => self.begin(clip),
            }
        }
    }
    fn begin(&mut self, clip: Clip) {
        let Some((path, title)) = self.chosen.clone() else {
            return;
        };
        let Some((id, bytes)) = identity(&path) else {
            self.note = library::UNPLAYABLE.into();
            return;
        };
        let edit = library::read::<Saved>(&self.home.join(file_name(&id)))
            .filter(|s| s.clip == id && s.edit.fits(clip.frames, &clip.names))
            .map_or_else(
                || Edit::new(clip.frames, &clip.names),
                |s| s.edit.upgraded(),
            );
        if let Some(movie) = &mut self.movie {
            movie.show_frame(edit.spans[0][0]);
        }
        self.project = Some(Project {
            path,
            title,
            id,
            bytes,
            weights: (usual_weights(&clip.names), false),
            clip,
            edit,
            undo: vec![],
            redo: vec![],
        });
    }
    /// Keep the sound on the edit's levels and on the picture's clock.
    fn listen(&mut self) {
        let (Some(p), Some(movie)) = (&self.project, &mut self.movie) else {
            return;
        };
        if self.plain || self.quiet || p.clip.names.is_empty() {
            return;
        }
        if self.sound.is_none() {
            movie.silence();
            self.sound = listen::Listener::start(&p.path, &p.clip.streams, &mut self.speaker);
        }
        match &mut self.sound {
            Some(sound) if !sound.failed() => {
                sound.plan(&p.edit, p.clip.fps, p.edit.gains(&p.weights.0, self.heard));
                sound.follow(movie.clock(), movie.rolling());
            }
            _ => {
                self.sound = None;
                self.plain = true;
                movie.unsilence();
            }
        }
    }
    /// The track being heard, when there is a choice.
    fn hearing(&self) -> Option<String> {
        if self.plain {
            return self.movie.as_ref()?.listening().map(str::to_owned);
        }
        let names = &self.project.as_ref()?.clip.names;
        (names.len() > 1).then(|| match self.heard {
            0 => "Mix".to_owned(),
            n => names[n - 1].clone(),
        })
    }
    fn hear_next(&mut self) {
        if self.plain {
            if let Some(movie) = &mut self.movie {
                movie.cycle_audio();
            }
        } else if let Some(p) = &self.project {
            self.heard = (self.heard + 1) % (p.clip.names.len() + 1);
        }
    }
    fn save(&mut self) {
        let Some(p) = &self.project else {
            return;
        };
        if self.home.as_os_str().is_empty() {
            return;
        }
        let saved = Saved {
            clip: p.id.clone(),
            edit: p.edit.clone(),
        };
        if library::store(&self.home.join(file_name(&p.id)), &saved).is_err() {
            self.note = "Could not save this edit".into();
        }
    }
    /// Change the edit as one undo step.
    fn change(&mut self, action: impl FnOnce(&mut Edit)) {
        self.finish();
        let at = self.position();
        self.touch(action);
        self.finish();
        self.go(at as i64);
    }
    /// Change the edit during a drag. `finish` records the step.
    fn touch(&mut self, action: impl FnOnce(&mut Edit)) {
        if let Some(p) = &mut self.project {
            let old = p.edit.clone();
            action(&mut p.edit);
            if p.edit != old && self.before.is_none() {
                self.before = Some(old);
            }
        }
    }
    fn finish(&mut self) {
        self.grip = None;
        self.pull = None;
        if let (Some(old), Some(p)) = (self.before.take(), &mut self.project)
            && old != p.edit
        {
            p.undo.push(old);
            if p.undo.len() > 100 {
                p.undo.remove(0);
            }
            p.redo.clear();
            self.save();
        }
    }
    fn step_back(&mut self, forward: bool) {
        self.finish();
        // Stay on the same picture where the other version still has it.
        let source = self.movie.as_ref().map_or(0., |m| m.head());
        let Some(p) = &mut self.project else {
            return;
        };
        let (from, to) = if forward {
            (&mut p.redo, &mut p.undo)
        } else {
            (&mut p.undo, &mut p.redo)
        };
        let Some(edit) = from.pop() else {
            return;
        };
        to.push(std::mem::replace(&mut p.edit, edit));
        let at = p.edit.place(source);
        self.save();
        self.go(at as i64);
    }
    /// The playhead in edit frames.
    fn position(&self) -> f64 {
        let (Some(p), Some(movie)) = (&self.project, &self.movie) else {
            return 0.;
        };
        let last = (p.edit.len() - 1) as f64;
        p.edit.place(movie.head()).clamp(0., last)
    }
    fn go(&mut self, at: i64) {
        if let (Some(p), Some(movie)) = (&self.project, &mut self.movie) {
            movie.show_frame(p.edit.source(at).1);
        }
    }
    fn toggle(&mut self) {
        let at = self.position() as i64;
        if let (Some(p), Some(movie)) = (&self.project, &mut self.movie) {
            if movie.playing() {
                movie.pause();
            } else {
                // Start again from the end, and never inside a removed part.
                let at = if at >= p.edit.len() - 1 { 0 } else { at };
                movie.play_from(p.edit.source(at).1);
            }
        }
    }
    /// Move the playhead by edit frames, across cuts.
    fn nudge(&mut self, by: i64, pause: bool) {
        let at = self.position() as i64;
        if pause && let Some(movie) = &mut self.movie {
            movie.pause();
        }
        self.go(at + by);
    }
    /// Jump over removed parts while playing.
    fn follow(&mut self) {
        if let (Some(p), Some(movie)) = (&self.project, &mut self.movie)
            && movie.rolling()
        {
            let head = movie.head() as i64;
            if !p.edit.keeps(head) {
                if let Some(next) = p.edit.spans.iter().find(|s| s[0] > head) {
                    movie.show_frame(next[0]);
                } else {
                    movie.pause();
                    movie.show_frame(p.edit.source(p.edit.len() - 1).1);
                }
            }
        }
    }
    /// Runs before drawing, whichever page is open.
    pub fn tick(&mut self, ctx: &Context, visible: bool) {
        if !visible {
            if self.movie.is_some() || self.loading.is_some() {
                self.close();
            }
            return;
        }
        self.wake(ctx);
        self.receive();
        self.follow();
        self.listen();
    }
    /// The project, once ready, for review renders.
    pub fn review(&mut self) -> bool {
        let ready = self.project.as_ref().is_some_and(|p| {
            self.waves.len() == p.clip.names.len() && self.waves.iter().all(|w| !w.is_empty())
        });
        if ready && self.project.as_ref().unwrap().undo.is_empty() {
            self.change(|e| {
                let n = e.len();
                e.start_at(n / 20);
                e.split(n / 3);
                e.split(n / 2);
                e.remove(1);
                let second = n / 20;
                for track in 0..e.sounds.len() {
                    e.set_fade(0, track, false, second * (track as i64 + 1));
                    e.set_fade(1, track, true, second * 3);
                }
            });
            self.go(self.project.as_ref().unwrap().edit.len() / 2);
        }
        ready
    }
    /// The decoder gave up on the clip.
    pub fn fail(&mut self) {
        self.close();
        self.parked = None;
        self.project = None;
        self.note = library::UNPLAYABLE.into();
    }
    /// Play over a cut to the end and export, for review runs. Returns a
    /// report once finished.
    pub fn rehearse(&mut self, trial: &mut Trial, folder: &Path) -> Option<String> {
        let stage = trial.stage;
        let since = trial.since.get_or_insert_with(Instant::now).elapsed();
        let mut next = |stage| {
            trial.stage = stage;
            trial.since = Some(Instant::now());
        };
        match stage {
            0 => {
                self.change(|e| {
                    e.set_spans(vec![[130, 250], [610, 760]]);
                    if !e.sounds.is_empty() {
                        e.set_fade(0, 0, false, 40);
                        e.set_fade(1, 0, true, 60);
                    }
                    e.copy = false;
                });
                self.go(60);
                self.quiet = true;
                self.sound = None;
                self.movie.as_mut()?.silence();
                next(1);
            }
            1 if since > Duration::from_millis(700) => {
                self.toggle();
                next(2);
            }
            2 => {
                let movie = self.movie.as_ref()?;
                let head = movie.head() as i64;
                if movie.rolling() && (250..610).contains(&head) {
                    trial.over = trial.over.max(head - 249);
                }
                if movie.resting().is_some() && since > Duration::from_millis(1500) {
                    trial.end = head;
                    self.export(folder);
                    next(3);
                }
            }
            3 if !self.queue.busy() => {
                return Some(format!(
                    "over={}\nend={}\nexport={}\n",
                    trial.over,
                    trial.end,
                    self.queue.status()
                ));
            }
            _ => {}
        }
        None
    }
    pub fn pause(&mut self) {
        if let Some(movie) = &mut self.movie {
            movie.pause();
        }
    }
    /// Draw the page. Returns true to open Library.
    pub fn show(&mut self, ui: &mut Ui, folder: &Path, blocked: bool) -> bool {
        let (dx, dy) = extra(ui);
        let mut viewer = widgets::section(ui, 0);
        let mut timeline = widgets::section(ui, 1);
        let mut tools = widgets::section(ui, 2);
        let screen = rect(24., 86., 872. + dx, 400. + dy);
        media_slot(&viewer, screen);
        panel(&timeline, rect(24., 502. + dy, 1352. + dx, 284.));
        panel(&tools, rect(916. + dx, 86., 460., 400. + dy));
        if blocked {
            self.pause();
        }
        if let Some(movie) = &mut self.movie {
            movie.stage(&viewer, screen.shrink(5.));
            let hit = viewer.interact(screen, viewer.id().with("studio-picture"), Sense::click());
            if hit.clicked() && self.project.is_some() && !blocked {
                self.toggle();
            }
        }
        if self.project.is_none() {
            return self.empty(&mut viewer, &mut tools, screen);
        }
        self.keys(ui, blocked);
        self.transport(&mut timeline, 530. + dy);
        self.lanes(
            &mut timeline,
            rect(130., 556. + dy, 1226. + dx, 222.),
            blocked,
        );
        let library = self.tools(&mut tools, folder);
        // A drag or a held slider is one undo step.
        if self.before.is_some() && !ui.input(|i| i.pointer.any_down()) {
            self.finish();
        }
        library
    }
    fn empty(&mut self, viewer: &mut Ui, tools: &mut Ui, screen: Rect) -> bool {
        let (dx, _) = extra(tools);
        let x = 944. + dx;
        text(tools, x, 122., "Studio", 28., WHITE);
        let waiting = self.movie.is_some() && self.note.is_empty();
        let message = if waiting {
            "Reading the clip…"
        } else if !self.note.is_empty() {
            &self.note
        } else {
            "Pick a clip in Library, then Edit in Studio."
        };
        text(tools, x, 172., message, 17., MUTED);
        if self.movie.is_none() {
            viewer.painter().text(
                screen.center(),
                Align2::CENTER_CENTER,
                "No clip open",
                FontId::proportional(20.),
                MUTED,
            );
        }
        if let Some((path, title)) = self.chosen.clone().filter(|_| self.movie.is_none())
            && button(tools, rect(x, 264., 403., 46.), "Continue last edit", false)
        {
            self.open(path, title);
        }
        let status = self.queue.status();
        text(tools, x, 456., recorder::short(&status, 34), 16., MUTED);
        button(tools, rect(x, 206., 403., 46.), "Open Library", true)
    }
    fn keys(&mut self, ui: &mut Ui, blocked: bool) {
        if blocked || ui.ctx().wants_keyboard_input() {
            return;
        }
        let press = |m, key| ui.input_mut(|i| i.consume_key(m, key));
        let plain = Modifiers::NONE;
        if press(Modifiers::CTRL | Modifiers::SHIFT, Key::Z) || press(Modifiers::CTRL, Key::Y) {
            self.step_back(true);
        }
        if press(Modifiers::CTRL, Key::Z) {
            self.step_back(false);
        }
        if press(plain, Key::Space) {
            self.toggle();
        }
        let second = self.project.as_ref().map_or(0, |p| i64::from(p.clip.fps));
        for (key, by) in [
            (Key::Comma, -1),
            (Key::Period, 1),
            (Key::ArrowLeft, -5 * second),
            (Key::ArrowRight, 5 * second),
        ] {
            if press(plain, key) {
                self.nudge(by, by.abs() == 1);
            }
        }
        let at = self.position() as i64;
        if press(plain, Key::S) {
            self.split(at);
        }
        if press(plain, Key::Delete) {
            self.delete(at);
        }
        if press(plain, Key::I) {
            self.trim_start(at);
        }
        if press(plain, Key::O) {
            self.change(|e| e.end_at(at));
        }
    }
    fn split(&mut self, at: i64) {
        self.change(|e| {
            e.split(at);
        });
    }
    fn delete(&mut self, at: i64) {
        self.change(|e| {
            let piece = e.source(at).0;
            e.remove(piece);
        });
    }
    fn trim_start(&mut self, at: i64) {
        self.change(|e| e.start_at(at));
        self.go(0);
    }
    fn transport(&mut self, ui: &mut Ui, y: f32) {
        let (dx, _) = extra(ui);
        let at = self.position() as i64;
        let playing = self.movie.as_ref().is_some_and(|m| m.playing());
        let morph = tween(ui, ui.id().with("studio-play"), playing);
        let circle = |x: f32, size: f32| Rect::from_center_size(pos2(x, y), Vec2::splat(size));
        let label = if playing { "Pause" } else { "Play" };
        if icon_button(ui, circle(58., 44.), label, true, |p, c, ink| {
            icons::play_pause(p, c, morph, ink)
        }) {
            self.toggle();
        }
        for (x, label, by) in [(104., "Previous frame", -1), (142., "Next frame", 1)] {
            if icon_button(ui, circle(x, 36.), label, false, |p, c, ink| {
                icons::frame(p, c, by > 0, ink)
            }) {
                self.nudge(by, true);
            }
        }
        let Some(p) = &self.project else {
            return;
        };
        let fps = f64::from(p.clip.fps);
        let now = format!(
            "{}  /  {}",
            time(at as f64, fps),
            time(p.edit.len() as f64, fps)
        );
        text(ui, 172., y, now, 17., WHITE);
        let (undo, redo) = (!p.undo.is_empty(), !p.redo.is_empty());
        let several = p.edit.spans.len() > 1;
        let place = |x: f32, w: f32| rect(x, y - 19., w, 38.);
        let act = |ui: &mut Ui, r: Rect, label: &str, ready: bool| {
            ui.add_enabled_ui(ready, |ui| button(ui, r, label, false))
                .inner
        };
        if act(ui, place(372., 76.), "Undo", undo) {
            self.step_back(false);
        }
        if act(ui, place(456., 76.), "Redo", redo) {
            self.step_back(true);
        }
        if act(ui, place(556., 76.), "Split", true) {
            self.split(at);
        }
        if act(ui, place(640., 86.), "Delete", several) {
            self.delete(at);
        }
        if act(ui, place(734., 110.), "Start here", true) {
            self.trim_start(at);
        }
        if act(ui, place(852., 102.), "End here", true) {
            self.change(|e| e.end_at(at));
        }
        if let Some(name) = self.hearing()
            && button(ui, place(978., 140.), format!("Hear {name}"), name != "Mix")
        {
            self.hear_next();
        }
        for (x, w, label, factor) in [
            (1194., 44., "−", 2.),
            (1246., 56., "Fit", 0.),
            (1310., 44., "+", 0.5),
        ] {
            if button(ui, place(x + dx, w), label, false) {
                self.zoom(factor, self.position());
            }
        }
    }
    /// Scale the visible length around an edit frame. Zero shows everything.
    fn zoom(&mut self, factor: f64, around: f64) {
        let Some(p) = &self.project else {
            return;
        };
        let total = p.edit.len() as f64;
        let (start, length) = self.window();
        let wanted = (length * factor).max(CLOSEST.min(total));
        self.view = if factor == 0. || wanted >= total {
            (0., 0.)
        } else {
            let part = ((around - start) / length).clamp(0., 1.);
            ((around - part * wanted).clamp(0., total - wanted), wanted)
        };
    }
    fn window(&self) -> (f64, f64) {
        let total = self.project.as_ref().map_or(1., |p| p.edit.len() as f64);
        let (start, length) = self.view;
        if length <= 0. {
            (0., total)
        } else if self.grip.is_some() {
            // Keep the scale while an edge moves under the pointer.
            (start, length)
        } else {
            let length = length.min(total);
            (start.clamp(0., total - length), length)
        }
    }
    fn lanes(&mut self, ui: &mut Ui, area: Rect, blocked: bool) {
        let head = self.position();
        let playing = self.movie.as_ref().is_some_and(|m| m.playing());
        let (mut start, length) = self.window();
        if playing && self.scrub.is_none() && !(start..start + length).contains(&head) {
            start = head;
            self.view = (start, length);
            (start, _) = self.window();
        }
        let Some(p) = &self.project else {
            return;
        };
        let fps = f64::from(p.clip.fps);
        let frames = p.clip.frames;
        let width = f64::from(area.width());
        let x_of = |at: f64| area.left() + ((at - start) / length * width) as f32;
        let film = Rect::from_x_y_ranges(area.x_range(), area.top() + 22.0..=area.top() + 64.);
        let lane = |i: usize| {
            let top = film.bottom() + 8. + i as f32 * (LANE + 4.);
            Rect::from_x_y_ranges(area.x_range(), top..=top + LANE)
        };
        let bottom = if p.clip.names.is_empty() {
            film.bottom()
        } else {
            lane(p.clip.names.len() - 1).bottom()
        };
        let body = Rect::from_min_max(area.min, pos2(area.right(), bottom));
        let painter = ui.painter().with_clip_rect(body.expand2(vec2(7., 2.)));

        // Ruler
        let step = [0.1, 0.5, 1., 2., 5., 10., 30., 60., 300., 600.]
            .into_iter()
            .find(|s| s * fps / length * width >= 84.)
            .unwrap_or(1800.);
        let mut tick = (start / fps / step).ceil() * step;
        while tick * fps <= start + length {
            let x = x_of(tick * fps);
            painter.vline(
                x,
                area.top() + 13.0..=area.top() + 19.,
                Stroke::new(1_f32, MUTED),
            );
            if x < area.right() - 40. {
                let label = if step < 1. {
                    time(tick * fps, fps)
                } else {
                    clock(tick as f32)
                };
                painter.text(
                    pos2(x + 5., area.top() + 9.),
                    Align2::LEFT_CENTER,
                    label,
                    FontId::proportional(13.),
                    MUTED,
                );
            }
            tick += step;
        }

        // Pieces
        let current = p.edit.source(head as i64).0;
        let mut pieces = vec![];
        let mut at = 0;
        for &[a, b] in &p.edit.spans {
            let (left, right) = (x_of(at as f64), x_of((at + b - a) as f64));
            pieces.push(Rect::from_x_y_ranges(
                left + 1.0..=(right - 1.).max(left + 2.),
                film.y_range(),
            ));
            at += b - a;
        }
        let wave = |i: usize| self.waves.get(i).map_or(&[][..], |w| w.as_slice());
        for (i, r) in pieces.iter().enumerate() {
            if r.right() < area.left() || r.left() > area.right() {
                continue;
            }
            let lit = i == current;
            painter.rect(
                *r,
                9,
                Color32::from_white_alpha(if lit { 30 } else { 14 }),
                Stroke::new(1_f32, Color32::from_white_alpha(if lit { 170 } else { 50 })),
                StrokeKind::Inside,
            );
            let [a, b] = p.edit.spans[i];
            if r.width() > 84. {
                painter
                    .with_clip_rect(r.intersect(painter.clip_rect()))
                    .text(
                        pos2(r.left().max(area.left()) + 13., r.center().y),
                        Align2::LEFT_CENTER,
                        time((b - a) as f64, fps),
                        FontId::proportional(15.),
                        WHITE,
                    );
            }
            for (j, sound) in p.edit.sounds.iter().enumerate() {
                let r = Rect::from_x_y_ranges(r.x_range(), lane(j).y_range());
                painter.rect_filled(r, 7, Color32::from_white_alpha(5));
                let mut mesh = Mesh::default();
                let ink = Color32::from_white_alpha(if sound.muted { 45 } else { 165 });
                let shown = r.x_range().intersection(area.x_range());
                // Fixed columns keep the shape still while the view moves.
                let mut x = r.left() + ((shown.min - r.left()) / 2.).floor().max(0.) * 2.;
                let per = length / width;
                while x < shown.max {
                    let from = a as f64 + f64::from(x - r.left()) * per;
                    let bucket = |frame: f64| (frame / fps * PEAKS as f64) as usize;
                    let (lo, hi) = (bucket(from), bucket(from + 2. * per));
                    let data = wave(j);
                    let peak = data
                        .get(lo.min(data.len())..(hi + 1).clamp(lo.min(data.len()), data.len()))
                        .and_then(|w| w.iter().max())
                        .map_or(0., |&v| f32::from(v) / 255.);
                    // A square root keeps quiet speech visible.
                    let fade = p.edit.faded(i, j, from + per);
                    let loud = (peak * fade * sound.level as f32 / 100.).min(1.).sqrt();
                    let half = (loud * (LANE * 0.5 - 3.)).max(0.5);
                    mesh.add_colored_rect(
                        Rect::from_x_y_ranges(
                            x..=(x + 1.3).min(shown.max),
                            r.center().y - half..=r.center().y + half,
                        ),
                        ink,
                    );
                    x += 2.;
                }
                painter.add(mesh);
                let [rise, fall] = p.edit.fade(i, j);
                for (frames, from, to) in [(rise, r.left(), 1.), (fall, r.right(), -1.)] {
                    if frames > 0 {
                        let top = pos2(from + to * (frames as f64 / per) as f32, r.top());
                        painter.line_segment(
                            [pos2(from, r.bottom()), top],
                            Stroke::new(1.2_f32, Color32::from_white_alpha(110)),
                        );
                    }
                }
            }
        }
        for (j, sound) in p.edit.sounds.iter().enumerate() {
            let color = if sound.muted { MUTED } else { WHITE };
            text(ui, 44., lane(j).center().y, &sound.name, 16., color);
        }
        text(ui, 44., film.center().y, "Clip", 16., WHITE);

        // Pointer. Edges come last so they win over the timeline below them.
        let scrubber = ui
            .interact(body, ui.id().with("lanes"), Sense::click_and_drag())
            .on_hover_cursor(CursorIcon::PointingHand);
        let mut grabbed = None;
        for (i, r) in pieces.iter().enumerate() {
            for end in [false, true] {
                let x = if end { r.right() } else { r.left() };
                if !area.x_range().expand(2.).contains(x) {
                    continue;
                }
                let reach = 9_f32.min(r.width() * 0.4);
                let zone = if end {
                    x - reach..=x + 1.
                } else {
                    x - 1.0..=x + reach
                };
                let zone = Rect::from_x_y_ranges(zone, film.y_range());
                let hit = ui
                    .interact(zone, ui.id().with(("edge", i, end)), Sense::drag())
                    .on_hover_cursor(CursorIcon::ResizeHorizontal);
                let held = self
                    .grip
                    .as_ref()
                    .is_some_and(|g| g.piece == i && g.end == end);
                if hit.hovered() || held {
                    painter.rect_filled(
                        Rect::from_center_size(zone.center(), vec2(3., 22.)),
                        2,
                        WHITE,
                    );
                }
                if hit.is_pointer_button_down_on() && !blocked {
                    grabbed = Some((i, end));
                }
            }
        }
        // Fade handles sit on the top edge of each track.
        let hover = ui.input(|i| i.pointer.hover_pos()).map(|p| p.x_in(ui));
        let mut pulled = None;
        for (i, r) in pieces.iter().enumerate() {
            if r.width() < 44. {
                continue;
            }
            for j in 0..p.edit.sounds.len() {
                let fade = p.edit.fade(i, j);
                for end in [false, true] {
                    let frames = fade[usize::from(end)];
                    let inset = (frames as f64 * width / length) as f32;
                    let x = if end {
                        r.right() - inset
                    } else {
                        r.left() + inset
                    };
                    let x = x.clamp(r.left() + 7., r.right() - 7.);
                    if !area.x_range().contains(x) {
                        continue;
                    }
                    let c = pos2(x, lane(j).top() + 7.);
                    let hit = ui
                        .interact(
                            Rect::from_center_size(c, vec2(16., 16.)),
                            ui.id().with(("fade", i, j, end)),
                            Sense::drag(),
                        )
                        .on_hover_cursor(CursorIcon::ResizeHorizontal);
                    let held = self
                        .pull
                        .as_ref()
                        .is_some_and(|g| (g.piece, g.track, g.end) == (i, j, end));
                    let near = hit.hovered() || held;
                    let inside = hover.is_some_and(|x| r.x_range().contains(x));
                    if near || frames > 0 || i == current || inside {
                        let alpha = if near { 255 } else { 150 };
                        let size = if near { 5. } else { 3.4 };
                        painter.circle_filled(c, size, Color32::from_white_alpha(alpha));
                    }
                    if near {
                        let (align, side) = if end {
                            (Align2::RIGHT_CENTER, -11.)
                        } else {
                            (Align2::LEFT_CENTER, 11.)
                        };
                        painter.text(
                            c + vec2(side, 2.),
                            align,
                            format!("Fade {:.2} s", frames as f64 / fps),
                            FontId::proportional(13.),
                            WHITE,
                        );
                    }
                    if hit.is_pointer_button_down_on() && !blocked {
                        pulled = Some((i, j, end, frames));
                    }
                }
            }
        }
        let x = x_of(head);
        painter.vline(x, area.top() + 16.0..=bottom, Stroke::new(1.6_f32, WHITE));
        painter.add(Shape::convex_polygon(
            vec![
                pos2(x - 6., area.top() + 12.),
                pos2(x + 6., area.top() + 12.),
                pos2(x, area.top() + 21.),
            ],
            WHITE,
            Stroke::NONE,
        ));

        let pointer = ui.input(|i| i.pointer.interact_pos()).map(|p| p.x_in(ui));
        let total = p.edit.len() as f64;
        let per = length / width;
        if let (Some((piece, end)), Some(x)) = (grabbed, pointer) {
            if self.grip.is_none() {
                let from = p.edit.spans[piece][usize::from(end)];
                self.pause();
                self.view = (start, length);
                self.grip = Some(Grip {
                    piece,
                    end,
                    x,
                    from,
                });
            }
            let grip = self.grip.as_ref().unwrap();
            let target = grip.from + (f64::from(x - grip.x) * per).round() as i64;
            self.touch(|e| e.trim(piece, end, target, frames));
            // Show the frame at the moving edge.
            if let (Some(p), Some(movie)) = (&self.project, &mut self.movie) {
                let [a, b] = p.edit.spans[piece];
                let edge = if end { b - 1 } else { a };
                if movie.head() as i64 != edge {
                    movie.show_frame(edge);
                }
            }
            ui.ctx().request_repaint();
        } else if let (Some((piece, track, end, from)), Some(x)) = (pulled, pointer) {
            let pull = self.pull.get_or_insert(Pull {
                piece,
                track,
                end,
                x,
                from,
            });
            let moved = (f64::from(x - pull.x) * per).round() as i64;
            let wanted = pull.from + if end { -moved } else { moved };
            // Shift moves the same fade of every track.
            let every = ui.input(|i| i.modifiers.shift);
            self.touch(|e| {
                for j in 0..e.sounds.len() {
                    if every || j == track {
                        e.set_fade(piece, j, end, wanted);
                    }
                }
            });
            ui.ctx().request_repaint();
        } else if self.pull.take().is_some() {
            self.finish();
        } else if self.grip.take().is_some() {
            if self.view.1 >= total {
                self.view = (0., 0.);
            }
            self.finish();
        } else if let (true, Some(x)) = (scrubber.is_pointer_button_down_on() && !blocked, pointer)
        {
            // The shared slow drag works on the whole edit, not just the view.
            let span = area.width() * (total / length) as f32;
            let x = x - area.left() + (start / length * width) as f32;
            if let Some(scrub) = &mut self.scrub {
                scrub.drag(x, span, total, ui.input(|i| i.stable_dt));
            } else {
                let resume = playing;
                self.pause();
                let near = (x_of(head) - area.left() + (start / length * width) as f32 - x).abs();
                self.scrub = Some(Scrub {
                    frame: if near < 9. {
                        head.floor() + 0.5
                    } else {
                        (f64::from(x) * per).clamp(0., total - 1.)
                    },
                    x,
                    speed: 0.,
                    resume,
                });
            }
            let target = self.scrub.as_ref().unwrap().frame as i64;
            if target != head as i64 {
                self.go(target);
            }
            ui.ctx().request_repaint();
        } else if let Some(scrub) = self.scrub.take()
            && scrub.resume
        {
            self.toggle();
        }

        // Wheel. Up and down zoom, sideways or Shift moves.
        let map = ui
            .ctx()
            .layer_transform_to_global(ui.layer_id())
            .unwrap_or_default();
        let hover = ui.input(|i| i.pointer.hover_pos());
        if let Some(pos) = hover.filter(|p| (map * body).contains(*p) && !blocked) {
            let turn = ui.input_mut(|i| std::mem::take(&mut i.smooth_scroll_delta));
            if turn.y != 0. {
                let around = start + f64::from(pos.x_in(ui) - area.left()) * per;
                self.zoom((-f64::from(turn.y) * 0.004).exp(), around);
            }
            if turn.x != 0. && length < total {
                self.view = (start - f64::from(turn.x) * per, length);
                self.view.0 = self.window().0;
            }
        }
    }
    fn export(&mut self, folder: &Path) {
        self.finish();
        let Some(p) = &self.project else {
            return;
        };
        self.queue.add(export::Order {
            title: p.title.clone(),
            source: p.path.clone(),
            folder: folder.to_owned(),
            bytes: p.bytes,
            fps: p.clip.fps,
            frames: p.clip.frames,
            spans: if p.edit.copy {
                p.edit.copied(&p.clip.keys)
            } else {
                p.edit.cuts()
            },
            sounds: p.edit.sounds.clone(),
            parts: p.edit.parts(p.edit.copy.then_some(&p.clip.keys)),
            copy: p.edit.copy,
        });
    }
    fn tools(&mut self, ui: &mut Ui, folder: &Path) -> bool {
        let (dx, _) = extra(ui);
        let x = 944. + dx;
        let p = self.project.as_ref().unwrap();
        let fps = f64::from(p.clip.fps);
        text(ui, x, 118., recorder::short(&p.title, 28), 21., WHITE);
        let library = button(ui, rect(x + 303., 99., 100., 36.), "Library", false);
        let (cuts, copied) = (p.edit.cuts(), p.edit.copied(&p.clip.keys));
        let length = |spans: &[[i64; 2]]| spans.iter().map(|s| s[1] - s[0]).sum::<i64>();
        let pieces = p.edit.spans.len();
        let summary = format!(
            "{} of {}   ·   {} piece{}   ·   Original kept",
            time(p.edit.len() as f64, fps),
            time(p.clip.frames as f64, fps),
            pieces,
            if pieces == 1 { "" } else { "s" }
        );
        text(ui, x, 153., summary, 15., MUTED);
        let sounds = p.edit.sounds.clone();
        if sounds.is_empty() {
            text(
                ui,
                x,
                208.,
                "This clip has no separate sound tracks",
                16.,
                MUTED,
            );
        }
        for (i, Sound { name, muted, level }) in sounds.iter().enumerate() {
            let y = 190. + i as f32 * 40.;
            text(ui, x, y, name, 17., if *muted { MUTED } else { WHITE });
            let mut value = *level as f32;
            ui.spacing_mut().slider_width = 196.;
            let slider = Slider::new(&mut value, 0.0..=200.0)
                .step_by(5.)
                .show_value(false);
            if ui.put(rect(x + 82., y - 14., 204., 28.), slider).changed() {
                self.touch(|e| e.sounds[i].level = value as u32);
            }
            right(ui, x + 350., y, format!("{level}%"), 16., MUTED);
            let spot = Rect::from_center_size(pos2(x + 383., y), Vec2::splat(34.));
            let label = format!("{} {name}", if *muted { "Unmute" } else { "Mute" });
            if icon_button(ui, spot, &label, false, |p, c, ink| {
                icons::speaker(p, c, *muted, ink)
            }) {
                self.change(|e| e.sounds[i].muted = !e.sounds[i].muted);
            }
        }
        let p = self.project.as_ref().unwrap();
        let copy = p.edit.copy;
        for (offset, label, value) in [(0., "Exact cuts", false), (206., "Fast copy", true)] {
            let r = rect(x + offset, 304., 197., 38.);
            if button(ui, r, label, copy == value) && copy != value {
                self.change(|e| e.copy = value);
            }
        }
        let extra_time = (length(&copied) - length(&cuts)) as f64;
        let hint = if !copy {
            "Encodes the picture again, cut on the exact frame.".into()
        } else if extra_time > 0. {
            format!(
                "Keeps the recorded picture. Cuts start up to {:.2} s early.",
                extra_time / fps
            )
        } else {
            "Keeps the recorded picture. No extra frames needed.".into()
        };
        text(ui, x, 362., hint, 15., MUTED);
        if button(ui, rect(x, 382., 403., 44.), "Export", true) {
            self.export(folder);
        }
        let busy = self.queue.busy();
        let status = if busy || self.note.is_empty() {
            self.queue.status()
        } else {
            self.note.clone()
        };
        let status = if status.is_empty() {
            if self.plain {
                "Playback keeps the recorded sound levels. Export uses yours.".into()
            } else if sounds.is_empty() {
                String::new()
            } else {
                "Drag the dots on a track to fade. Shift fades all.".into()
            }
        } else {
            recorder::short(&status, 34)
        };
        text(ui, x, 456., status, 15., MUTED);
        if busy && button(ui, rect(x + 303., 438., 100., 36.), "Cancel", false) {
            self.queue.cancel();
        }
        library
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn studio() -> Studio {
        let names = ["Game".to_owned(), "Mic".to_owned()];
        let clip = Clip {
            fps: 120,
            frames: 1200,
            keys: (0..10).map(|k| k * 120).collect(),
            names: names.to_vec(),
            streams: [1, 2]
                .map(|stream| listen::Source { stream, padding: 0 })
                .to_vec(),
        };
        Studio {
            project: Some(Project {
                path: PathBuf::new(),
                title: "Clip".into(),
                id: "clip:1:1".into(),
                bytes: 1,
                edit: Edit::new(1200, &names),
                weights: (usual_weights(&names), false),
                clip,
                undo: vec![],
                redo: vec![],
            }),
            ..Studio::default()
        }
    }
    fn spans(s: &Studio) -> &[[i64; 2]] {
        &s.project.as_ref().unwrap().edit.spans
    }
    #[test]
    fn a_drag_is_one_undo_step() {
        let mut s = studio();
        s.split(600);
        for edge in [900, 800, 700] {
            s.touch(|e| e.trim(1, false, edge, 1200));
        }
        s.finish();
        assert_eq!(spans(&s), [[0, 600], [700, 1200]]);
        s.step_back(false);
        assert_eq!(spans(&s), [[0, 600], [600, 1200]]);
        s.step_back(false);
        assert_eq!(spans(&s), [[0, 1200]]);
        s.step_back(false);
        s.step_back(true);
        s.step_back(true);
        assert_eq!(spans(&s), [[0, 600], [700, 1200]]);
        // A new change ends the redo history.
        s.step_back(false);
        s.delete(0);
        s.step_back(true);
        assert_eq!(spans(&s), [[600, 1200]]);
    }
    #[test]
    fn a_new_mix_level_never_changes_the_edit() {
        let mut s = studio();
        let (tx, rx) = mpsc::channel();
        s.loading = Some(rx);
        tx.send(Loaded::Weights(vec![0.8, 1.2])).unwrap();
        s.receive();
        let p = s.project.as_ref().unwrap();
        assert_eq!(p.edit.gains(&p.weights.0, 0), [0.8, 1.2]);
        assert!(p.weights.1 && p.undo.is_empty());
        for name in ["Game", "Mic", "Mix"] {
            s.hear_next();
            assert_eq!(s.hearing().as_deref(), Some(name));
        }
    }
    #[test]
    fn zoom_keeps_the_place_under_the_pointer() {
        let mut s = studio();
        s.zoom(0.5, 300.);
        assert_eq!(s.window(), (150., 600.));
        s.zoom(0.001, 300.);
        assert_eq!(s.window().1, CLOSEST);
        s.zoom(1000., 300.);
        assert_eq!(s.window(), (0., 1200.));
        // Deleting most of the clip cannot leave an empty view.
        s.zoom(0.5, 1200.);
        s.change(|e| e.end_at(299));
        assert_eq!(s.window(), (0., 300.));
    }
    #[test]
    fn edits_return_with_their_clip_only() {
        let dir = std::env::temp_dir().join(format!("vesper-edit-{}", std::process::id()));
        let mut s = studio();
        s.home = dir.clone();
        s.split(500);
        let saved: Saved = library::read(&dir.join(file_name("clip:1:1"))).unwrap();
        assert_eq!(
            (saved.clip.as_str(), saved.edit.spans.len()),
            ("clip:1:1", 2)
        );
        assert_ne!(file_name("clip:1:1"), file_name("clip:1:2"));
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn times_do_not_drop_a_hundredth() {
        assert_eq!(time(0., 120.), "00:00.00");
        assert_eq!(time(7236., 120.), "01:00.30");
        assert_eq!(time(69., 60.), "00:01.15");
    }
    /// VESPER_PLAYER_TEST names a recording. Reads it only.
    #[test]
    #[ignore]
    fn recording_layout_and_waveforms() {
        let path = PathBuf::from(std::env::var_os("VESPER_PLAYER_TEST").unwrap());
        let clip = inspect(&path).expect("a Vesper recording");
        assert!(clip.keys.windows(2).all(|k| k[1] > k[0]));
        let stop = AtomicBool::new(false);
        for (name, source) in clip.names.iter().zip(&clip.streams) {
            let wave = waveform(&path, source.stream, &stop).unwrap();
            let expected = clip.frames as f64 / f64::from(clip.fps) * PEAKS as f64;
            println!(
                "{name}: {} peaks, loudest {:?}",
                wave.len(),
                wave.iter().max()
            );
            assert!((wave.len() as f64 - expected).abs() < 12.);
        }
        stop.store(true, Ordering::Relaxed);
        if let Some(source) = clip.streams.first() {
            assert!(waveform(&path, source.stream, &stop).is_none());
        }
    }
    /// Driven by lab/listen_probe.py, which records this process only.
    #[test]
    #[ignore]
    fn desktop_listening() {
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        let path = PathBuf::from(std::env::var_os("VESPER_PLAYER_TEST").unwrap());
        let home = std::env::temp_dir().join(format!("vesper-listen-{}", std::process::id()));
        let ctx = Context::default();
        let mut s = Studio::load(home.clone());
        s.open(path, "Clip".into());
        let pump = |s: &mut Studio, seconds: f32, label: &str| {
            let until = Instant::now() + Duration::from_secs_f32(seconds);
            let mut worst = 0_f64;
            while Instant::now() < until {
                unsafe {
                    let mut msg = std::mem::zeroed();
                    while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                if let Some(movie) = &mut s.movie {
                    movie.advance(None);
                }
                s.tick(&ctx, true);
                if let Some(movie) = s.movie.as_ref().filter(|m| m.rolling()) {
                    println!("CLOCK {label} {:.6}", movie.clock());
                }
                if let Some(sound) = &s.sound {
                    worst = worst.max(sound.error().abs());
                }
                std::thread::sleep(Duration::from_millis(8));
            }
            println!("SIGNAL {label} {worst:.4}");
        };
        let deadline = Instant::now() + Duration::from_secs(20);
        while !s.project.as_ref().is_some_and(|p| p.weights.1) {
            assert!(Instant::now() < deadline, "the clip did not load");
            pump(&mut s, 0.1, "load");
        }
        let weights = s.project.as_ref().unwrap().weights.0.clone();
        println!("WEIGHTS {weights:?}");
        // The player's own sound first, as the reference for timing.
        s.sound = None;
        s.plain = true;
        s.movie.as_mut().unwrap().unsilence();
        s.toggle();
        pump(&mut s, 3., "own");
        s.toggle();
        s.plain = false;
        pump(&mut s, 0.8, "paused");
        s.go(0);
        pump(&mut s, 0.5, "still");
        s.toggle();
        pump(&mut s, 3., "mixed");
        s.touch(|e| e.sounds[0].level = 50);
        pump(&mut s, 1.2, "half");
        s.touch(|e| e.sounds[0].muted = true);
        pump(&mut s, 1.2, "muted");
        s.heard = 3;
        pump(&mut s, 1.2, "Discord");
        s.toggle();
        s.finish();
        s.step_back(false);
        s.heard = 0;
        s.change(|e| e.set_spans(vec![[0, 360], [960, 1680]]));
        s.go(240);
        pump(&mut s, 0.8, "again");
        s.toggle();
        pump(&mut s, 4., "cut");
        assert!(!s.plain, "the mixer failed");
        s.close();
        let _ = std::fs::remove_dir_all(home);
    }
}
