//! Edit one recorded clip. The project holds decisions, never media, and the
//! recording is only read. Leaving the page releases the decoder and waveforms.
use super::*;
use edit::{Edit, Enter, Sound};
use inputs::Floating;
use layers::Layer;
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
const PEAKS: usize = moments::PEAKS;
const COARSE: usize = 8000;
const LANE: f32 = 44.;
/// The timeline never zooms in further than this many frames.
const CLOSEST: f64 = 60.;

mod bright;
mod line;
mod origin;
mod presets;
mod save;
mod typed;
pub use save::{Save, discard, waiting};

/// What an edit needs to know about its recording.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Clip {
    fps: u32,
    #[serde(flatten, default)]
    frame: edit::Frame,
    frames: i64,
    keys: Vec<i64>,
    names: Vec<String>,
    /// The audio streams of the separate tracks.
    streams: Vec<listen::Source>,
    /// For a timeline of several clips: where each one's sound is.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    reels: Vec<listen::Reel>,
}
/// Everything read from a recording, kept so it opens at once next time.
#[derive(serde::Serialize, serde::Deserialize)]
struct Kept {
    id: String,
    clip: Clip,
    weights: Vec<f32>,
    /// Bytes of each waveform after this line.
    waves: Vec<usize>,
}
/// Clips with a kept waveform. Each needs about 40 kilobytes a minute.
const MOST_KEPT: usize = 300;
fn keep(dir: &Path, kept: &Kept, waves: &[Vec<u8>]) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let mut data = serde_json::to_vec(kept)?;
    data.push(b'\n');
    waves.iter().for_each(|w| data.extend(w));
    let file = dir.join(file_name(&kept.id)).with_extension("wave");
    let part = file.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&part, data)?;
    std::fs::rename(part, file)?;
    let mut old: Vec<_> = std::fs::read_dir(dir)?
        .flatten()
        .filter(|f| f.path().extension().is_some_and(|e| e == "wave"))
        .filter_map(|f| Some((f.metadata().ok()?.modified().ok()?, f.path())))
        .collect();
    if old.len() > MOST_KEPT {
        old.sort_unstable();
        for (_, path) in &old[..old.len() - MOST_KEPT] {
            let _ = std::fs::remove_file(path);
        }
    }
    Ok(())
}
fn kept(dir: &Path, id: &str) -> Option<(Kept, Vec<Vec<u8>>)> {
    let data = std::fs::read(dir.join(file_name(id)).with_extension("wave")).ok()?;
    let line = data.iter().position(|b| *b == b'\n')?;
    let kept: Kept = serde_json::from_slice(&data[..line]).ok()?;
    let mut rest = &data[line + 1..];
    let mut waves = vec![];
    for &length in &kept.waves {
        let (wave, more) = rest.split_at_checked(length)?;
        waves.push(wave.to_vec());
        rest = more;
    }
    let whole = rest.is_empty()
        && kept.id == id
        && waves.len() == kept.clip.names.len()
        && kept.clip.streams.len() == kept.clip.names.len()
        && kept.weights.len() == kept.clip.names.len();
    whole.then_some((kept, waves))
}
/// Loud moments in a clip, for the Library. Returns nothing for other files.
pub(super) fn suggest(path: &Path, stop: &AtomicBool) -> Option<Vec<moments::Moment>> {
    let (id, _) = identity(path)?;
    let home = library::settings().join("studio");
    let (names, waves) = match kept(&home, &id) {
        Some((kept, waves)) => (kept.clip.names, waves),
        None => {
            let clip = inspect(path)?;
            let waves = clip
                .streams
                .iter()
                .map(|s| waveform(path, s.stream, stop))
                .collect::<Option<Vec<_>>>()?;
            (clip.names, waves)
        }
    };
    Some(moments::find(&names, &waves, MOST_MOMENTS))
}
const MOST_MOMENTS: usize = 6;

#[derive(Clone, Copy, Default, PartialEq)]
enum Page {
    #[default]
    Edit,
    Share,
    Picture,
    Color,
    Layers,
}
impl Page {
    const ALL: [(&'static str, Self); 5] = [
        ("Edit", Self::Edit),
        ("Format", Self::Share),
        ("Motion", Self::Picture),
        ("Colour", Self::Color),
        ("Layers", Self::Layers),
    ];
    fn name(self) -> &'static str {
        Self::ALL.iter().find(|(_, p)| *p == self).unwrap().0
    }
    /// A few words for the menu of sections.
    fn about(self) -> &'static str {
        match self {
            Self::Edit => "Sound levels, markers",
            Self::Share => "Shape, size, file limit",
            Self::Picture => "Speed, zoom, blur",
            Self::Color => "Styles, wheels, LUTs",
            Self::Layers => "Text, pictures, audio",
        }
    }
    /// What to show beside this page when there is room for two.
    fn companion(self) -> (&'static str, Self) {
        Self::ALL[match self {
            Self::Edit | Self::Picture | Self::Layers => 1,
            _ => 2,
        }]
    }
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
    /// Names the file with the edit. The same as `id`, except for a finished
    /// video that was opened again, which keeps its changes apart.
    key: String,
    clip: Clip,
    edit: Edit,
    /// Level of each track in the recorded Mix, and whether it was measured.
    weights: (Vec<f32>, bool),
    undo: Vec<Edit>,
    redo: Vec<Edit>,
}
/// Another clip on its way to the end of the timeline.
/// What a dropped file is good for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Video,
    Sound,
    Picture,
}
impl Kind {
    pub fn of(file: &Path) -> Option<Self> {
        let kind = file.extension()?.to_string_lossy().to_lowercase();
        Some(match kind.as_str() {
            "mp4" | "mov" | "m4v" => Self::Video,
            "mp3" | "m4a" | "aac" | "wav" | "flac" | "ogg" | "opus" | "wma" => Self::Sound,
            "png" | "jpg" | "jpeg" => Self::Picture,
            _ => return None,
        })
    }
}
/// The largest file that Discord takes for free, in bytes. 20 MB since
/// August 2026.
const CHAT: u64 = 20_000_000;
/// A copy of a clip on its way to the clipboard.
#[derive(Default)]
enum Sending {
    #[default]
    Nothing,
    /// The exporter writes the name of the new file here.
    Making(PathBuf),
    Over(bool, Instant),
}
impl Sending {
    fn over(good: bool) -> Self {
        Self::Over(good, Instant::now())
    }
}
/// Where the input overlay lies in the edit of this clip, or where it was put
/// last. Other shapes than the clip's own say little about a place in it.
pub fn placed(home: &Path, clip: &Path) -> inputs::Place {
    let edit = identity(clip)
        .and_then(|(id, _)| library::read::<Saved>(&home.join(file_name(&id))))
        .map(|s| s.edit.look)
        .filter(|l| l.shape == "wide")
        .and_then(|l| l.keys);
    edit.or_else(|| library::read(&home.join("inputs.json")))
        .unwrap_or_default()
}
/// Seconds before a cut at which the next piece is made ready.
const AHEAD: f64 = 2.5;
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
/// A piece on its way to another place on the timeline.
struct Carry {
    piece: usize,
    /// Where it would go now.
    to: usize,
    /// The first pointer place, and how far the piece is from its own.
    x: f32,
    by: f32,
    lifted: bool,
    /// It was playing before the press.
    resume: bool,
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
/// What the Layers page works on.
#[derive(Clone, Copy, Default, Hash, PartialEq)]
enum Pick {
    #[default]
    Nothing,
    Song(usize),
    Layer(usize),
    Inputs,
    Webcam,
    Cutout(usize),
}
/// A bar being dragged on the timeline, or one of its ends.
#[derive(Clone, Copy)]
struct Shift {
    pick: Pick,
    /// Zero for the whole bar, one for its start and two for its end.
    part: usize,
    x: f32,
    /// The layer's range, or the song's in milliseconds.
    from: [i64; 2],
    /// Seconds of the song before that range.
    skip: f32,
}
/// A layer drawn for one frame size, and its part of that frame.
struct Face {
    layer: Layer,
    frame: [u32; 2],
    texture: Option<(TextureHandle, Vec2)>,
}
/// Progress of a review run.
#[derive(Default)]
pub struct Trial {
    stage: usize,
    since: Option<Instant>,
    /// Most removed frames played after a cut, and the frame it stopped on.
    over: i64,
    end: i64,
    /// The pieces in the order they played.
    path: Vec<usize>,
    /// When a piece last moved, and the longest stops between pieces in ms.
    moved: Option<Instant>,
    stops: Vec<u128>,
    report: String,
}
#[derive(Default)]
pub struct Studio {
    /// The game the open clip shows.
    pub game: String,
    /// Where edits are saved. Empty in tests, which never write.
    home: PathBuf,
    /// The clip on the page, or about to be.
    chosen: Option<(PathBuf, String)>,
    /// The finished video that was opened, when its clip and edit are known.
    origin: Option<Box<origin::Origin>>,
    /// What to say if the chosen file cannot be edited.
    unable: &'static str,
    project: Option<Project>,
    pub movie: Option<player::Player>,
    /// A second player of the clip, which waits where the next piece begins.
    /// Exists only while a cut is coming up.
    spare: Option<player::Player>,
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
    carry: Option<Carry>,
    /// Pieces that still slide to their place: first frame and offset.
    slides: Vec<(i64, f32)>,
    /// The piece being played.
    on: Option<usize>,
    /// The piece under the playhead, for a moment that is there twice.
    here: Option<usize>,
    /// The piece that playback jumped to with a picture kept for its blend.
    blending: Option<usize>,
    /// The piece whose first frame stands still, and until when.
    frozen: Option<(usize, Instant)>,
    pull: Option<Pull>,
    /// Plays the edit's own levels and fades. The player itself stays silent.
    sound: Option<listen::Listener>,
    speaker: worker::Worker,
    /// The edit's songs, decoded for playback.
    tunes: Vec<tune::Tune>,
    tuning: Option<(PathBuf, Receiver<Option<tune::Tune>>)>,
    /// Songs that could not be read, so they are not tried again.
    deaf: Vec<PathBuf>,
    composer: worker::Worker,
    pick: Pick,
    shift: Option<Shift>,
    faces: Vec<Face>,
    /// The clip's inputs, if it has any.
    pressed: Option<PathBuf>,
    overlay: overlay::Overlay,
    /// The clip's webcam, if it has one.
    filmed: Option<PathBuf>,
    camera: overlay::Camera,
    /// The part of the game for a cutout is being chosen.
    aiming: bool,
    /// How bright the clip really was is known.
    lit: bool,
    /// The Motion page changes one piece instead of the whole video.
    single: bool,
    /// The tracks cannot be mixed, so the player's own sound is used.
    plain: bool,
    /// Checks run without sound.
    quiet: bool,
    /// Zero hears the Mix, others one separate track.
    heard: usize,
    /// The edit before a drag, which becomes one undo step.
    before: Option<Edit>,
    /// Open the folder with the copies for TikTok.
    show_posts: bool,
    /// The file that was opened, which can be a finished video.
    opened: Option<PathBuf>,
    swap: Option<save::Swap>,
    /// Export was pressed, or Save. The app asks when a game is open.
    pub asked: Option<bool>,
    /// The same, and the game to ask about.
    pub sure: Option<(bool, String)>,
    /// The user's own looks, read again whenever their menu opens.
    presets: Vec<presets::Preset>,
    /// The name being typed for a new one.
    pub naming: Option<String>,
    /// Another clip was on the screen, so this one has to be drawn again.
    pub peeked: bool,
    note: String,
    page: Page,
    /// The section on screen, when it came and from which side.
    turned: (Page, f64, f32),
    /// Suggested places, in time order.
    moments: Vec<moments::Moment>,
    /// The kept area while it is dragged.
    panning: bool,
    flow: flow::Flow,
    /// The grade in the preview.
    pub shown: grade::Shown,
    /// The original colours show while Compare is held.
    comparing: bool,
    /// Styles, light or wheels, when there is no room for all of them.
    part: usize,
    still: Option<Receiver<Result<(PathBuf, ColorImage), ()>>>,
    pub queue: export::Queue,
    sending: Sending,
    /// Speed, zoom, start and volumes that were copied from a piece.
    style: Option<edit::Shot>,
    adding: Option<line::Adding>,
    adder: worker::Worker,
    /// A player of the changed timeline, until it shows the same picture.
    coming: Option<player::Player>,
    converting: Option<line::Converting>,
    /// What converting says, and what cannot be converted.
    progress: String,
    /// A timeline of which a clip was converted just now.
    stale: Option<PathBuf>,
    unfit: Vec<PathBuf>,
    bright: bright::Bright,
    /// Its index is being read, before the player opens it.
    priming: Option<Receiver<bool>>,
    /// Clips of the chosen timeline that are not where they were.
    lost: Vec<usize>,
    /// The timelines in the open menu: file, title and what it holds.
    lines: Vec<(PathBuf, String, String)>,
    /// Clips being picked to add, in order.
    pub choosing: Option<library::Chooser>,
    /// The Library's folder, for videos that start here.
    pub root: PathBuf,
    /// Seconds into the chosen clip, noted during capture.
    pub bookmarks: Vec<f64>,
    /// New clips get their inputs.
    pub saves_inputs: bool,
    /// The window that owns file pickers.
    pub owner: usize,
}

/// A layer's place on the timeline, in edit frames.
struct Bar {
    layer: usize,
    row: usize,
    at: [i64; 2],
}
fn tuned<'a>(tunes: &'a [tune::Tune], file: &Path) -> Option<&'a tune::Tune> {
    tunes.iter().find(|t| t.file == file)
}
/// The songs with an end of their own where their file stops before the video.
fn fitted(edit: &Edit, tunes: &[tune::Tune], fps: u32) -> Vec<edit::Song> {
    let all = edit.pace(fps).length() as f32;
    let one = |song: &edit::Song| {
        let mut song = song.clone();
        if let Some(tune) = tuned(tunes, &song.file) {
            let left = (tune.seconds() - song.from).max(0.1);
            if song.at + left < all && (song.long <= 0. || song.long > left) {
                song.long = left;
            }
        }
        song
    };
    edit.look.songs.iter().map(one).collect()
}
/// Where each song is heard, in seconds of the finished video, and its row.
/// Those that play at the same time get another row.
fn staves(edit: &Edit, tunes: &[tune::Tune], all: f64) -> Vec<(usize, [f64; 2])> {
    let mut rows: Vec<Vec<[f64; 2]>> = vec![];
    (edit.look.songs.iter())
        .map(|song| {
            let from = f64::from(song.at).min(all);
            let mut to = song.end(all);
            if let Some(tune) = tuned(tunes, &song.file) {
                to = to.min(from + f64::from(tune.seconds() - song.from).max(0.1));
            }
            let at = [from, to.max(from)];
            let free = |row: &Vec<[f64; 2]>| row.iter().all(|b| b[1] <= at[0] || at[1] <= b[0]);
            let row = rows.iter().position(free).unwrap_or(rows.len()).min(2);
            if row == rows.len() {
                rows.push(vec![]);
            }
            rows[row].push(at);
            (row, at)
        })
        .collect()
}
/// The nearest place that one of these ends could rest on after moving `by`:
/// what is still missing, and where that is.
fn hold(ends: &[f64], by: f64, holds: &[f64], reach: f64) -> Option<(f64, f64)> {
    (ends.iter())
        .flat_map(|end| holds.iter().map(move |h| (h - end - by, *h)))
        .filter(|(gap, _)| gap.abs() <= reach)
        .min_by(|a, b| a.0.abs().total_cmp(&b.0.abs()))
}
/// Rows for the layers. Those that show at the same time get another row.
fn stacked(edit: &Edit) -> Vec<Bar> {
    let mut ends: Vec<i64> = vec![];
    let mut bars = vec![];
    for (layer, l) in edit.look.layers.iter().enumerate() {
        let Some(at) = edit::seen(edit.spans.iter().copied(), [l.from, l.to]) else {
            continue;
        };
        let free = bars
            .iter()
            .fold(vec![true; ends.len().min(3)], |mut free, b: &Bar| {
                free[b.row] &= b.at[1] <= at[0] || at[1] <= b.at[0];
                free
            });
        let row = free.iter().position(|f| *f).unwrap_or(ends.len()).min(2);
        if row == ends.len() {
            ends.push(at[1]);
        }
        bars.push(Bar { layer, row, at });
    }
    bars
}
fn bar(painter: &Painter, r: Rect, lit: bool) {
    painter.rect(
        r,
        7,
        Color32::from_white_alpha(if lit { 34 } else { 15 }),
        Stroke::new(1_f32, Color32::from_white_alpha(if lit { 190 } else { 60 })),
        StrokeKind::Inside,
    );
}
/// A piece's length with whatever makes it special.
fn told(edit: &Edit, piece: usize, mut length: String) -> String {
    if edit.share {
        let shot = edit.shot(piece);
        match shot.enter {
            Enter::Cut => {}
            Enter::Black => length = format!("◐ {length}"),
            Enter::White => length = format!("○ {length}"),
            Enter::Blend => length = format!("~ {length}"),
        }
        if shot.speed != 100 {
            length += &format!("  ·  {}%", shot.speed);
        }
        if shot.zoom != 100 {
            length += &format!("  ·  {:.1}×", shot.zoom as f32 / 100.);
        }
        if shot.hold > 0 {
            length = format!("Held {:.1} s  ·  {length}", shot.still());
        }
    }
    length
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
    if strip::is(path) {
        return line::read(path);
    }
    let streams = work::mp4::read(path).ok()?;
    let (video, sounds) = streams.split_first()?;
    let fps = video.fps()?;
    if video.codec != "avc1" || !video.recorded() || video.reordered || !work::RATES.contains(&fps)
    {
        return None;
    }
    let mut names = vec![];
    let mut tracks = vec![];
    for (i, sound) in sounds.iter().enumerate() {
        let name = sound.name.as_str();
        if sound.video || !(TRACKS.contains(&name) || (i == 0 && name == "Mix")) {
            return None;
        }
        if name != "Mix" {
            names.push(name.to_owned());
            tracks.push(listen::Source {
                stream: i as u32,
                padding: sound.lead as u32,
            });
        }
    }
    let frames = video.packets.len() as i64;
    let keys: Vec<i64> = (0..frames)
        .filter(|i| video.packets[*i as usize].key)
        .collect();
    (frames > 0 && keys.first() == Some(&0)).then_some(Clip {
        fps: fps as u32,
        frame: video.frame(),
        frames,
        keys,
        names,
        streams: tracks,
        reels: vec![],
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
        .map(|n| {
            if game && (n == "Discord" || n == "Media") {
                0.5
            } else {
                1.
            }
        })
        .collect()
}
/// Ask the exporter how loud each track is in the recorded Mix.
fn weights(path: &Path, names: &[String], stop: &AtomicBool) -> Option<Vec<f32>> {
    use windows_sys::Win32::System::Threading::{BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW};
    let own = join::own_program().ok()?;
    let mut child = Command::new(own)
        .creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS)
        .args(["--work", "weights"])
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
/// The waveforms and levels of a recording, kept or read now.
fn listened(home: &Path, path: &Path, stop: &AtomicBool) -> Option<(Kept, Vec<Vec<u8>>)> {
    let (id, _) = identity(path)?;
    if let Some(found) = kept(home, &id) {
        return Some(found);
    }
    let clip = inspect(path)?;
    let waves = (clip.streams.iter())
        .map(|s| waveform(path, s.stream, stop))
        .collect::<Option<Vec<_>>>()?;
    let weights = match clip.names.len() {
        0 | 1 => usual_weights(&clip.names),
        _ => weights(path, &clip.names, stop)?,
    };
    let found = Kept {
        id,
        clip,
        weights,
        waves: waves.iter().map(Vec::len).collect(),
    };
    // Only saves time later.
    let _ = keep(home, &found, &waves);
    Some((found, waves))
}
pub(super) fn identity(path: &Path) -> Option<(String, u64)> {
    if strip::is(path) {
        // Clips can be added to it, but it stays the same timeline.
        let size = |p: &strip::Part| p.path.metadata().map_or(0, |m| m.len());
        let bytes = strip::Strip::open(path)?.parts.iter().map(size).sum();
        let name = path.file_name()?.to_string_lossy();
        return Some((format!("{name}:timeline:0"), bytes));
    }
    let data = path.metadata().ok()?;
    let time = data.modified().ok()?;
    let time = time.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
    let name = path.file_name()?.to_string_lossy();
    Some((format!("{name}:{}:{time}", data.len()), data.len()))
}
/// A stable file name for an edit (64-bit FNV-1a).
pub(super) fn file_name(id: &str) -> String {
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
        let mut own = Self {
            queue: export::Queue::load(home.join("exports.json")),
            adding: None,
            home,
            ..Self::default()
        };
        if let Some((path, title)) = chosen {
            own.choose_clip(path, title);
        }
        own
    }
    /// Take this clip, or the one that a finished video was made from.
    fn choose_clip(&mut self, path: PathBuf, title: String) {
        self.origin = None;
        self.opened = Some(path.clone());
        self.unable = "Studio opens unchanged Vesper recordings for now.";
        // An exported clip can have an edit of its own by now.
        let own = identity(&path).is_some_and(|(id, _)| self.home.join(file_name(&id)).is_file());
        let found = match own {
            true => origin::Found::Unknown,
            false => origin::find(&self.home, &path),
        };
        let source = match found {
            origin::Found::Here(origin) => {
                let source = origin.source.clone();
                self.origin = Some(origin);
                source
            }
            origin::Found::Gone => {
                self.unable = "The clip behind this video is gone, and its edits with it.";
                path
            }
            origin::Found::Unknown => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                if name.starts_with("Share-") || name.starts_with("Vertical-") {
                    self.unable = "The edits of this video were not kept. Open its clip instead.";
                }
                path
            }
        };
        self.chosen = Some((source, title));
    }
    /// Keep edits somewhere else, for review runs.
    pub fn move_home(&mut self, home: PathBuf) {
        self.home = home;
    }
    pub fn open(&mut self, path: PathBuf, title: String) {
        self.close();
        self.project = None;
        self.parked = None;
        self.view = (0., 0.);
        self.heard = 0;
        self.pick = Pick::Nothing;
        self.deaf.clear();
        self.moments.clear();
        self.note.clear();
        let last = (path, title);
        if !self.home.as_os_str().is_empty() {
            // Only a shortcut back to this clip, so a failure is harmless.
            let _ = library::store(&self.home.join("last.json"), &last);
        }
        self.choose_clip(last.0, last.1);
        self.look_for_clips();
        self.parked = (self.chosen.as_ref())
            .filter(|_| self.lost.is_empty())
            .map(|(path, _)| player::Parked::fresh(path.clone()));
    }
    /// Release the decoder and waveforms. The edit and playhead stay.
    pub fn close(&mut self) {
        self.finish();
        self.scrub = None;
        self.sound = None;
        self.choosing = None;
        if std::mem::take(&mut self.plain)
            && let Some(movie) = &mut self.movie
        {
            // Try the mixer again next time.
            movie.silence();
        }
        self.spare = None;
        self.coming = None;
        if let Some(movie) = self.movie.take() {
            self.parked = Some(movie.park());
        }
        if let (Some(parked), Some((path, _))) = (self.parked.take(), &self.chosen) {
            self.parked = Some(parked.of(path.clone()));
        }
        self.stop.store(true, Ordering::Relaxed);
        self.loading = None;
        self.waves = vec![];
        self.tunes = vec![];
        self.tuning = None;
        self.faces = vec![];
        self.overlay = overlay::Overlay::default();
        self.camera = overlay::Camera::default();
        self.shift = None;
    }
    /// Reopen the clip when the page is visible again.
    fn wake(&mut self, ctx: &Context) {
        if self.parked.is_some() && !self.primed(ctx) {
            return;
        }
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
        let known = self
            .project
            .as_ref()
            .map(|p| (p.clip.clone(), p.weights.clone()));
        let home = self.home.clone();
        let (tx, rx) = mpsc::channel();
        self.loading = Some(rx);
        self.stop = Arc::default();
        let stop = self.stop.clone();
        let ctx = ctx.clone();
        self.worker.run(move || {
            let send = |message| {
                let _ = tx.send(message);
                ctx.request_repaint();
            };
            if strip::is(&path) {
                if known.is_none() {
                    send(Loaded::Clip(inspect(&path)));
                }
                return line::sounds(&home, &path, &stop, &send);
            }
            let id = identity(&path).map(|(id, _)| id);
            let fresh = known.is_none();
            if let Some((found, waves)) = id.as_ref().and_then(|id| kept(&home, id)) {
                if fresh {
                    send(Loaded::Clip(Some(found.clip)));
                }
                for (i, wave) in waves.into_iter().enumerate() {
                    send(Loaded::Wave(i, wave));
                }
                send(Loaded::Weights(found.weights));
                return;
            }
            let (clip, measured) = match known {
                Some((clip, (levels, measured))) => (clip, measured.then_some(levels)),
                None => {
                    let clip = inspect(&path);
                    send(Loaded::Clip(clip.clone()));
                    let Some(clip) = clip else {
                        return;
                    };
                    (clip, None)
                }
            };
            let mut waves = vec![];
            for (i, source) in clip.streams.iter().enumerate() {
                let Some(wave) = waveform(&path, source.stream, &stop) else {
                    return;
                };
                waves.push(wave.clone());
                send(Loaded::Wave(i, wave));
            }
            let levels = match measured {
                Some(levels) => Some(levels),
                // A single track has no Mix.
                None if clip.names.len() < 2 => Some(usual_weights(&clip.names)),
                None => weights(&path, &clip.names, &stop),
            };
            let (Some(id), Some(levels)) = (id, levels) else {
                return;
            };
            send(Loaded::Weights(levels.clone()));
            if !home.as_os_str().is_empty() {
                let found = Kept {
                    id,
                    clip,
                    weights: levels,
                    waves: waves.iter().map(Vec::len).collect(),
                };
                // Only saves time later.
                let _ = keep(&home, &found, &waves);
            }
        });
    }
    fn receive(&mut self) {
        while let Some(message) = self.loading.as_ref().and_then(|rx| rx.try_recv().ok()) {
            match message {
                Loaded::Wave(i, wave) => {
                    self.waves.resize(self.waves.len().max(i + 1), vec![]);
                    self.waves[i] = wave;
                    if let Some(p) = &self.project
                        && self.waves.len() == p.clip.names.len()
                    {
                        self.moments = moments::find(&p.clip.names, &self.waves, MOST_MOMENTS);
                        self.moments.sort_by(|a, b| a.at.total_cmp(&b.at));
                    }
                }
                Loaded::Weights(found) => {
                    if let Some(p) = &mut self.project {
                        p.weights = (found, true);
                    }
                }
                Loaded::Clip(None) => {
                    self.note = self.unable.into();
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
        self.know(&path);
        // A timeline can have got clips with other tracks since.
        let suited = |edit: Edit| match clip.reels.is_empty() {
            true => edit.upgraded(),
            false => edit.renamed(&clip.names),
        };
        let mut origin = self.origin.take();
        if let Some(o) = &mut origin {
            o.edit = suited(o.edit.clone());
        }
        let origin = origin.filter(|o| o.edit.fits(clip.frames, &clip.names));
        let key = (origin.as_ref()).map_or(id.clone(), |o| origin::key(&o.video));
        let first = origin.map(|o| o.edit.upgraded());
        let mut edit = library::read::<Saved>(&self.home.join(file_name(&key)))
            .filter(|s| s.clip == id)
            .map(|s| suited(s.edit))
            .filter(|e| e.fits(clip.frames, &clip.names))
            .or_else(|| first.clone())
            .unwrap_or_else(|| {
                // A new edit starts with the bookmarks made while playing.
                let mut edit = Edit::new(clip.frames, &clip.names);
                if clip.frame.lines > 1080 {
                    // Recorded finer, so shared finer.
                    edit.look.height = clip.frame.lines;
                }
                if clip.frame.upright {
                    // A finished video keeps that, unless another is chosen.
                    edit.look.shape = "tall".into();
                }
                let frame = |at: &f64| (at * f64::from(clip.fps)).round() as i64;
                edit.markers = (self.bookmarks.iter().map(frame))
                    .filter(|f| (0..clip.frames).contains(f))
                    .collect();
                edit.markers.dedup();
                if self.pressed.is_some() {
                    edit.share = true;
                    edit.look.keys = Some(self.usual_place());
                }
                if self.filmed.is_some() {
                    edit.share = true;
                    edit.look.cam = Some(self.usual_camera());
                }
                edit
            });
        // The clip may have become a longer one with a file of its own.
        let settle = |edit: &mut Edit| {
            (edit.look.upright, edit.look.lines) = (clip.frame.upright, clip.frame.lines);
            for cutout in &mut edit.look.cutouts {
                cutout.upright = clip.frame.upright;
            }
            edit.look.keys = (edit.look.keys.take().zip(self.pressed.clone()))
                .map(|(place, file)| inputs::Place { file, ..place });
            edit.look.cam = (edit.look.cam.take().zip(self.filmed.clone()))
                .map(|(place, file)| webcam::Place { file, ..place });
        };
        settle(&mut edit);
        let mut undo = vec![];
        if let Some(mut first) = first {
            settle(&mut first);
            self.note = "Opened with its edits. An export becomes a new video.".into();
            if first != edit {
                // Changed since. Undo goes back to what the video shows.
                undo.push(first);
            }
        }
        if let Some(movie) = &mut self.movie {
            movie.show_frame(edit.spans[0][0]);
        }
        self.project = Some(Project {
            path,
            title,
            id,
            key,
            bytes,
            weights: (usual_weights(&clip.names), false),
            clip,
            edit,
            undo,
            redo: vec![],
        });
    }
    /// What lies beside a clip.
    fn know(&mut self, path: &Path) {
        self.pressed = inputs::file(&details::notes_file(), path)
            .filter(|file| inputs::Track::open(file).is_some());
        self.lit = webcam::file(&details::notes_file(), webcam::Kind::Light, path)
            .is_some_and(|file| webcam::Track::open(&file).is_some());
        self.filmed = webcam::file(&details::notes_file(), webcam::Kind::Webcam, path)
            .filter(|file| webcam::Track::open(file).is_some());
    }
    /// A clip became part of a timeline, which has files of its own for them.
    fn settle_files(&mut self) {
        let (pressed, filmed) = (self.pressed.clone(), self.filmed.clone());
        let Some(p) = &mut self.project else {
            return;
        };
        for edit in (p.undo.iter_mut().chain(&mut p.redo)).chain([&mut p.edit]) {
            edit.look.keys = (edit.look.keys.take().zip(pressed.clone()))
                .map(|(place, file)| inputs::Place { file, ..place });
            edit.look.cam = (edit.look.cam.take().zip(filmed.clone()))
                .map(|(place, file)| webcam::Place { file, ..place });
        }
    }
    /// Where the input overlay was put last, for this clip.
    fn usual_place(&self) -> inputs::Place {
        let last = library::read::<inputs::Place>(&self.home.join("inputs.json"));
        let mut place = last.unwrap_or_default();
        place.file = self.pressed.clone().unwrap_or_default();
        if place.fits() {
            return place;
        }
        inputs::Place {
            file: place.file,
            ..Default::default()
        }
    }
    /// Where the webcam was put last, for this clip.
    fn usual_camera(&self) -> webcam::Place {
        let last = library::read::<webcam::Place>(&self.home.join("webcam.json"));
        let file = self.filmed.clone().unwrap_or_default();
        let wide = webcam::Track::open(&file).map_or(16. / 9., |t| t.wide);
        let mut place = last.unwrap_or_default();
        (place.file, place.wide) = (file.clone(), wide);
        if place.fits() {
            return place;
        }
        webcam::Place {
            file,
            wide,
            ..Default::default()
        }
    }
    /// Keep the sound on the edit's levels and on the picture's clock.
    fn listen(&mut self) {
        let (Some(p), Some(movie)) = (&self.project, &mut self.movie) else {
            return;
        };
        let song = p.edit.share && !p.edit.look.songs.is_empty();
        if self.plain || self.quiet || p.clip.names.is_empty() && !song {
            return;
        }
        if self.sound.is_none() {
            movie.silence();
            let one = [listen::Reel {
                path: p.path.clone(),
                end: p.clip.frames,
                streams: p.clip.streams.clone(),
            }];
            let reels = match p.clip.reels.is_empty() {
                true => &one[..],
                false => &p.clip.reels,
            };
            self.sound = listen::Listener::start(reels, p.clip.fps, &mut self.speaker);
        }
        match &mut self.sound {
            Some(sound) if !sound.failed() => {
                let current = self.here.filter(|i| *i < p.edit.spans.len());
                let gains = p.edit.gains(&p.weights.0, self.heard);
                sound.plan(&p.edit, p.clip.fps, gains, current.unwrap_or(0));
                let fitted = fitted(&p.edit, &self.tunes, p.clip.fps);
                let songs = fitted.iter().filter(|_| song && self.heard == 0);
                let tapes: Vec<_> = songs
                    .filter_map(|s| Some((s, &*tuned(&self.tunes, &s.file)?.tape)))
                    .collect();
                sound.sing(&p.edit, p.clip.fps, &tapes);
                let still = (self.frozen).map_or(0., |(_, until)| {
                    until
                        .saturating_duration_since(Instant::now())
                        .as_secs_f64()
                });
                sound.follow(movie.clock(), movie.rolling(), still);
            }
            _ => {
                self.sound = None;
                self.plain = true;
                movie.unsilence();
            }
        }
    }
    /// Decode the edit's songs that are not ready yet, one after another.
    fn compose(&mut self, ctx: &Context) {
        if let Some((file, rx)) = &self.tuning
            && let Ok(tune) = rx.try_recv()
        {
            if let Some(tune) = tune {
                self.tunes.push(tune);
            } else {
                let name = file.file_name().unwrap_or_default().to_string_lossy();
                self.note = format!("{} cannot be read", recorder::short(&name, 20));
                self.deaf.push(file.clone());
            }
            self.tuning = None;
        }
        let project = self.project.as_ref().filter(|p| p.edit.share);
        let songs = project.map_or(&[][..], |p| &p.edit.look.songs);
        (self.tunes).retain(|t| songs.iter().any(|s| s.file == t.file));
        let next = (songs.iter().map(|s| &s.file))
            .find(|f| tuned(&self.tunes, f).is_none() && !self.deaf.contains(f));
        let Some(file) = next.filter(|_| self.tuning.is_none()).cloned() else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        self.tuning = Some((file.clone(), rx));
        let home = self.home.clone();
        let (stop, ctx) = (self.stop.clone(), ctx.clone());
        self.composer.run(move || {
            let _ = tx.send(tune::Tune::load(&file, &home, &stop));
            ctx.request_repaint();
        });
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
        if library::store(&self.home.join(file_name(&p.key)), &saved).is_err() {
            self.note = "Could not save this edit".into();
        }
        // The next clip starts with the overlay in the same place.
        if let Some(place) = &p.edit.look.keys {
            let _ = library::store(&self.home.join("inputs.json"), place);
        }
        if let Some(place) = &p.edit.look.cam {
            let _ = library::store(&self.home.join("webcam.json"), place);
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
        self.shift = None;
        self.carry = None;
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
        let at = p.edit.place_in(source, self.here);
        self.save();
        self.go(at as i64);
    }
    /// The preview of another clip used the same textures.
    pub fn look_again(&mut self) {
        if let Some(movie) = &mut self.movie {
            movie.redraw();
        }
    }
    /// The playhead in edit frames.
    fn position(&self) -> f64 {
        let (Some(p), Some(movie)) = (&self.project, &self.movie) else {
            return 0.;
        };
        let last = (p.edit.len() - 1) as f64;
        (p.edit.place_in(movie.head(), self.here)).clamp(0., last)
    }
    fn go(&mut self, at: i64) {
        if let (Some(p), Some(movie)) = (&self.project, &mut self.movie) {
            let (piece, frame) = p.edit.source(at);
            movie.show_frame(frame);
            self.here = Some(piece);
        }
        self.on = None;
        self.blending = None;
        self.frozen = None;
    }
    /// Playing, or waiting on a frame that stands still.
    fn playing(&self) -> bool {
        self.frozen.is_some() || self.movie.as_ref().is_some_and(|m| m.playing())
    }
    /// Seconds that playback still waits on the frame it shows.
    fn waiting(&self) -> f64 {
        self.frozen.map_or(0., |(_, until)| {
            until
                .saturating_duration_since(Instant::now())
                .as_secs_f64()
        })
    }
    /// Stand still on the first frame of a piece, as the edit says.
    fn freeze(&mut self, piece: usize) {
        if let (Some(p), Some(movie)) = (&self.project, &mut self.movie) {
            movie.pause();
            movie.show_frame(p.edit.spans[piece][0]);
            let still = Duration::from_secs_f64(p.edit.still(piece));
            self.frozen = Some((piece, Instant::now() + still));
            self.blending = None;
            (self.on, self.here) = (Some(piece), Some(piece));
        }
    }
    fn toggle(&mut self) {
        self.on = None;
        self.blending = None;
        if self.frozen.take().is_some() {
            return;
        }
        let at = self.position() as i64;
        if let (Some(p), Some(movie)) = (&self.project, &self.movie)
            && !movie.playing()
        {
            let at = if at >= p.edit.len() - 1 { 0 } else { at };
            let (piece, frame) = p.edit.source(at);
            if frame == p.edit.spans[piece][0] && p.edit.still(piece) > 0. {
                self.freeze(piece);
                return;
            }
        }
        if let (Some(p), Some(movie)) = (&self.project, &mut self.movie) {
            if movie.playing() {
                movie.pause();
            } else {
                // Start again from the end, and never inside a removed part.
                let at = if at >= p.edit.len() - 1 { 0 } else { at };
                let (piece, frame) = p.edit.source(at);
                self.here = Some(piece);
                movie.play_from(frame);
            }
        }
    }
    /// The piece under the playhead.
    fn piece(&self) -> usize {
        let at = self.position() as i64;
        self.project.as_ref().map_or(0, |p| p.edit.source(at).0)
    }
    /// Move the playhead by edit frames, across cuts.
    fn nudge(&mut self, by: i64, pause: bool) {
        let at = self.position() as i64;
        if pause {
            self.pause();
        }
        self.go(at + by);
    }
    /// Jump over removed parts while playing.
    fn follow(&mut self) {
        let piece = self.piece();
        if let (Some(p), Some(movie)) = (&self.project, &mut self.movie) {
            movie.pace(p.edit.speed(piece));
        }
        if let Some((piece, until)) = self.frozen {
            let first = (self.project.as_ref()).and_then(|p| p.edit.spans.get(piece));
            let first = first.map(|s| s[0]);
            if Instant::now() >= until || first.is_none() {
                self.frozen = None;
                if let (Some(first), Some(movie)) = (first, &mut self.movie) {
                    movie.play_from(first);
                }
            }
            return;
        }
        // A piece that goes on from the last one can stand still too. Stop on
        // the frame before it, which looks the same.
        if let (Some(p), Some(movie), Some(on)) = (&self.project, &self.movie, self.on)
            && movie.rolling()
            && on + 1 < p.edit.spans.len()
            && p.edit.joins(on + 1)
            && p.edit.still(on + 1) > 0.
            && movie.head() >= p.edit.spans[on][1] as f64 - 1.5
        {
            self.freeze(on + 1);
            return;
        }
        if let (Some(p), Some(movie)) = (&self.project, &mut self.movie)
            && movie.rolling()
        {
            let head = movie.head() as i64;
            let spans = &p.edit.spans;
            let here = p.edit.holder_in(head, self.on.or(self.here));
            // Playing on from the end of a piece leads to the next one on the
            // timeline, whatever the recording shows there.
            let second = i64::from(p.clip.fps);
            let over = (self.on).filter(|&i| here != Some(i)).filter(|&i| {
                spans
                    .get(i)
                    .is_some_and(|s| (s[1]..s[1] + second).contains(&head))
            });
            let next = match (over, here) {
                (Some(i), _) => Some(i + 1),
                (None, Some(i)) => {
                    (self.on, self.here) = (Some(i), Some(i));
                    return;
                }
                (None, None) => (0..spans.len())
                    .filter(|&i| spans[i][0] > head)
                    .min_by_key(|&i| spans[i][0]),
            };
            if let Some(next) = next.filter(|&i| i < spans.len()) {
                // The next piece can begin earlier and still hold this frame.
                let flows = here == Some(next) && (over.is_none() || p.edit.joins(next));
                if !flows && p.edit.still(next) > 0. {
                    self.freeze(next);
                    return;
                }
                if !flows {
                    let first = spans[next][0];
                    let ready = |m: &player::Player| m.resting() == Some(first);
                    if let Some(spare) = self.spare.as_mut().filter(|m| ready(m)) {
                        spare.relieve(movie, first);
                        std::mem::swap(spare, movie);
                    }
                    let blend = p.edit.share && p.edit.shot(next).enter == Enter::Blend;
                    self.blending = blend.then_some(next);
                    movie.keep = blend;
                    if movie.head() as i64 != first || !movie.playing() {
                        movie.show_frame(first);
                    }
                }
                (self.on, self.here) = (Some(next), Some(next));
            } else {
                movie.pause();
                let (piece, frame) = p.edit.source(p.edit.len() - 1);
                movie.show_frame(frame);
                (self.on, self.here) = (None, Some(piece));
            }
        }
    }
    /// Get the start of the next piece ready before playback reaches it.
    fn prepare(&mut self) {
        let (Some(p), Some(movie)) = (&self.project, &self.movie) else {
            return;
        };
        // An undo can leave fewer pieces than there were.
        let on = self.on.filter(|i| *i < p.edit.spans.len());
        let next = on.map_or(0, |i| i + 1);
        let cut = on.is_some_and(|i| {
            let [_, end] = p.edit.spans[i];
            let left = (end as f64 - movie.head()) / f64::from(p.clip.fps) / p.edit.speed(i);
            next < p.edit.spans.len() && !p.edit.joins(next) && left < AHEAD
        });
        if !movie.playing() || self.plain {
            self.spare = None;
        } else if cut {
            let first = p.edit.spans[next][0];
            if self.spare.is_none() {
                self.spare = movie.park().wake();
            }
            if let Some(spare) = &mut self.spare {
                spare.wait_at(first);
                spare.pace(p.edit.speed(next));
            }
        }
    }
    /// Let the waiting player load and seek. It draws nothing.
    pub fn warm(&mut self) {
        self.turn_over();
        if let Some(spare) = &mut self.spare {
            spare.advance(None);
            if spare.failed() {
                self.spare = None;
            }
        }
    }
    /// Give the piece under the playhead another place.
    fn carry_by(&mut self, by: isize) {
        let from = self.piece();
        let Some(to) = from.checked_add_signed(by) else {
            return;
        };
        self.rearrange(from, to);
    }
    /// The picture stays, so the playhead moves along with its piece.
    fn rearrange(&mut self, from: usize, to: usize) {
        self.finish();
        let head = self.movie.as_ref().map(|m| m.head());
        self.touch(|e| {
            e.carry(from, to);
        });
        self.finish();
        if let (Some(p), Some(head)) = (&self.project, head) {
            let at = p.edit.place_in(head, Some(to)) as i64;
            self.go(at);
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
        if let Some(rx) = &self.still
            && let Ok(result) = rx.try_recv()
        {
            self.still = None;
            self.note = match result {
                Ok((_, picture)) => {
                    ctx.copy_image(picture);
                    "Frame saved and copied".into()
                }
                Err(()) => "Could not save this frame".into(),
            };
        }
        if self.swap.is_some() {
            // Its files change places. Nothing may open them meanwhile.
            return;
        }
        self.wake(ctx);
        self.receive();
        self.added(ctx);
        self.convert(ctx);
        self.compose(ctx);
        self.follow();
        self.prepare();
        self.listen();
    }
    /// How much of a blend is on screen now.
    pub fn veil(&self) -> f32 {
        self.movie.as_ref().map_or(0., |m| m.veil)
    }
    /// The project, once ready, for review renders.
    pub fn review(&mut self) -> bool {
        let ready = self.project.as_ref().is_some_and(|p| {
            self.waves.len() == p.clip.names.len() && self.waves.iter().all(|w| !w.is_empty())
        });
        if ready && self.project.as_ref().unwrap().undo.is_empty() {
            // Always the same edit, also when the last one was saved.
            let frames = self.project.as_ref().unwrap().clip.frames;
            self.change(|e| {
                e.set_spans(vec![[0, frames]]);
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
    /// Show one of the pages for review renders.
    pub fn pose(&mut self, name: &str) {
        if name == "Studio-presets" {
            self.pose_presets();
        }
        let page = match name {
            "Studio-format" | "Studio-vertical" | "Studio-bright" | "Studio-presets" => Page::Share,
            "Studio-look" => Page::Picture,
            "Studio-colour" => Page::Color,
            "Studio-layers" | "Studio-song" | "Studio-inputs" | "Studio-pad" | "Studio-webcam"
            | "Studio-cutout" | "Studio-aim" => Page::Layers,
            "Studio-piece" => Page::Picture,
            _ => return,
        };
        if name == "Studio-bright" {
            self.page = page;
            self.touch(|e| {
                e.share = true;
                e.look.shape = "wide".into();
                (e.look.hdr, e.look.av1, e.look.lift.own) = (true, false, true);
            });
            return;
        }
        if name == "Studio-inputs" || name == "Studio-pad" {
            let file = self.home.join(format!("{name}.json"));
            if self.pressed.as_ref() == Some(&file) {
                return;
            }
            overlay::demo(&file, name == "Studio-pad");
            self.pressed = Some(file.clone());
            self.pick = Pick::Inputs;
            self.touch(|e| {
                e.share = true;
                e.look.shape = "wide".into();
                e.look.layers.clear();
                e.look.keys = Some(inputs::Place {
                    file,
                    size: 38.,
                    x: 22.,
                    y: 78.,
                    ..Default::default()
                });
            });
            self.page = page;
            return;
        }
        if name == "Studio-cutout" || name == "Studio-aim" {
            self.aiming = name == "Studio-aim";
            self.pick = Pick::Cutout(0);
            self.page = Page::Layers;
            self.touch(|e| {
                e.share = true;
                e.look.shape = "tall".into();
                (e.look.keys, e.look.cam) = (None, None);
                e.look.layers.clear();
                e.look.cutouts = vec![edit::Cutout {
                    area: [0.4, 0., 0.2, 0.09],
                    size: 40.,
                    ..Default::default()
                }];
            });
            return;
        }
        if name == "Studio-webcam" {
            // `VESPER_REVIEW_WEBCAM` is a video that stands in for a camera.
            let video = std::env::var_os("VESPER_REVIEW_WEBCAM").map(PathBuf::from);
            let file = self.home.join(format!("{name}.json"));
            let Some(video) = video.filter(|_| self.filmed.as_ref() != Some(&file)) else {
                return;
            };
            let part = webcam::Part {
                file: video,
                at: 0.,
                from: 0.,
                to: 3600.,
            };
            let track = webcam::Track {
                clip: PathBuf::new(),
                wide: 16. / 9.,
                white: 0.,
                parts: vec![part],
            };
            let _ = library::store(&file, &track);
            self.filmed = Some(file.clone());
            self.pick = Pick::Webcam;
            self.touch(|e| {
                e.share = true;
                e.look.layers.clear();
                e.look.cam = Some(webcam::Place {
                    file,
                    size: 30.,
                    x: 98.,
                    y: 4.,
                    ..Default::default()
                });
            });
            self.page = page;
            return;
        }
        if page == self.page && name != "Studio-vertical" && name != "Studio-song" {
            return;
        }
        self.single = name == "Studio-piece";
        if name == "Studio-song" || self.single {
            let file = std::env::var_os("VESPER_REVIEW_SONG").map(PathBuf::from);
            self.touch(|e| {
                e.look.shape = "wide".into();
                e.look.songs = file.map(edit::Song::new).into_iter().collect();
                if let Some(first) = e.look.songs.first().cloned() {
                    // Two more, one of them short.
                    for (at, long) in [(6., 9.), (22., 0.)] {
                        e.look.songs.push(edit::Song {
                            at,
                            long,
                            ..first.clone()
                        });
                    }
                }
            });
            self.pick = Pick::Song(0);
            self.page = page;
            return;
        }
        self.page = page;
        self.touch(|e| {
            e.share = true;
            e.look.shape = match name {
                "Studio-look" => "square",
                "Studio-colour" => "wide",
                _ => "tall",
            }
            .into();
            if name == "Studio-colour" {
                e.look.grade = grade::style("Cinema");
            }
            e.look.blurred = name == "Studio-vertical";
            e.look.megabytes = 10;
            if name == "Studio-vertical" {
                (e.look.megabytes, e.look.rate) = (0, 120);
                (e.look.hdr, e.look.post) = (false, true);
                if e.look.upright {
                    // The one of these shapes with soft edges.
                    e.look.shape = "wide".into();
                }
            }
            e.look.layers.clear();
            if name != "Studio-format" {
                e.look.layers.push(Layer {
                    text: "Wait for the last one".into(),
                    ..Layer::default()
                });
            }
            if name == "Studio-layers" {
                let frames = e.spans[0][1];
                e.look.layers.push(Layer {
                    text: "Clutch".into(),
                    font: 2,
                    color: 1,
                    size: 14.,
                    y: 18.,
                    to: frames,
                    ..Layer::default()
                });
                e.shot_mut(0).speed = 50;
                e.shot_mut(1).zoom = 150;
            }
        });
        if name == "Studio-layers" {
            self.pick = Pick::Layer(1);
        }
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
                    if std::env::var_os("VESPER_REVIEW_ORDER").is_some() {
                        // The piece after the first in the recording comes last,
                        // so an overrun would show it too early.
                        e.set_spans(vec![[610, 760], [130, 190], [190, 250], [760, 800]]);
                        e.carry(3, 1);
                        e.carry(3, 2);
                    }
                    if !e.sounds.is_empty() {
                        e.set_fade(0, 0, false, 40);
                        e.set_fade(1, 0, true, 60);
                    }
                    e.copy = false;
                    e.share = std::env::var_os("VESPER_REVIEW_BLEND").is_some();
                    if e.share {
                        e.look = Default::default();
                        e.shot_mut(1).enter = Enter::Blend;
                    }
                    if std::env::var_os("VESPER_REVIEW_AGAIN").is_some() {
                        e.look = Default::default();
                        e.again(100, 120);
                    }
                    if std::env::var_os("VESPER_REVIEW_HOLD").is_some() {
                        e.share = true;
                        e.look = Default::default();
                        for i in 1..e.spans.len() {
                            e.shot_mut(i).hold = 10;
                        }
                    }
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
                if movie.rolling() {
                    // Frames shown past the end of the piece being played.
                    let edit = &self.project.as_ref()?.edit;
                    if let Some(i) = self.on {
                        let joined = i + 1 < edit.spans.len() && edit.joins(i + 1);
                        if !joined {
                            trial.over = trial.over.max(head + 1 - edit.spans[i][1]);
                        }
                        if trial.path.last() != Some(&i) {
                            if let Some(moved) = trial.moved {
                                trial.stops.push(moved.elapsed().as_millis());
                            }
                            trial.path.push(i);
                        }
                        trial.moved = Some(Instant::now());
                    }
                }
                let over = self.frozen.is_none() && movie.resting().is_some();
                if over && since > Duration::from_millis(1500) {
                    trial.end = head;
                    self.export(folder, false, false);
                    next(3);
                }
            }
            3 if !self.queue.busy() => {
                trial.report = format!(
                    "over={}\nend={}\npath={:?}\nstops={:?}\nexport={}\n",
                    trial.over,
                    trial.end,
                    trial.path,
                    trial.stops,
                    self.queue.status()
                );
                // Writes beside the review clip, so only when asked for.
                let Some(more) = std::env::var_os("VESPER_REVIEW_NEXT") else {
                    return Some(std::mem::take(&mut trial.report));
                };
                let p = self.project.as_ref()?;
                let (source, title) = (p.path.clone(), p.title.clone());
                trial.end = p.clip.frames;
                self.append(
                    &Context::default(),
                    source,
                    title,
                    std::env::split_paths(&more).collect(),
                    true,
                );
                next(4);
            }
            4 if self.adding.is_none() && self.project.is_some() => {
                let p = self.project.as_ref()?;
                trial.report += &format!(
                    "added={}\nspans={:?}\nfrom={}\nframes={}\nfade={:?}\n",
                    p.path.file_name()?.to_string_lossy(),
                    p.edit.spans,
                    trial.end,
                    p.clip.frames,
                    p.edit.fade(0, 0),
                );
                return Some(std::mem::take(&mut trial.report));
            }
            _ => {}
        }
        None
    }
    pub fn pause(&mut self) {
        self.frozen = None;
        if let Some(movie) = &mut self.movie {
            movie.pause();
        }
    }
    /// Draw the page. Returns true to open Library.
    pub fn show(&mut self, ui: &mut Ui, folder: &Path, blocked: bool) -> bool {
        let (dx, dy) = extra(ui);
        let look = self
            .project
            .as_ref()
            .filter(|p| p.edit.share)
            .map(|p| p.edit.look.clone());
        let upright = self.project.as_ref().is_some_and(|p| p.clip.frame.upright);
        let (ratio, whole) = look.as_ref().map_or((1. / edit::slope(upright), 0.), |l| {
            (l.ratio(), f32::from(l.blurred))
        });
        let grading = self.page == Page::Color && self.project.is_some();
        let free = widgets::arrange(ui.ctx(), None);
        let animate = free && ui.style().animation_time > 0. && !optics::Frame::get(ui.ctx()).light;
        let goal = if free {
            flow::Plan::new(dx, dy, ratio, whole, grading)
        } else {
            flow::Plan::fixed(dx, dy, whole)
        };
        let dt = ui.input(|i| i.unstable_dt);
        let (plan, moving) = self.flow.step((dx, dy), goal, animate, dt);
        if free {
            widgets::arrange(ui.ctx(), Some([plan.viewer, plan.timeline, plan.tools]));
        }
        if moving {
            ui.ctx().request_repaint();
        }
        let mut viewer = widgets::section(ui, 0);
        let mut timeline = widgets::section(ui, 1);
        let mut tools = widgets::section(ui, 2);
        let screen = plan.viewer;
        let desk = plan.tools.translate(vec2(0., 86. - plan.tools.top()));
        media_slot(&viewer, screen);
        panel(&timeline, plan.timeline);
        panel(&tools, desk);
        for (ui, r) in [(&mut timeline, plan.timeline), (&mut tools, desk)] {
            ui.set_clip_rect(ui.clip_rect().intersect(r.expand(3.)));
        }
        if blocked {
            self.pause();
        }
        let late = self.waiting();
        if self.frozen.is_some() {
            ui.ctx().request_repaint();
        }
        if let Some(movie) = &mut self.movie {
            let id = viewer.id().with("studio-picture");
            // Drag the picture inside its new frame to choose what is kept.
            let window = look.as_ref().map(|l| l.window());
            let near = self.project.as_ref().is_some_and(|p| {
                let at = p.edit.place_in(movie.head(), self.here).max(0.);
                p.edit.share && p.edit.shot(p.edit.source(at as i64).0).zoom > 100
            });
            let loose = near || window.is_some_and(|w| w[2] < 0.999 || w[3] < 0.999);
            let hit = if loose {
                viewer
                    .interact(screen, id, Sense::click_and_drag())
                    .on_hover_cursor(CursorIcon::Grab)
            } else {
                viewer.interact(screen, id, Sense::click())
            };
            let slot = screen.shrink(flow::EDGE);
            // The panel has the video's shape, unless the user arranged it.
            let out = if free {
                slot
            } else {
                let width = slot.width().min(slot.height() * ratio);
                Rect::from_center_size(slot.center(), vec2(width, width / ratio))
            };
            if look.is_some() || moving {
                let usual = edit::Look {
                    upright,
                    ..edit::Look::default()
                };
                let look = look.as_ref().unwrap_or(&usual);
                let ratio = out.aspect_ratio();
                let mut part = look.framed(ratio, plan.whole);
                let mut close = false;
                if let Some(p) = self.project.as_ref().filter(|p| p.edit.share) {
                    let last = (p.edit.len() - 1) as f64;
                    let at = p.edit.place_in(movie.head(), self.here).clamp(0., last);
                    let pace = p.edit.pace(p.clip.fps).waiting(late);
                    part = p.edit.framing(at, &pace, ratio, plan.whole);
                    close = p.edit.shot(p.edit.source(at as i64).0).zoom > 100;
                }
                movie.veil = match &self.project {
                    Some(p) if self.blending.is_some() && p.edit.share => {
                        let at = p.edit.place_in(movie.head(), self.here);
                        if self.blending == Some(p.edit.source(at as i64).0) {
                            p.edit.blend(at, &p.edit.pace(p.clip.fps))
                        } else {
                            0.
                        }
                    }
                    _ => 0.,
                };
                movie.rehearse(&viewer, out, part);
                if hit.dragged() && !blocked {
                    let map = viewer
                        .ctx()
                        .layer_transform_to_global(viewer.layer_id())
                        .unwrap_or_default();
                    let by = hit.drag_delta() / map.scaling;
                    let [_, _, w, h] = part;
                    // Both directions show the same scale of the recording.
                    let across = out.width() / w;
                    let down = across * edit::slope(upright);
                    self.panning = true;
                    let by = vec2(-by.x / across, -by.y / down);
                    if close {
                        let piece = self.piece();
                        self.touch(|e| {
                            let shot = e.shot_mut(piece);
                            let slide = |at: f32, by: f32, size: f32| {
                                (at + by / (1. - size).max(0.01) * 100.).clamp(0., 100.)
                            };
                            shot.x = slide(shot.x, by.x, w);
                            shot.y = slide(shot.y, by.y, h);
                        });
                    } else {
                        self.touch(|e| e.look.slide(by.x, by.y));
                    }
                }
            } else {
                movie.stage(&viewer, out);
            }
            if std::mem::replace(&mut self.panning, hit.dragged()) && !hit.dragged() {
                self.finish();
            }
            if hit.clicked() && self.project.is_some() && !blocked {
                self.toggle();
            }
            if look.is_some() && self.project.is_some() {
                self.cover(&viewer, out, blocked);
                self.show_light(&viewer, out);
            }
        }
        if self.project.is_none() {
            return self.empty(&mut viewer, &mut tools, screen, desk);
        }
        self.keys(ui, blocked);
        self.transport(&mut timeline, plan.timeline);
        let line = plan.timeline;
        self.lanes(
            &mut timeline,
            rect(
                line.left() + 106.,
                line.top() + 54.,
                line.width() - 126.,
                222.,
            ),
            blocked,
        );
        self.comparing = false;
        let library = self.tools(&mut tools, desk, folder, blocked);
        // The next frame of the preview uses these colours.
        let usual = grade::Grade::default();
        let grade = self
            .project
            .as_ref()
            .filter(|p| p.edit.share && !self.comparing)
            .map_or(&usual, |p| &p.edit.look.grade);
        let version = self.shown.version;
        self.shown.set(grade);
        if version != self.shown.version {
            ui.ctx().request_repaint();
        }
        // A drag or a held slider is one undo step.
        let typed = typed::entered(ui.ctx());
        if self.before.is_some() && (typed || !ui.input(|i| i.pointer.any_down())) {
            self.finish();
        }
        library
    }
    /// Draw what lies over the picture. Layers can be moved with the pointer.
    fn cover(&mut self, ui: &Ui, out: Rect, blocked: bool) {
        let at = self.position();
        let p = self.project.as_ref().unwrap();
        let pace = p.edit.pace(p.clip.fps).waiting(self.waiting());
        let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(out));
        if let Some((enter, part)) = p.edit.cover(at, &pace) {
            let shade = if enter == Enter::White { 255 } else { 0 };
            painter.rect_filled(out, 12, Color32::from_gray(shade).gamma_multiply(part));
        }
        if self.aim(ui, out, blocked) {
            return;
        }
        self.cutouts(ui, out, blocked);
        self.webcam(ui, out, at, blocked);
        self.inputs(ui, out, at, blocked);
        let p = self.project.as_ref().unwrap();
        let layers = p.edit.look.layers.clone();
        let dusk = p.edit.dusk(at, &pace);
        let spans = p.edit.spans.clone();
        let ends: Vec<_> = (layers.iter())
            .map(|l| {
                let [a, b] = edit::seen(spans.iter().copied(), [l.from, l.to])?;
                let now = pace.seconds(at);
                (a as f64 <= at && at < b as f64).then(|| {
                    let last = pace.seconds(b as f64 - 1e-6);
                    (now - pace.seconds(a as f64), last - now)
                })
            })
            .collect();
        // Steps keep a moving panel from drawing the words again every frame.
        let scale = ui.ctx().pixels_per_point()
            * ui.ctx()
                .layer_transform_to_global(ui.layer_id())
                .unwrap_or_default()
                .scaling;
        let tall = ((out.height() * scale / 120.).ceil() * 120.).clamp(240., 2160.);
        let frame = [(tall * out.aspect_ratio()).round() as u32, tall as u32];
        self.faces.truncate(layers.len());
        let map = ui
            .ctx()
            .layer_transform_to_global(ui.layer_id())
            .unwrap_or_default();
        let mut moved = None;
        for (i, layer) in layers.iter().enumerate() {
            let face = layer.face();
            let fresh = (self.faces.get(i)).is_none_or(|f| f.layer != face || f.frame != frame);
            if fresh {
                let made = layer.draw(frame[0] as f32, frame[1] as f32).map(|d| {
                    let picture =
                        ColorImage::from_rgba_unmultiplied([d.width, d.height], &d.pixels);
                    let part = vec2(
                        d.width as f32 / frame[0] as f32,
                        d.height as f32 / frame[1] as f32,
                    );
                    let name = format!("studio-layer-{i}");
                    (
                        ui.ctx().load_texture(name, picture, TextureOptions::LINEAR),
                        part,
                    )
                });
                let made = Face {
                    layer: face,
                    frame,
                    texture: made,
                };
                if i < self.faces.len() {
                    self.faces[i] = made;
                } else {
                    self.faces.push(made);
                }
            }
            let (Some((since, left)), Some((texture, part))) = (ends[i], &self.faces[i].texture)
            else {
                continue;
            };
            let (alpha, below, large) = layer.pose(since, left);
            let middle = out.min + vec2(layer.x, layer.y + below * 100.) / 100. * out.size();
            let r = Rect::from_center_size(middle, *part * out.size() * large);
            let alpha = alpha * layer.opacity as f32 / 100.;
            let whole = Rect::from_min_max(Pos2::ZERO, pos2(1., 1.));
            painter.image(texture.id(), r, whole, Color32::WHITE.gamma_multiply(alpha));
            let hit = ui
                .interact(
                    r.intersect(out),
                    ui.id().with(("studio-layer", i)),
                    Sense::click_and_drag(),
                )
                .on_hover_cursor(CursorIcon::Move);
            if hit.hovered() || self.pick == Pick::Layer(i) && self.page == Page::Layers {
                let ink = Color32::from_white_alpha(if hit.hovered() { 200 } else { 110 });
                let edge = Stroke::new(1.2_f32, ink);
                painter.rect_stroke(r.expand(3.), 6, edge, StrokeKind::Inside);
            }
            if blocked {
                continue;
            }
            if hit.clicked() || hit.drag_started() {
                self.pick = Pick::Layer(i);
                self.page = Page::Layers;
            }
            if hit.dragged() {
                moved = Some((i, hit.drag_delta() / map.scaling / out.size() * 100.));
            }
        }
        if dusk > 0. {
            painter.rect_filled(out, 12, Color32::BLACK.gamma_multiply(dusk));
        }
        if let Some((i, by)) = moved {
            let free = ui.input(|i| i.modifiers.alt);
            self.touch(|e| {
                let layer = &mut e.look.layers[i];
                layer.x = (layer.x + by.x).clamp(0., 100.);
                layer.y = (layer.y + by.y).clamp(0., 100.);
            });
            let now = &self.project.as_ref().unwrap().edit.look.layers[i];
            if !free && (now.x - 50.).abs() < 1.2 {
                let line = Stroke::new(1_f32, Color32::from_white_alpha(140));
                painter.vline(out.center().x, out.y_range(), line);
            }
        } else if self.panning_layer(ui) && !ui.input(|i| i.modifiers.alt) {
            // Let go near the middle to centre it.
            if let Pick::Layer(i) = self.pick {
                self.touch(|e| {
                    if let Some(layer) = e.look.layers.get_mut(i)
                        && (layer.x - 50.).abs() < 1.2
                    {
                        layer.x = 50.;
                    }
                });
                self.finish();
            }
        }
    }
    /// Draw the input overlay.
    fn inputs(&mut self, ui: &Ui, out: Rect, at: f64, blocked: bool) {
        let p = self.project.as_ref().unwrap();
        let Some(place) = p.edit.look.keys.clone() else {
            return;
        };
        let seconds = p.edit.source(at as i64).1 as f64 / f64::from(p.clip.fps);
        let global = (ui.ctx().layer_transform_to_global(ui.layer_id())).unwrap_or_default();
        let r = Self::floats(&place, out);
        let wide = r.width() * ui.ctx().pixels_per_point() * global.scaling;
        if let Some(id) = (self.overlay).picture(ui.ctx(), &place.file, seconds, wide) {
            let whole = Rect::from_min_max(Pos2::ZERO, pos2(1., 1.));
            let clear = Color32::WHITE.gamma_multiply(place.opacity as f32 / 100.);
            let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(out));
            painter.image(id, r, whole, clear);
        }
        self.drag_float(ui, out, r, Pick::Inputs, blocked);
    }
    /// Draw the webcam.
    fn webcam(&mut self, ui: &Ui, out: Rect, at: f64, blocked: bool) {
        let p = self.project.as_ref().unwrap();
        let Some(place) = p.edit.look.cam.clone() else {
            return;
        };
        let seconds = p.edit.source(at as i64).1 as f64 / f64::from(p.clip.fps);
        let r = Self::floats(&place, out);
        let round = place.corner(r.width(), r.height()) as u8;
        let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(out));
        if let Some(id) = self.camera.picture(ui.ctx(), &place.file, seconds) {
            let [left, top, right, bottom] = place.view();
            let part = Rect {
                min: pos2(left, top),
                max: pos2(right, bottom),
            };
            painter.add(epaint::RectShape::filled(r, round, Color32::WHITE).with_texture(id, part));
        } else if self.camera.waits() {
            painter.rect_filled(r, round, Color32::from_black_alpha(120));
        }
        self.drag_float(ui, out, r, Pick::Webcam, blocked);
    }
    fn cutouts(&mut self, ui: &Ui, out: Rect, blocked: bool) {
        let all = self.project.as_ref().unwrap().edit.look.cutouts.clone();
        let picture = self.movie.as_ref().and_then(|m| m.sharp());
        for (i, cutout) in all.iter().enumerate() {
            let r = Self::floats(cutout, out);
            if let Some(id) = picture {
                let [x, y, w, h] = cutout.area;
                let round = cutout.corner(r.width(), r.height()) as u8;
                let shape = epaint::RectShape::filled(r, round, Color32::WHITE);
                let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(out));
                painter.add(shape.with_texture(id, rect(x, y, w, h)));
            }
            self.drag_float(ui, out, r, Pick::Cutout(i), blocked);
        }
    }
    /// Choose the part of the game for a cutout on the whole picture. True
    /// while this takes the place of everything else.
    fn aim(&mut self, ui: &Ui, out: Rect, blocked: bool) -> bool {
        let look = &self.project.as_ref().unwrap().edit.look;
        let Pick::Cutout(i) = self.pick else {
            self.aiming = false;
            return false;
        };
        let on = self.aiming && self.page == Page::Layers;
        let Some(cutout) = look.cutouts.get(i).filter(|_| on) else {
            self.aiming = false;
            return false;
        };
        let [x, y, w, h] = cutout.area;
        let global = (ui.ctx().layer_transform_to_global(ui.layer_id())).unwrap_or_default();
        let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(out));
        let slope = edit::slope(look.upright);
        let wide = out.width().min(out.height() / slope);
        let whole = Rect::from_center_size(out.center(), vec2(wide, wide * slope));
        painter.rect_filled(out, 12, Color32::from_black_alpha(235));
        let part = |[x, y, w, h]: [f32; 4]| {
            Rect::from_min_size(
                whole.min + vec2(x, y) * whole.size(),
                vec2(w, h) * whole.size(),
            )
        };
        let r = part([x, y, w, h]);
        if let Some(id) = self.movie.as_ref().and_then(|m| m.sharp()) {
            let full = Rect::from_min_max(Pos2::ZERO, pos2(1., 1.));
            painter.image(id, whole, full, Color32::from_gray(90));
            painter.image(id, r, rect(x, y, w, h), Color32::WHITE);
        }
        painter.rect_stroke(r, 0, Stroke::new(1.6_f32, WHITE), StrokeKind::Outside);
        let id = ui.id().with("studio-aim");
        let hit = ui
            .interact(r, id, Sense::drag())
            .on_hover_cursor(CursorIcon::Move);
        let mut next = [x, y, x + w, y + h];
        let step = |drag: Vec2| drag / global.scaling / whole.size();
        let mut ended = hit.drag_stopped();
        if hit.dragged() && !blocked {
            let by = step(hit.drag_delta());
            let by = vec2(by.x.clamp(-x, 1. - x - w), by.y.clamp(-y, 1. - y - h));
            next = [x + by.x, y + by.y, x + w + by.x, y + h + by.y];
        }
        for (k, corner) in [
            r.left_top(),
            r.right_top(),
            r.left_bottom(),
            r.right_bottom(),
        ]
        .into_iter()
        .enumerate()
        {
            let (right, low) = (k % 2 == 1, k > 1);
            let grab = Rect::from_center_size(corner, Vec2::splat(20.));
            let pull = ui
                .interact(grab, id.with(k), Sense::drag())
                .on_hover_cursor(if right == low {
                    CursorIcon::ResizeNwSe
                } else {
                    CursorIcon::ResizeNeSw
                });
            painter.circle(corner, 5., WHITE, Stroke::new(1_f32, Color32::BLACK));
            ended |= pull.drag_stopped();
            if pull.dragged() && !blocked {
                let by = step(pull.drag_delta());
                let least = edit::Cutout::LEAST;
                if right {
                    next[2] = (next[2] + by.x).clamp(next[0] + least, 1.);
                } else {
                    next[0] = (next[0] + by.x).clamp(0., next[2] - least);
                }
                if low {
                    next[3] = (next[3] + by.y).clamp(next[1] + least, 1.);
                } else {
                    next[1] = (next[1] + by.y).clamp(0., next[3] - least);
                }
            }
        }
        let area = [next[0], next[1], next[2] - next[0], next[3] - next[1]];
        if area != [x, y, w, h] {
            self.touch(|e| {
                if let Some(cutout) = e.look.cutouts.get_mut(i) {
                    cutout.area = area;
                }
            });
        }
        if ended {
            self.finish();
        }
        true
    }
    fn floats(place: &dyn Floating, out: Rect) -> Rect {
        let [x, y, w, h] = place.lies(out.width(), out.height());
        Rect::from_min_size(out.min + vec2(x, y), vec2(w, h))
    }
    fn floating(look: &mut edit::Look, pick: Pick) -> Option<&mut dyn Floating> {
        match pick {
            Pick::Webcam => look.cam.as_mut().map(|p| p as &mut dyn Floating),
            Pick::Cutout(i) => look.cutouts.get_mut(i).map(|p| p as &mut dyn Floating),
            _ => look.keys.as_mut().map(|p| p as &mut dyn Floating),
        }
    }
    /// Drag something at `r` to move it, and its corner to resize it.
    fn drag_float(&mut self, ui: &Ui, out: Rect, r: Rect, pick: Pick, blocked: bool) {
        let global = (ui.ctx().layer_transform_to_global(ui.layer_id())).unwrap_or_default();
        let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(out));
        let id = ui.id().with(("studio-float", pick));
        let hit = ui
            .interact(r, id, Sense::click_and_drag())
            .on_hover_cursor(CursorIcon::Move);
        // The corner that has the most room around it.
        let high = r.center().y > out.center().y;
        let right = r.center().x < out.center().x;
        let x = if right { r.right() } else { r.left() };
        let y = if high { r.top() } else { r.bottom() };
        let pull = ui
            .interact(
                Rect::from_center_size(pos2(x, y), Vec2::splat(22.)),
                id.with("size"),
                Sense::drag(),
            )
            .on_hover_cursor(if high == right {
                CursorIcon::ResizeNeSw
            } else {
                CursorIcon::ResizeNwSe
            });
        let picked = self.pick == pick && self.page == Page::Layers;
        if hit.hovered() || pull.hovered() || pull.dragged() || picked {
            let ink = Color32::from_white_alpha(if hit.hovered() { 200 } else { 110 });
            let edge = Stroke::new(1.2_f32, ink);
            painter.rect_stroke(r, 6, edge, StrokeKind::Inside);
            let dot = Stroke::new(1_f32, Color32::BLACK);
            painter.circle(pos2(x, y), 5., WHITE, dot);
        }
        if blocked {
            return;
        }
        if hit.clicked() || hit.drag_started() || pull.drag_started() {
            self.pick = pick;
            self.page = Page::Layers;
        }
        let size = out.size();
        let moved = |drag: Vec2| drag / global.scaling;
        if pull.dragged() {
            // The opposite corner stays where it is.
            let by = moved(pull.drag_delta()).x * if right { 1. } else { -1. };
            let fixed =
                vec2(r.left() + r.right() - x, r.top() + r.bottom() - y) - out.min.to_vec2();
            self.touch(|e| {
                let Some(place) = Self::floating(&mut e.look, pick) else {
                    return;
                };
                let new = (r.width() + by) / size.max_elem() * 100.;
                *place.spot()[2] = new.clamp(*inputs::SIZES.start(), *inputs::SIZES.end());
                let [.., w, h] = place.lies(size.x, size.y);
                let middle = fixed
                    + vec2(
                        if right { w } else { -w } / 2.,
                        if high { -h } else { h } / 2.,
                    );
                let [px, py, _] = place.spot();
                *px = (middle.x / size.x * 100.).clamp(0., 100.);
                *py = (middle.y / size.y * 100.).clamp(0., 100.);
                place.settle(size.x, size.y);
            });
        } else if hit.dragged() {
            let by = moved(hit.drag_delta()) / size * 100.;
            self.touch(|e| {
                if let Some(place) = Self::floating(&mut e.look, pick) {
                    place.settle(size.x, size.y);
                    let [px, py, _] = place.spot();
                    *px = (*px + by.x).clamp(0., 100.);
                    *py = (*py + by.y).clamp(0., 100.);
                    place.settle(size.x, size.y);
                }
            });
        }
        if hit.drag_stopped() || pull.drag_stopped() {
            self.finish();
        }
    }
    /// A layer was let go in this frame.
    fn panning_layer(&self, ui: &Ui) -> bool {
        self.before.is_some() && ui.input(|i| i.pointer.any_released())
    }
    fn empty(&mut self, viewer: &mut Ui, tools: &mut Ui, screen: Rect, area: Rect) -> bool {
        let (x, w) = (area.left() + 28., area.width() - 57.);
        text(tools, x, 122., "Studio", 28., WHITE);
        let waiting = self.movie.is_some() && self.note.is_empty();
        let message = if waiting {
            "Reading the clip…"
        } else if !self.note.is_empty() {
            &self.note
        } else {
            "Pick a clip in Library, or drop videos here."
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
        let half = (w - 12.) * 0.5;
        let mut y = 264.;
        if !self.lost.is_empty() {
            for (i, label) in ["Find it", "Look in a folder"].into_iter().enumerate() {
                let r = rect(x + i as f32 * (half + 12.), y, half, 46.);
                if button(tools, r, label, i == 0) {
                    self.find_clip(i == 1);
                }
            }
            y += 58.;
        } else if let Some((path, title)) = self.chosen.clone().filter(|_| self.movie.is_none())
            && button(tools, rect(x, y, w, 46.), "Continue last edit", false)
        {
            self.open(path, title);
        }
        if self.chosen.is_some() && self.lost.is_empty() {
            y += 58.;
        }
        let free = self.adding.is_none() && self.movie.is_none();
        let pick = rect(x, y, half, 46.);
        let hit = tools
            .add_enabled_ui(free, |ui| button(ui, pick, "Start with several", false))
            .inner;
        if hit {
            self.chosen = None;
            self.lost.clear();
            self.choose();
        }
        if self.timelines(tools, rect(x + half + 12., y, half, 46.)) {
            return false;
        }
        let status = self.queue.status();
        text(tools, x, 456., recorder::short(&status, 34), 16., MUTED);
        button(tools, rect(x, 206., w, 46.), "Open Library", true)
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
        let numbers = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5];
        for (key, (_, page)) in numbers.into_iter().zip(Page::ALL) {
            if self.project.is_some() && press(plain, key) {
                self.page = page;
            }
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
        for (key, by) in [(Key::ArrowLeft, -1), (Key::ArrowRight, 1)] {
            if press(Modifiers::CTRL, key) {
                self.carry_by(by);
            }
        }
        for (key, to) in [(Key::Home, Some(0)), (Key::End, None)] {
            if press(plain, key)
                && let Some(p) = &self.project
            {
                let to = to.unwrap_or(p.edit.len() - 1);
                self.pause();
                self.go(to);
            }
        }
        // As in other editors. J steps back, since nothing plays backwards.
        if press(plain, Key::K) {
            self.pause();
        }
        if press(plain, Key::L) && !self.playing() {
            self.toggle();
        }
        if press(plain, Key::J) {
            self.nudge(-second, true);
        }
        for (key, factor) in [(Key::Plus, 0.5), (Key::Equals, 0.5), (Key::Minus, 2.)] {
            if press(plain, key) {
                self.zoom(factor, self.position());
            }
        }
        // Egui turns Ctrl+C and Ctrl+V into events of their own.
        let (copy, paste) = ui.input(|i| {
            let has = |f: fn(&Event) -> bool| i.events.iter().any(f);
            (
                has(|e| matches!(e, Event::Copy)),
                has(|e| matches!(e, Event::Paste(_))) || i.modifiers.ctrl && i.key_pressed(Key::V),
            )
        });
        let every = ui.input(|i| i.modifiers.shift);
        if copy && let Some(p) = &self.project {
            self.style = Some(*p.edit.shot(p.edit.source(at).0));
            self.note = "Copied how this piece looks and sounds".into();
        }
        if paste && let Some(style) = self.style {
            let mut count = 0;
            self.change(|e| {
                let here = e.source(at).0;
                for i in 0..e.spans.len() {
                    if every || i == here {
                        *e.shot_mut(i) = style;
                        count += 1;
                    }
                }
                e.share |= !style.plain();
            });
            self.note = format!(
                "Style put on {count} piece{}",
                if count == 1 { "" } else { "s" }
            );
        }
        if press(plain, Key::S) {
            self.split(at);
        }
        if press(plain, Key::R) {
            self.replay();
        }
        if press(Modifiers::CTRL, Key::D) {
            self.change(|e| {
                let piece = e.source(at).0;
                e.double(piece);
            });
        }
        if press(plain, Key::Delete) {
            let taken = self.page == Page::Layers && self.discard();
            if !taken {
                self.delete(at);
            }
        }
        if press(plain, Key::I) {
            self.trim_start(at);
        }
        if press(plain, Key::O) {
            self.change(|e| e.end_at(at));
        }
        if press(plain, Key::M) {
            self.mark();
        }
        if press(plain, Key::ArrowUp) {
            self.visit(false);
        }
        if press(plain, Key::ArrowDown) {
            self.visit(true);
        }
    }
    /// Mark the source frame under the playhead, or remove its marker.
    fn mark(&mut self) {
        let Some(p) = &self.project else {
            return;
        };
        let frame = p.edit.source(self.position() as i64).1;
        let near = i64::from(p.clip.fps) / 5;
        self.change(|e| e.mark(frame, near));
    }
    /// Markers and suggested moments that are still in the edit, in edit frames.
    fn places(&self) -> Vec<i64> {
        let Some(p) = &self.project else {
            return vec![];
        };
        let fps = f64::from(p.clip.fps);
        let mut places: Vec<i64> = (self.moments.iter())
            .map(|m| (f64::from(m.at) * fps) as i64)
            .chain(p.edit.markers.iter().copied())
            .filter(|f| p.edit.keeps(*f))
            .map(|f| p.edit.place(f as f64) as i64)
            .collect();
        places.sort_unstable();
        places.dedup();
        places
    }
    /// Go to the next or previous marked or suggested place.
    fn visit(&mut self, forward: bool) {
        let at = self.position() as i64;
        let places = self.places();
        let next = if forward {
            places.iter().find(|p| **p > at)
        } else {
            places.iter().rev().find(|p| **p < at)
        };
        if let Some(&next) = next {
            self.go(next);
        }
    }
    /// Keep only the parts around markers, or around suggestions without any.
    fn highlights(&mut self) {
        let Some(p) = &self.project else {
            return;
        };
        let fps = f64::from(p.clip.fps);
        let marked: Vec<_> = (p.edit.markers.iter())
            .map(|&f| moments::Moment {
                at: (f as f64 / fps) as f32,
                score: 0.,
                reason: String::new(),
            })
            .collect();
        let chosen = if marked.is_empty() {
            &self.moments
        } else {
            &marked
        };
        let mut spans = moments::ranges(chosen, fps, p.clip.frames, 5., 3.);
        spans.truncate(edit::MOST_PIECES);
        if spans.is_empty() {
            self.note = "Press M to mark a place first".into();
            return;
        }
        self.change(|e| e.set_spans(spans));
        self.go(0);
    }
    /// Save the frame on screen as a picture beside the clips.
    fn snapshot(&mut self, folder: &Path, ctx: &Context) {
        let Some(p) = &self.project else {
            return;
        };
        let frame = p.edit.source(self.position() as i64).1;
        let fps = p.clip.fps;
        let source = p.path.clone();
        let target = folder.join(format!(
            "Frame-{}-{frame}.png",
            file_name(&p.id).trim_end_matches(".json")
        ));
        let (tx, rx) = mpsc::channel();
        self.still = Some(rx);
        self.note = "Saving frame…".into();
        let ctx = ctx.clone();
        self.worker.run(move || {
            let make = || {
                let at = (frame as f64 - 0.5).max(0.) / f64::from(fps);
                if strip::is(&source) {
                    strip::Strip::open(&source)?.prepare(&source).ok()?;
                }
                let mut command = Command::new(recorder::root().join(".tools/ffmpeg.exe"));
                command
                    .creation_flags(0x0800_0000)
                    .stdin(Stdio::null())
                    .stderr(Stdio::null())
                    .args(["-v", "error", "-nostdin", "-y", "-ss", &format!("{at:.6}")])
                    .args(work::media::input(&source))
                    .args(["-frames:v", "1", "-update", "1", "-f", "image2"])
                    .arg(&target);
                command.status().ok().filter(|s| s.success())?;
                let rgb = image::open(&target).ok()?.into_rgb8();
                let size = [rgb.width() as usize, rgb.height() as usize];
                Some((target.clone(), ColorImage::from_rgb(size, rgb.as_raw())))
            };
            let _ = tx.send(make().ok_or(()));
            ctx.request_repaint();
        });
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
    /// Show what just happened once more in slow motion.
    fn replay(&mut self) {
        let at = self.position() as i64;
        let Some(fps) = self.project.as_ref().map(|p| p.clip.fps) else {
            return;
        };
        let mut found = None;
        self.change(|e| found = e.again(at, fps));
        self.note = match (found, &self.project) {
            (Some(piece), Some(p)) => {
                let first = p.edit.begins(piece);
                self.go(first);
                "Plays again in slow motion. Then the video goes on".into()
            }
            _ => "Put the playhead right after the moment to replay".into(),
        };
    }
    fn trim_start(&mut self, at: i64) {
        self.change(|e| e.start_at(at));
        self.go(0);
    }
    /// Playback and cutting. The buttons draw together in a narrow panel.
    fn transport(&mut self, ui: &mut Ui, area: Rect) {
        let y = area.top() + 28.;
        let left = area.left();
        let tight = ((1330. - area.width()) / 380.).clamp(0., 1.);
        let mix = |wide: f32, narrow: f32| wide + (narrow - wide) * tight;
        let at = self.position() as i64;
        let playing = self.playing();
        let morph = tween(ui, ui.id().with("studio-play"), playing);
        let circle =
            |x: f32, size: f32| Rect::from_center_size(pos2(left + x, y), Vec2::splat(size));
        let label = if playing { "Pause" } else { "Play" };
        if icon_button(ui, circle(34., 44.), label, true, |p, c, ink| {
            icons::play_pause(p, c, morph, ink)
        }) {
            self.toggle();
        }
        for (x, label, by) in [
            (mix(80., 74.), "Previous frame", -1),
            (mix(118., 106.), "Next frame", 1),
        ] {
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
        text(ui, left + mix(148., 126.), y, now, mix(17., 15.), WHITE);
        let (undo, redo) = (!p.undo.is_empty(), !p.redo.is_empty());
        let several = p.edit.spans.len() > 1;
        let place = |x: f32, w: f32| rect(left + x, y - 19., w, 38.);
        let act = |ui: &mut Ui, r: Rect, label: &str, ready: bool| {
            ui.add_enabled_ui(ready, |ui| button(ui, r, label, false))
                .inner
        };
        for (x, label, forward, ready) in [
            (mix(368., 306.), "Undo", false, undo),
            (mix(410., 342.), "Redo", true, redo),
        ] {
            let hit = ui
                .add_enabled_ui(ready, |ui| {
                    icon_button(ui, circle(x, 36.), label, false, |p, c, ink| {
                        icons::undo(p, c, forward, ink)
                    })
                })
                .inner;
            if hit {
                self.step_back(forward);
            }
        }
        let short = tight > 0.5;
        if act(ui, place(mix(450., 370.), mix(82., 60.)), "Split", true) {
            self.split(at);
        }
        if act(ui, place(mix(540., 435.), mix(90., 72.)), "Delete", several) {
            self.delete(at);
        }
        let start = if short { "Start" } else { "Start here" };
        if act(ui, place(mix(638., 512.), mix(116., 60.)), start, true) {
            self.trim_start(at);
        }
        let end = if short { "End" } else { "End here" };
        if act(ui, place(mix(762., 577.), mix(108., 56.)), end, true) {
            self.change(|e| e.end_at(at));
        }
        let name = self.hearing();
        if let Some(name) = name {
            let label = if short {
                name.clone()
            } else {
                format!("Hear {name}")
            };
            if button(
                ui,
                place(mix(904., 646.), mix(146., 84.)),
                label,
                name != "Mix",
            ) {
                self.hear_next();
            }
        }
        let free = self.adding.is_none();
        // The narrow timeline has no room. Layers has the same button.
        if tight < 0.02 && act(ui, place(1062., 96.), "+ Clip", free) {
            self.choose();
        }
        let edge = area.width();
        for (x, w, label, factor) in [
            (mix(182., 134.), mix(44., 36.), "−", 2.),
            (mix(130., 94.), mix(56., 44.), "Fit", 0.),
            (mix(66., 46.), mix(44., 36.), "+", 0.5),
        ] {
            if button(ui, place(edge - x, w), label, false) {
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
        let playing = self.playing();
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
        // Sound tracks, then songs, then layers. More rows are lower.
        let tracks = p.clip.names.len();
        let pace = p.edit.pace(p.clip.fps);
        let songs = if p.edit.share {
            staves(&p.edit, &self.tunes, pace.length())
        } else {
            vec![]
        };
        let sung = songs.iter().map(|(row, _)| row + 1).max().unwrap_or(0);
        let bars = if p.edit.share {
            stacked(&p.edit)
        } else {
            vec![]
        };
        let stack = bars.iter().map(|b| b.row + 1).max().unwrap_or(0);
        let rows = tracks + sung + stack;
        let room = area.bottom() - film.bottom() - 8.;
        let height = ((room + 4.) / rows.max(1) as f32 - 4.).min(LANE);
        let lane = |i: usize| {
            let top = film.bottom() + 8. + i as f32 * (height + 4.);
            Rect::from_x_y_ranges(area.x_range(), top..=top + height)
        };
        let bottom = if rows == 0 {
            film.bottom()
        } else {
            lane(rows - 1).bottom()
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
        // A carried piece follows the pointer and the others make room for it.
        let places = pieces.clone();
        let mut goals = vec![0.; pieces.len()];
        let carried = self.carry.as_ref().filter(|c| c.lifted);
        if let Some(c) = carried {
            let mut order: Vec<_> = (0..pieces.len()).filter(|i| *i != c.piece).collect();
            order.insert(c.to, c.piece);
            let mut at = 0;
            for i in order {
                let [a, b] = p.edit.spans[i];
                goals[i] = x_of(at as f64) + 1. - places[i].left();
                at += b - a;
            }
            goals[c.piece] = c.by;
        }
        let held = carried.map(|c| c.piece);
        if held.is_some() || !self.slides.is_empty() {
            let ease = 1. - (-18. * ui.input(|i| i.stable_dt).min(0.05)).exp();
            let mut slides = vec![];
            for (i, r) in pieces.iter_mut().enumerate() {
                let key = p.edit.spans[i][0];
                let was = (self.slides.iter())
                    .find(|(k, _)| *k == key)
                    .map_or(0., |s| s.1);
                let now = if held == Some(i) {
                    goals[i]
                } else {
                    was + (goals[i] - was) * ease
                };
                if now.abs() > 0.4 || held.is_some() {
                    slides.push((key, now));
                    *r = r.translate(vec2(now, 0.));
                }
            }
            self.slides = slides;
            ui.ctx().request_repaint();
        }
        let wave = |i: usize| self.waves.get(i).map_or(&[][..], |w| w.as_slice());
        // The carried one is drawn last, above the others.
        let mut order: Vec<_> = (0..pieces.len()).collect();
        order.sort_by_key(|i| held == Some(*i));
        for (i, r) in order.into_iter().map(|i| (i, &pieces[i])) {
            if r.right() < area.left() || r.left() > area.right() {
                continue;
            }
            let lit = i == current || held == Some(i);
            if held == Some(i) {
                let whole = r.with_max_y(bottom.max(r.bottom()));
                painter.rect_filled(whole.expand(1.), 9, Color32::from_gray(24));
            }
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
                        told(&p.edit, i, time((b - a) as f64, fps)),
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
                    let fade = p.edit.faded(i, j, from + per) * p.edit.shot(i).volume(j);
                    let loud = (peak * fade * sound.level as f32 / 100.).min(1.).sqrt();
                    let half = (loud * (height * 0.5 - 3.)).max(0.5);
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
            text(
                ui,
                area.left() - 86.,
                lane(j).center().y,
                &sound.name,
                16.,
                color,
            );
        }
        text(ui, area.left() - 86., film.center().y, "Clip", 16., WHITE);
        let mut long = vec![];
        if sung > 0 {
            let row = lane(tracks);
            text(ui, area.left() - 86., row.center().y, "Audio", 16., WHITE);
        }
        for (i, (row, [first, last])) in songs.into_iter().enumerate() {
            let song = &p.edit.look.songs[i];
            let row = lane(tracks + row);
            let left = x_of(pace.frame(first)) + 1.;
            let right = (x_of(pace.frame(last)) - 1.).max(left + 4.);
            let r = Rect::from_x_y_ranges(left..=right, row.y_range());
            let tune = tuned(&self.tunes, &song.file);
            let lit = self.pick == Pick::Song(i) && self.page == Page::Layers;
            bar(&painter, r, lit);
            if let Some(tune) = tune {
                let shown = r.x_range().intersection(area.x_range());
                let second = |x: f32| {
                    let frame = start + f64::from(x - area.left()) / width * length;
                    pace.seconds(frame) - first + f64::from(song.from)
                };
                let mut mesh = Mesh::default();
                let mut x = r.left() + ((shown.min - r.left()) / 2.).floor().max(0.) * 2.;
                let mut from = second(x);
                while x < shown.max {
                    let to = second(x + 2.);
                    let bucket = |t: f64| (t * PEAKS as f64) as usize;
                    let (lo, hi) = (bucket(from), bucket(to) + 1);
                    let data = &tune.peaks;
                    let peak = data
                        .get(lo.min(data.len())..hi.clamp(lo.min(data.len()), data.len()))
                        .and_then(|w| w.iter().max())
                        .map_or(0., |&v| f32::from(v) / 255.);
                    let half = (peak * song.level as f32 / 100.).min(1.) * (height * 0.5 - 3.);
                    mesh.add_colored_rect(
                        Rect::from_x_y_ranges(
                            x..=(x + 1.3).min(shown.max),
                            r.center().y - half.max(0.5)..=r.center().y + half.max(0.5),
                        ),
                        Color32::from_white_alpha(120),
                    );
                    x += 2.;
                    from = to;
                }
                painter.add(mesh);
                // Beats show once they are far enough apart to read.
                let gap = tune.pace.map_or(0., |p| 60. / f64::from(p) * fps);
                if gap / length * width > 9. {
                    for beat in &tune.beats {
                        let at = f64::from(*beat - song.from) + first;
                        let x = x_of(pace.frame(at));
                        if at >= first && shown.contains(x) {
                            let ink = Color32::from_white_alpha(150);
                            painter.vline(x, r.bottom() - 6.0..=r.bottom() - 1., (1.2_f32, ink));
                        }
                    }
                }
            } else {
                let state = if self.deaf.contains(&song.file) {
                    "Cannot be read"
                } else {
                    "Reading…"
                };
                let at = pos2(r.left().max(area.left()) + 12., r.center().y);
                let font = FontId::proportional(13.);
                painter.text(at, Align2::LEFT_CENTER, state, font, MUTED);
            }
            // The name tells several apart, and fades into the wave.
            if r.width() > 90. && tune.is_some() {
                let name = song.file.file_stem().unwrap_or_default().to_string_lossy();
                let name = recorder::short(&name, ((r.width() - 20.) / 7.5) as usize);
                let font = FontId::proportional(12_f32.min(height - 2.));
                let words = painter.layout_no_wrap(name.clone(), font.clone(), WHITE);
                let at = pos2(r.left().max(area.left()) + 8., r.center().y);
                let back = Rect::from_center_size(at, vec2(0., words.size().y))
                    .with_max_x(at.x + words.size().x)
                    .expand2(vec2(5., 0.));
                painter.rect_filled(back, 5, Color32::from_black_alpha(150));
                painter.text(at, Align2::LEFT_CENTER, name, font, WHITE);
            }
            long.push((Pick::Song(i), r));
        }
        if stack > 0 {
            let row = lane(rows - stack);
            text(ui, area.left() - 86., row.center().y, "Layers", 16., WHITE);
        }
        for bar_ in &bars {
            let row = lane(rows - stack + bar_.row);
            let [a, b] = bar_.at.map(|f| x_of(f as f64));
            let r = Rect::from_x_y_ranges(a + 1.0..=(b - 1.).max(a + 4.), row.y_range());
            let pick = Pick::Layer(bar_.layer);
            bar(&painter, r, self.pick == pick && self.page == Page::Layers);
            let layer = &p.edit.look.layers[bar_.layer];
            painter
                .with_clip_rect(r.shrink2(vec2(6., 0.)).intersect(painter.clip_rect()))
                .text(
                    pos2(r.left().max(area.left()) + 10., r.center().y),
                    Align2::LEFT_CENTER,
                    layer.name(),
                    FontId::proportional(13_f32.min(height - 3.)),
                    WHITE,
                );
            long.push((pick, r));
        }

        // Suggested moments and markers sit between the ruler and the film.
        let row = area.top() + 17.;
        let mut signs = vec![];
        for m in &self.moments {
            let hint = format!("{} at {}", m.reason, time(f64::from(m.at) * fps, fps));
            signs.push(((f64::from(m.at) * fps) as i64, false, hint));
        }
        for &frame in &p.edit.markers {
            let hint = format!("Marker at {}", time(frame as f64, fps));
            signs.push((frame, true, hint));
        }
        signs.retain(|(frame, ..)| p.edit.keeps(*frame));

        // Pointer. Edges come last so they win over the timeline below them.
        let scrubber = ui
            .interact(body, ui.id().with("lanes"), Sense::click_and_drag())
            .on_hover_cursor(CursorIcon::PointingHand);
        let lefts: Vec<_> = (p.edit.spans.iter().zip(&places))
            .map(|(s, r)| (s[0], r.left()))
            .collect();
        let mut wanted = None;
        for (i, (frame, own, hint)) in signs.iter().enumerate() {
            let place = p.edit.place(*frame as f64);
            let c = pos2(x_of(place), row);
            if !area.x_range().contains(c.x) {
                continue;
            }
            let hit = ui
                .interact(
                    Rect::from_center_size(c, vec2(16., 18.)),
                    ui.id().with(("sign", i)),
                    Sense::click(),
                )
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(hint);
            let size = if hit.hovered() { 6.5 } else { 5. };
            let shape = [
                vec2(0., -size),
                vec2(size, 0.),
                vec2(0., size),
                vec2(-size, 0.),
            ]
            .map(|v| c + v)
            .to_vec();
            let (fill, line) = if *own {
                (WHITE, WHITE)
            } else {
                (Color32::from_gray(24), Color32::from_gray(225))
            };
            painter.add(Shape::convex_polygon(
                shape,
                fill,
                Stroke::new(1.5_f32, line),
            ));
            if hit.clicked() && !blocked {
                wanted = Some(place as i64);
            }
        }
        let mut lifted = None;
        for (i, r) in places.iter().enumerate().filter(|_| places.len() > 1) {
            let zone = r.intersect(film);
            if !zone.is_positive() {
                continue;
            }
            let icon = if held.is_some() {
                CursorIcon::Grabbing
            } else {
                CursorIcon::Grab
            };
            let hit = ui
                .interact(zone, ui.id().with(("piece", i)), Sense::click_and_drag())
                .on_hover_cursor(icon);
            if hit.is_pointer_button_down_on() && !blocked {
                lifted = Some(i);
            }
        }
        let mut grabbed = None;
        for (i, r) in places.iter().enumerate() {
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
        // Bars of the songs and the layers, with their ends on top.
        let mut slid = None;
        for (i, (pick, r)) in long.iter().enumerate() {
            let r = r.intersect(area.expand2(vec2(3., 0.)));
            if !r.is_positive() {
                continue;
            }
            for part in 0..3 {
                let reach = 8_f32.min(r.width() * 0.25);
                let zone = match part {
                    0 => r,
                    1 => r.with_max_x(r.left() + reach),
                    _ => r.with_min_x(r.right() - reach),
                };
                let cursor = if part == 0 {
                    CursorIcon::Grab
                } else {
                    CursorIcon::ResizeHorizontal
                };
                let hit = ui
                    .interact(
                        zone,
                        ui.id().with(("bar", i, part)),
                        Sense::click_and_drag(),
                    )
                    .on_hover_cursor(cursor);
                if part > 0 && (hit.hovered() || hit.dragged()) {
                    let grip = Rect::from_center_size(zone.center(), vec2(3., r.height() * 0.5));
                    painter.rect_filled(grip, 2, WHITE);
                }
                if hit.is_pointer_button_down_on() && !blocked {
                    slid = Some((*pick, part));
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
        } else if let (Some(piece), Some(x)) = (lifted, pointer) {
            let first = self.carry.is_none();
            let carry = self.carry.get_or_insert(Carry {
                piece,
                to: piece,
                x,
                by: 0.,
                lifted: false,
                resume: playing,
            });
            carry.by = x - carry.x;
            carry.lifted |= carry.by.abs() > 6.;
            // It goes behind every piece whose middle its own middle has passed.
            let own = places[piece].center().x + carry.by;
            carry.to = (places.iter().enumerate())
                .filter(|(i, r)| {
                    let reach = if *i < piece { r.right() } else { r.left() };
                    let edge = if *i < piece {
                        own - places[piece].width() * 0.5
                    } else {
                        own + places[piece].width() * 0.5
                    };
                    *i != piece
                        && if *i < piece {
                            edge > reach - r.width() * 0.5
                        } else {
                            edge > reach + r.width() * 0.5
                        }
                })
                .count();
            // A press alone still moves the playhead.
            if first {
                let at = start + f64::from(x - area.left()) * per;
                self.pause();
                self.go(at as i64);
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
        } else if let (Some((pick, part)), Some(x)) = (slid, pointer) {
            let p = self.project.as_ref().unwrap();
            let look = &p.edit.look;
            let from = match pick {
                Pick::Layer(i) => [look.layers[i].from, look.layers[i].to.min(frames)],
                Pick::Song(i) => {
                    let (_, at) = staves(&p.edit, &self.tunes, pace.length())[i];
                    at.map(|t| (t * 1000.).round() as i64)
                }
                Pick::Nothing | Pick::Inputs | Pick::Webcam | Pick::Cutout(_) => [0; 2],
            };
            let skip = match pick {
                Pick::Song(i) => look.songs[i].from,
                _ => 0.,
            };
            self.pick = pick;
            self.page = Page::Layers;
            let shift = *self.shift.get_or_insert(Shift {
                pick,
                part,
                x,
                from,
                skip,
            });
            let skip = shift.skip;
            let mut by = f64::from(x - shift.x) * per;
            // Hold on to cuts, marks, beats, the playhead and other bars.
            if by.abs() > 2. * per && !ui.input(|i| i.modifiers.alt) {
                let ends = match pick {
                    Pick::Layer(_) => shift.from.map(|f| p.edit.place(f as f64)),
                    _ => shift.from.map(|t| pace.frame(t as f64 / 1000.)),
                };
                let mut holds: Vec<f64> = vec![0., total, head];
                let mut at = 0;
                for [a, b] in &p.edit.spans {
                    at += b - a;
                    holds.push(at as f64);
                }
                holds.extend(self.places().into_iter().map(|f| f as f64));
                for (other, r) in long.iter().filter(|(other, _)| *other != pick) {
                    for x in [r.left() - 1., r.right() + 1.] {
                        holds.push(start + f64::from(x - area.left()) * per);
                    }
                    let Pick::Song(i) = other else {
                        continue;
                    };
                    let song = &p.edit.look.songs[*i];
                    if let Some(tune) = tuned(&self.tunes, &song.file)
                        && tune
                            .pace
                            .is_some_and(|b| 60. / f64::from(b) * fps / per > 24.)
                    {
                        let beats = tune.beats.iter().map(|b| b - song.from + song.at);
                        holds.extend(
                            beats
                                .filter(|t| *t >= song.at)
                                .map(|t| pace.frame(t.into())),
                        );
                    }
                }
                let moving = match shift.part {
                    0 => &ends[..],
                    part => &ends[part - 1..part],
                };
                if let Some((gap, hold)) = hold(moving, by, &holds, 8. * per) {
                    by += gap;
                    let x = x_of(hold);
                    let ink = Color32::from_white_alpha(170);
                    painter.vline(x, area.top() + 20.0..=bottom, Stroke::new(1_f32, ink));
                }
            }
            if shift.pick == pick && (by.abs() > 2. * per || self.before.is_some()) {
                let ([a, b], part) = (shift.from, shift.part);
                if let Pick::Layer(i) = pick {
                    let least = (fps * 0.1) as i64;
                    // Move in what is seen, then return to source frames.
                    let to = |frame: i64| {
                        let at = p.edit.place(frame as f64) + by;
                        p.edit.source(at.round() as i64).1
                    };
                    let (a, b) = match part {
                        0 => {
                            let by = (to(a) - a).max(-a).min(frames - b);
                            (a + by, b + by)
                        }
                        1 => (to(a).min(b - least).max(0), b),
                        _ => (a, (to(b - 1) + 1).max(a + least).min(frames)),
                    };
                    self.touch(|e| {
                        let layer = &mut e.look.layers[i];
                        (layer.from, layer.to) = (a, b.max(a + 1));
                    });
                } else if let Pick::Song(i) = pick {
                    let all = pace.length();
                    let [a, b] = [a, b].map(|t| t as f64 / 1000.);
                    let moved = |t: f64| pace.seconds((pace.frame(t) + by).max(0.));
                    let file = &self.project.as_ref().unwrap().edit.look.songs[i].file;
                    // The file ends somewhere too.
                    let most = tuned(&self.tunes, file)
                        .map_or(all, |t| a + f64::from(t.seconds() - skip))
                        .min(all);
                    self.touch(|e| {
                        let song = &mut e.look.songs[i];
                        match part {
                            0 => {
                                let at = moved(a).clamp(0., (all - 0.5).max(0.));
                                song.at = if at < 0.08 { 0. } else { at as f32 };
                            }
                            1 => {
                                let least = (a - f64::from(skip)).max(0.);
                                let at = moved(a).max(least).min(b - 0.1);
                                song.at = at as f32;
                                song.from = skip + (at - a) as f32;
                                song.long = if song.long > 0. { (b - at) as f32 } else { 0. };
                            }
                            _ => {
                                let end = moved(b).clamp(a + 0.1, most.max(a + 0.1));
                                let whole = end > all - 0.05;
                                song.long = if whole { 0. } else { (end - a) as f32 };
                            }
                        }
                    });
                }
            }
            ui.ctx().request_repaint();
        } else if let Some(carry) = self.carry.take() {
            if !carry.lifted && carry.resume {
                self.toggle();
            } else if carry.lifted && carry.to != carry.piece {
                self.rearrange(carry.piece, carry.to);
                // Slide on from where each piece is now to its new place.
                for (key, by) in &mut self.slides {
                    let p = self.project.as_ref().unwrap();
                    let mut at = 0;
                    for &[a, b] in &p.edit.spans {
                        if a == *key {
                            *by -= x_of(at as f64) + 1.;
                        }
                        at += b - a;
                    }
                }
                for (key, by) in &mut self.slides {
                    if let Some((_, left)) = lefts.iter().find(|(k, _)| k == key) {
                        *by += left;
                    }
                }
            }
            ui.ctx().request_repaint();
        } else if self.shift.take().is_some() || self.pull.take().is_some() {
            self.finish();
        } else if self.grip.take().is_some() {
            if self.view.1 >= total {
                self.view = (0., 0.);
            }
            self.finish();
        } else if let (true, Some(x)) = (scrubber.is_pointer_button_down_on() && !blocked, pointer)
        {
            // On the whole edit, not just the part in view.
            let span = area.width() * (total / length) as f32;
            let x = x - area.left() + (start / length * width) as f32;
            let frame = Scrub::at(x, span, total);
            if let Some(scrub) = &mut self.scrub {
                scrub.frame = frame;
            } else {
                let resume = playing;
                self.pause();
                self.scrub = Some(Scrub { frame, resume });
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
        if let Some(at) = wanted {
            self.go(at);
        }
        // The number of the frame, on top of the playhead.
        let seen = area.x_range().expand(1.).contains(x);
        if seen && !playing && !blocked && player::FRAMES.load(Ordering::Relaxed) {
            let middle = x.clamp(area.left() + 40., area.right() - 60.);
            let tag = Rect::from_center_size(pos2(middle, area.top() + 2.5), vec2(136., 20.));
            let by = player::stepper(ui, tag, &format!("Frame {}", head as i64 + 1));
            if by != 0 && self.scrub.is_none() {
                self.nudge(by, true);
            }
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
    /// Make the video, or save the changes to the clip. `later` waits until no
    /// game is open.
    pub fn export(&mut self, folder: &Path, save: bool, later: bool) {
        self.finish();
        if !self.whole() {
            return;
        }
        let Some(p) = &self.project else {
            return;
        };
        self.note.clear();
        // A GIF goes to the clipboard too.
        let gif = p.edit.share && p.edit.look.gif;
        let tell = (gif && !self.home.as_os_str().is_empty()).then(|| self.home.join("small.txt"));
        if let Some(tell) = &tell {
            let _ = std::fs::remove_file(tell);
        }
        let songs = fitted(&p.edit, &self.tunes, p.clip.fps);
        let clip = (&*p.path, &*p.title, p.bytes);
        let save = (self.saves_to().filter(|_| save)).map(|target| Save {
            target: target.into(),
            edit: p.edit.clone(),
        });
        let folder = (save.as_ref())
            .and_then(|s| s.target.parent())
            .unwrap_or(folder)
            .to_owned();
        let order = export::Order {
            game: self.game.clone(),
            tell: tell.clone(),
            later,
            save,
            ..origin::order(clip, &p.clip, &p.edit, songs, &folder)
        };
        // So the finished video can be opened and changed again.
        if order.save.is_none()
            && let Some(video) = work::name_of(&order)
        {
            let origin = origin::Origin {
                video,
                source: p.path.clone(),
                clip: p.id.clone(),
                edit: p.edit.clone(),
                own: String::new(),
            };
            origin::remember(&self.home, &origin);
        }
        self.queue.add(order);
        if let Some(tell) = tell {
            self.sending = Sending::Making(tell);
        }
    }
    /// Make a copy that fits into a chat, and put it on the clipboard.
    pub fn small_copy(&mut self, ctx: &Context, source: PathBuf, title: String, game: String) {
        let bytes = source.metadata().map_or(0, |m| m.len());
        if (1..CHAT).contains(&bytes) {
            // It fits as it is.
            self.sending = Sending::over(details::copy_file(&source));
            ctx.request_repaint_after(Duration::from_secs(3));
            return;
        }
        let Some(clip) = inspect(&source) else {
            self.sending = Sending::over(false);
            return;
        };
        let whole = vec![[0, clip.frames]];
        let tell = self.home.join("small.txt");
        let _ = std::fs::remove_file(&tell);
        let edit = Edit::new(clip.frames, &clip.names);
        self.queue.add(export::Order {
            title,
            folder: self.root.clone(),
            bytes,
            fps: clip.fps,
            frames: clip.frames,
            spans: whole,
            sounds: edit.sounds,
            parts: vec![],
            copy: false,
            look: Some(edit::Look {
                shape: if clip.frame.upright { "tall" } else { "wide" }.into(),
                upright: clip.frame.upright,
                lines: clip.frame.lines,
                megabytes: (CHAT / 1_000_000) as u32,
                ..edit::Look::default()
            }),
            game,
            tell: Some(tell.clone()),
            later: false,
            save: None,
            source,
        });
        self.sending = Sending::Making(tell);
    }
    /// How the copy for a chat is going, in a word or two.
    pub fn sending(&mut self, ctx: &Context) -> &'static str {
        if let Sending::Making(tell) = &self.sending {
            if let Ok(made) = std::fs::read_to_string(tell) {
                let _ = std::fs::remove_file(tell);
                self.sending = Sending::over(details::copy_file(Path::new(&made)));
            } else if !self.queue.busy() {
                self.sending = Sending::over(false);
            } else {
                ctx.request_repaint_after(Duration::from_millis(300));
                return "Making it…";
            }
        }
        match self.sending {
            Sending::Over(good, at) if at.elapsed() < Duration::from_secs(4) => {
                ctx.request_repaint_after(Duration::from_millis(500));
                if good { "Paste it now" } else { "Not possible" }
            }
            _ => "",
        }
    }
    /// One row of choices. Returns the one just picked.
    fn choices<T: Copy + PartialEq>(
        ui: &mut Ui,
        (x, y, w): (f32, f32, f32),
        now: Option<T>,
        list: &[(&str, T)],
    ) -> Option<T> {
        Self::row(ui, rect(x, y, w, 34.), now, list)
    }
    fn row<T: Copy + PartialEq>(
        ui: &mut Ui,
        r: Rect,
        now: Option<T>,
        list: &[(&str, T)],
    ) -> Option<T> {
        let (x, y, w, h) = (r.left(), r.top(), r.width(), r.height());
        let step = (w + 6.) / list.len() as f32;
        let mut picked = None;
        for (i, &(name, value)) in list.iter().enumerate() {
            let lit = now == Some(value);
            if button(ui, rect(x + i as f32 * step, y, step - 6., h), name, lit) && !lit {
                picked = Some(value);
            }
        }
        picked
    }
    fn tall(&self) -> bool {
        self.project.as_ref().is_some_and(|p| p.edit.look.hdr)
    }
    fn moving_picture(&self) -> bool {
        self.project.as_ref().is_some_and(|p| p.edit.look.gif)
    }
    fn posting(&self) -> bool {
        self.project
            .as_ref()
            .is_some_and(|p| p.edit.look.post && p.edit.look.rate >= 60)
    }
    fn modern(&self) -> bool {
        self.project.as_ref().is_some_and(|p| p.edit.look.av1)
    }
    /// What kind of file comes out.
    fn share_page(&mut self, ui: &mut Ui, x: f32, w: f32) {
        let p = self.project.as_ref().unwrap();
        let (share, look) = (p.edit.share, p.edit.look.clone());
        let seconds = p.edit.pace(p.clip.fps).length();
        let now = if !share {
            0
        } else {
            match look.shape.as_str() {
                "wide" if look.blurred && look.upright => 3,
                "wide" => 1,
                "tall" if look.blurred && !look.upright => 3,
                "tall" => 2,
                "square" => 4,
                _ => 5,
            }
        };
        // HDR and TikTok have one more row, so they come a little closer.
        let smooth = look.rate >= 60 && !look.av1 && !look.gif;
        let (step, high) = if share && (look.hdr || smooth) {
            (33., 29.)
        } else {
            (40., 34.)
        };
        let line = |n: usize, wide: f32| rect(x, 214. + n as f32 * step, wide, high);
        let kinds = [
            ("Clip", 0),
            ("Wide", 1),
            ("Vertical", 2),
            ("Blurred", 3),
            ("Square", 4),
        ];
        if let Some(kind) = Self::row(ui, line(0, w), Some(now), &kinds) {
            self.change(|e| {
                e.share = kind > 0;
                if kind > 0 {
                    // All of the recording between soft edges, in the shape
                    // that it does not have itself.
                    let other = if e.look.upright { "wide" } else { "tall" };
                    e.look.shape = ["", "wide", "tall", other, "square"][kind].into();
                    e.look.blurred = kind == 3;
                }
            });
        }
        if !share {
            let p = self.project.as_ref().unwrap();
            let copy = p.edit.copy;
            if let Some(value) = Self::choices(
                ui,
                (x, 254., w),
                Some(copy),
                &[("Exact cuts", false), ("Fast copy", true)],
            ) {
                self.change(|e| e.copy = value);
            }
            let p = self.project.as_ref().unwrap();
            let length = |s: &[[i64; 2]]| s.iter().map(|s| s[1] - s[0]).sum::<i64>();
            let added = length(&p.edit.copied(&p.clip.keys)) - length(&p.edit.cuts());
            let lines = if !copy {
                [
                    "Exact on every frame. Only the pictures next to a cut".into(),
                    "are encoded again, so quality stays the same.".into(),
                ]
            } else if added > 0 {
                [
                    "Keeps every recorded picture as it is.".into(),
                    format!(
                        "Cuts start up to {:.2} s early.",
                        added as f64 / f64::from(p.clip.fps)
                    ),
                ]
            } else {
                [
                    "Keeps every recorded picture as it is.".into(),
                    "No extra frames needed.".into(),
                ]
            };
            text(ui, x, 310., &lines[0], 15., MUTED);
            text(ui, x, 332., &lines[1], 15., MUTED);
            return;
        }
        let limits = [
            ("Any", 0),
            ("10 MB", 10),
            ("20 MB", 20),
            ("50 MB", 50),
            ("100 MB", 100),
        ];
        if let Some(size) = Self::row(ui, line(1, w), Some(look.megabytes), &limits) {
            self.change(|e| e.look.megabytes = size);
        }
        let sizes = [
            ("720p", 720),
            ("1080p", 1080),
            ("1440p", 1440),
            ("4K", 2160),
        ];
        if let Some(height) = Self::row(ui, line(2, w), Some(look.height), &sizes) {
            self.change(|e| e.look.height = height);
        }
        let rates = [("30 fps", 30), ("60 fps", 60), ("120 fps", 120)];
        // One kind of file at a time.
        let kinds = [("HDR", look.hdr), ("AV1", look.av1), ("GIF", look.gif)];
        for (i, (name, on)) in kinds.into_iter().enumerate() {
            let r = rect(x + w - 180. + i as f32 * 62., line(3, w).top(), 56., high);
            if button(ui, r, name, on) {
                if name == "HDR" && !on && !work::tall() {
                    self.note = "This graphics card cannot make HDR videos".into();
                    continue;
                }
                self.change(|e| {
                    let l = &mut e.look;
                    [l.hdr, l.av1, l.gif] = std::array::from_fn(|k| k == i && !on);
                    l.post &= on;
                });
            }
        }
        if let Some(rate) = Self::row(ui, line(3, w - 186.), Some(look.rate), &rates) {
            self.change(|e| e.look.rate = rate);
        }
        if look.hdr {
            self.lift_row(ui, line(4, w), look.lift);
        } else if smooth {
            self.post_row(ui, line(4, w), &look, seconds);
        }
        if look.megabytes > 0 {
            if work::budget(look.megabytes, seconds).is_none() {
                self.note = "Too long for this file size".into();
            } else if self.note == "Too long for this file size" {
                self.note.clear();
            }
        }
    }
    /// A copy that TikTok doesn't bring down to 30 frames a second.
    fn post_row(&mut self, ui: &mut Ui, all: Rect, look: &edit::Look, seconds: f64) {
        // A small file or the clip itself can have fewer frames.
        let small = (look.megabytes > 0)
            .then(|| work::budget(look.megabytes, seconds))
            .flatten()
            .map_or(i64::MAX, |b| b.2);
        let fps = self.project.as_ref().map_or(0, |p| p.clip.fps);
        let rate = i64::from(look.rate.min(fps)).min(small);
        let label = format!("TikTok copy that keeps {rate} fps");
        let mut r = all;
        if look.post {
            r.max.x -= 116.;
            let open = Rect::from_min_max(pos2(r.right() + 6., r.top()), all.max);
            if button(ui, open, "Open folder", false) {
                self.show_posts = true;
            }
        }
        if button(ui, r, label, look.post) {
            self.change(|e| {
                e.look.post = !e.look.post;
                // TikTok takes large files, and more detail survives in them.
                if e.look.post {
                    e.look.megabytes = 0;
                }
            });
        }
    }
    /// How lights get brighter than white, and a look at the difference.
    fn lift_row(&mut self, ui: &mut Ui, all: Rect, lift: edit::Lift) {
        let (x, w) = (all.left(), all.width() + 6.);
        let rtx = work::nvidia();
        let mut left = x;
        let mut place = |wide: f32| {
            let r = rect(left, all.top(), wide - 6., all.height());
            left += wide;
            r
        };
        let (peaks, more) = ((w * 0.36).min(210.), (w * 0.2).min(110.));
        let ways = if rtx { (w * 0.17).min(90.) } else { 0. };
        // On NVIDIA's cards there are two ways. RTX has no strength.
        if rtx {
            let label = if lift.own { "Vesper" } else { "RTX" };
            if button(ui, place(ways), label, false) {
                self.change(|e| e.look.lift.own = !lift.own);
            }
        }
        let own = lift.own || !rtx;
        let r = place(w - peaks - more - ways);
        if own {
            let value = lift.strength as f32;
            let name = if r.width() > 190. { "Strength" } else { "" };
            if let Some(v) = Self::slide(ui, r, name, value, 0. ..=100., (5., 100.)) {
                self.touch(|e| e.look.lift.strength = v as u32);
            }
            let step = peaks / 3.;
            for nits in edit::Lift::PEAKS {
                if button(ui, place(step), nits.to_string(), lift.peak == nits) {
                    self.change(|e| e.look.lift.peak = nits);
                }
            }
        } else {
            text(ui, r.left(), r.center().y, "Lights by NVIDIA", 15., MUTED);
            place(peaks);
        }
        let open = self.bright.open();
        if button(
            ui,
            place(more),
            if open { "Close" } else { "Compare" },
            open,
        ) {
            self.compare_light(ui.ctx());
        }
    }
    /// One labelled slider. Double-click returns it to `usual`, and its number
    /// can be typed.
    fn slide(
        ui: &mut Ui,
        r: Rect,
        name: &str,
        at: f32,
        range: std::ops::RangeInclusive<f32>,
        (step, usual): (f64, f32),
    ) -> Option<f32> {
        let y = r.center().y;
        // A short one has no room for its name.
        let words = if name.is_empty() { 0. } else { 82. };
        text(ui, r.left(), y, name, 15., MUTED);
        let mut value = typed::rest(at, *range.start(), step);
        let track = r.width() - words - 40.;
        ui.spacing_mut().slider_width = track - 8.;
        let slider = Slider::new(&mut value, range.clone())
            .step_by(step)
            .show_value(false);
        let bar = rect(r.left() + (words - 2.).max(0.), y - 14., track, 28.);
        let moved = ui.put(bar, slider);
        let place = Rect::from_min_max(
            pos2(r.right() - 41., y - 13.),
            pos2(r.right() + 2., y + 13.),
        );
        let typed = typed::number(ui, (name, ""), place, at, &range, step);
        if moved.double_clicked() {
            return Some(usual);
        }
        typed.or(moved.changed().then_some(value))
    }
    /// Movement, size and words in a finished video.
    fn picture_page(&mut self, ui: &mut Ui, x: f32, w: f32) {
        let look = self.project.as_ref().unwrap().edit.look.clone();
        type Change = Box<dyn FnOnce(&mut edit::Look)>;
        let mut edited: Option<Change> = None;
        let halves = [("Whole video", false), ("This piece", true)];
        if let Some(single) = Self::choices(ui, (x, 214., w), Some(self.single), &halves) {
            self.single = single;
        }
        if self.single {
            self.shot_page(ui, x, w);
            return;
        }
        text(ui, x, 271., "Motion blur", 15., MUTED);
        let blurs = [("Off", 0), ("Light", 25), ("Natural", 50), ("Full", 100)];
        if let Some(blur) = Self::choices(ui, (x + 92., 254., w - 92.), Some(look.blur), &blurs) {
            self.change(|e| {
                e.share = true;
                e.look.blur = blur;
            });
        }
        let half = (w - 14.) * 0.5;
        let cell = |i: usize| {
            rect(
                x + (i % 2) as f32 * (half + 14.),
                292. + (i / 2) as f32 * 30.,
                half,
                28.,
            )
        };
        let zoom = look.zoom as f32;
        if let Some(v) = Self::slide(ui, cell(0), "Zoom %", zoom, 100.0..=300., (5., 100.)) {
            edited = Some(Box::new(move |l| l.zoom = v as u32));
        }
        let speed = look.speed as f32;
        if let Some(v) = Self::slide(ui, cell(1), "Speed %", speed, 25.0..=200., (5., 100.)) {
            edited = Some(Box::new(move |l| l.speed = v as u32));
        }
        let sharpen = look.sharpen as f32;
        if let Some(v) = Self::slide(ui, cell(2), "Sharpen", sharpen, 0.0..=100., (5., 0.)) {
            edited = Some(Box::new(move |l| l.sharpen = v as i32));
        }
        if let Some(edit) = edited {
            self.touch(|e| {
                e.share = true;
                edit(&mut e.look);
            });
        }
        if button(ui, cell(3), work::upscaling(), look.rtx) {
            self.change(|e| {
                e.share = true;
                e.look.rtx = !e.look.rtx;
            });
        }
        if button(ui, cell(4), "Fade out at the end", look.ending) {
            self.change(|e| {
                e.share = true;
                e.look.ending = !e.look.ending;
            });
        }
    }
    /// Speed, zoom and start of the piece under the playhead.
    fn shot_page(&mut self, ui: &mut Ui, x: f32, w: f32) {
        let piece = self.piece();
        let shot = *self.project.as_ref().unwrap().edit.shot(piece);
        let speeds = [("25%", 25), ("50%", 50), ("100%", 100), ("200%", 200)];
        let own = |i: usize| rect(x + w - 262. + i as f32 * 88., 254., 86., 34.);
        if button(ui, own(0), "Replay", false) {
            self.replay();
            return;
        }
        if button(ui, own(1), "Velocity", false) {
            let at = self.position() as i64;
            let fps = self.project.as_ref().unwrap().clip.fps;
            let mut found = None;
            self.change(|e| found = e.ramp(at, fps));
            self.note = match found {
                Some(_) => "Slow here, fast on both sides".into(),
                None => "There is too little room around this moment".into(),
            };
            return;
        }
        // Another press holds it longer, and the last one lets go.
        let label = match shot.hold {
            0 => "Freeze".to_owned(),
            _ => format!("{:.1} s", shot.still()),
        };
        if button(ui, own(2), label, shot.hold > 0) {
            let at = self.position() as i64;
            self.change(|e| {
                e.share = true;
                let (here, frame) = e.source(at);
                let first = e.spans[here][0] == frame;
                let on = e.shot(here).hold;
                let piece = if on == 0 && !first && e.split(at) {
                    here + 1
                } else {
                    here
                };
                e.shot_mut(piece).hold = match on {
                    0 => 10,
                    10 => 20,
                    20 => 30,
                    30 => 5,
                    _ => 0,
                };
            });
            return;
        }
        if let Some(speed) = Self::choices(ui, (x, 254., w - 268.), Some(shot.speed), &speeds) {
            self.change(|e| {
                e.share = true;
                e.shot_mut(piece).speed = speed;
            });
        }
        let half = (w - 14.) * 0.5;
        let cell = |i: usize| rect(x + i as f32 * (half + 14.), 294., half, 32.);
        let speed = shot.speed as f32;
        if let Some(v) = Self::slide(ui, cell(0), "Speed %", speed, 10.0..=400., (5., 100.)) {
            self.touch(|e| {
                e.share = true;
                e.shot_mut(piece).speed = v as u32;
            });
        }
        let zoom = shot.zoom as f32;
        if let Some(v) = Self::slide(ui, cell(1), "Zoom %", zoom, 100.0..=400., (5., 100.)) {
            self.touch(|e| {
                e.share = true;
                e.shot_mut(piece).zoom = v as u32;
            });
        }
        text(ui, x, 351., "Starts with", 15., MUTED);
        let ways = [
            ("Cut", Enter::Cut),
            ("Black", Enter::Black),
            ("Flash", Enter::White),
            ("Blend", Enter::Blend),
        ];
        let room = w - 92.;
        let wide = room * 4. / 6.;
        for (i, (name, on)) in [("Punch", shot.punch), ("Shake", shot.shake)]
            .into_iter()
            .enumerate()
        {
            let step = (room - wide + 2.) / 2.;
            let r = rect(x + 92. + wide + 6. + i as f32 * step, 334., step - 6., 34.);
            if button(ui, r, name, on) {
                self.change(|e| {
                    e.share = true;
                    let shot = e.shot_mut(piece);
                    let which = if i == 0 {
                        &mut shot.punch
                    } else {
                        &mut shot.shake
                    };
                    *which = !*which;
                });
            }
        }
        if let Some(enter) = Self::choices(ui, (x + 92., 334., wide), Some(shot.enter), &ways) {
            self.change(|e| {
                e.share = true;
                e.shot_mut(piece).enter = enter;
            });
        }
    }
    /// Remove the chosen song or layer.
    fn discard(&mut self) -> bool {
        let pick = std::mem::take(&mut self.pick);
        let p = self.project.as_ref().unwrap();
        match pick {
            Pick::Song(i) if i < p.edit.look.songs.len() => self.change(|e| {
                e.look.songs.remove(i);
            }),
            Pick::Layer(i) if i < p.edit.look.layers.len() => {
                self.faces.clear();
                self.change(|e| {
                    e.look.layers.remove(i);
                });
            }
            Pick::Inputs if p.edit.look.keys.is_some() => self.change(|e| e.look.keys = None),
            Pick::Webcam if p.edit.look.cam.is_some() => self.change(|e| e.look.cam = None),
            Pick::Cutout(i) if i < p.edit.look.cutouts.len() => self.change(|e| {
                e.look.cutouts.remove(i);
            }),
            _ => return false,
        }
        true
    }
    /// Put a new layer at the playhead for a few seconds.
    fn add_layer(&mut self, layer: Layer) {
        let p = self.project.as_ref().unwrap();
        if p.edit.look.layers.len() >= layers::MOST {
            self.note = "There is no room for more layers".into();
            return;
        }
        let from = p.edit.source(self.position() as i64).1;
        let to = (from + i64::from(p.clip.fps) * 3).min(p.clip.frames);
        self.pick = Pick::Layer(p.edit.look.layers.len());
        self.change(|e| {
            e.share = true;
            e.look.layers.push(Layer {
                from: from.min(to - 1),
                to,
                motion: 1,
                ..layer
            });
        });
    }
    /// Pick clips for the end of the timeline, or to start one with.
    pub fn choose(&mut self) {
        if self.adding.is_some() {
            return;
        }
        let used = self.project.as_ref().map_or(0, |p| p.edit.spans.len());
        if used >= edit::MOST_PIECES {
            self.note = "This timeline has all the pieces it can hold".into();
            return;
        }
        self.pause();
        self.choosing = Some(library::Chooser::new(edit::MOST_PIECES - used));
    }
    /// Files from another program. Videos go on the timeline, sounds and
    /// pictures over it.
    pub fn receive_files(&mut self, ctx: &Context, files: Vec<PathBuf>) {
        let mut videos = vec![];
        for file in files {
            let Some(kind) = Kind::of(&file) else {
                self.note = "Studio takes MP4 and MOV videos, sounds and pictures".into();
                continue;
            };
            match kind {
                Kind::Video => videos.push(file),
                _ if self.project.is_none() => self.note = "Open or drop a video first".into(),
                Kind::Sound => self.put_song(file, None),
                Kind::Picture => self.put_picture(file),
            }
        }
        if !videos.is_empty() {
            self.gather(ctx, videos);
        }
    }
    /// Leave the open clip and start a timeline with these.
    pub fn start_with(&mut self, ctx: &Context, files: Vec<PathBuf>) {
        if self.adding.is_some() {
            self.note = "Another clip is being added".into();
            return;
        }
        self.close();
        self.parked = None;
        self.project = None;
        self.chosen = None;
        self.origin = None;
        self.note.clear();
        self.gather(ctx, files);
    }
    /// Put videos behind the last piece, or start with them.
    pub fn gather(&mut self, ctx: &Context, mut files: Vec<PathBuf>) {
        if files.is_empty() || self.adding.is_some() {
            return;
        }
        let used = match &self.project {
            Some(p) => p.edit.spans.len(),
            None if self.movie.is_some() => {
                self.note = "Wait until this clip is open".into();
                return;
            }
            None => 0,
        };
        if used + files.len() > edit::MOST_PIECES {
            self.note = format!("A timeline holds {} pieces", edit::MOST_PIECES);
            return;
        }
        if let Some(p) = &self.project {
            let (source, title) = (p.path.clone(), p.title.clone());
            self.append(ctx, source, title, files, true);
            return;
        }
        let first = files.remove(0);
        let title = first.file_stem().unwrap_or_default().to_string_lossy();
        let title = title.into_owned();
        let known = || matches!(origin::find(&self.home, &first), origin::Found::Here(_));
        if files.is_empty() && (inspect(&first).is_some() || known()) {
            self.open(first, title);
        } else {
            self.append(ctx, first, title, files, false);
        }
    }
    /// Choose a sound file, or another one for the same place.
    fn add_song(&mut self, instead: Option<usize>) {
        let Ok(Some(file)) = player::pick(self.owner, 5) else {
            return;
        };
        match instead {
            Some(i) => {
                self.deaf.clear();
                self.change(|e| {
                    let song = &mut e.look.songs[i];
                    (song.file, song.from) = (file, 0.);
                });
            }
            None => self.put_song(file, None),
        }
    }
    /// One of the built-in effects at the playhead.
    fn add_effect(&mut self, name: &str) {
        match sfx::file(&self.home, name) {
            Ok(file) => self.put_song(file, Some(sfx::lead(name))),
            Err(_) => self.note = "Could not make this sound".into(),
        }
    }
    /// The first song plays under the whole video. Others start at the
    /// playhead, and an effect this long before it.
    fn put_song(&mut self, file: PathBuf, effect: Option<f64>) {
        let at = self.position();
        let Some(p) = &self.project else {
            return;
        };
        let count = p.edit.look.songs.len();
        if count >= edit::MOST_SONGS {
            self.note = format!("There is room for {} sounds", edit::MOST_SONGS);
            return;
        }
        let mut song = edit::Song::new(file);
        if count > 0 || effect.is_some() {
            let at = p.edit.pace(p.clip.fps).seconds(at) - effect.unwrap_or(0.);
            song = edit::Song {
                at: at.max(0.) as f32,
                level: 100,
                clip: 100,
                fade: 0.3,
                ..song
            };
        }
        self.deaf.clear();
        self.page = Page::Layers;
        self.pick = Pick::Song(count);
        self.change(|e| {
            e.share = true;
            e.look.songs.push(song);
        });
    }
    fn add_picture(&mut self, instead: Option<usize>) {
        let Ok(Some(file)) = player::pick(self.owner, 6) else {
            return;
        };
        if let Some(i) = instead {
            self.change(|e| e.look.layers[i].file = Some(file));
        } else {
            self.put_picture(file);
        }
    }
    fn put_picture(&mut self, file: PathBuf) {
        self.page = Page::Layers;
        self.add_layer(Layer {
            file: Some(file),
            size: 30.,
            y: 50.,
            ..Layer::default()
        });
    }
    /// Show a part of the game once more. First choose which.
    fn add_cutout(&mut self) {
        let count = (self.project.as_ref()).map_or(0, |p| p.edit.look.cutouts.len());
        if count >= edit::MOST_CUTOUTS {
            self.note = format!("There is room for {} parts", edit::MOST_CUTOUTS);
            return;
        }
        self.change(|e| {
            e.share = true;
            e.look.cutouts.push(edit::Cutout {
                upright: e.look.upright,
                ..edit::Cutout::default()
            });
        });
        self.pick = Pick::Cutout(count);
        self.page = Page::Layers;
        self.aiming = true;
    }
    /// Put the webcam on the video, or take it off.
    fn toggle_webcam(&mut self) {
        let on = (self.project.as_ref()).is_some_and(|p| p.edit.look.cam.is_some());
        if !on && self.filmed.is_none() {
            self.note = "This clip has no webcam. Choose one in Settings before you play.".into();
            return;
        }
        let place = (!on).then(|| self.usual_camera());
        self.pick = if on { Pick::Nothing } else { Pick::Webcam };
        self.change(|e| {
            e.share |= !on;
            e.look.cam = place;
        });
    }
    /// Put the input overlay on the video, or take it off.
    fn toggle_inputs(&mut self) {
        let on = (self.project.as_ref()).is_some_and(|p| p.edit.look.keys.is_some());
        if !on && self.pressed.is_none() {
            self.note = if self.saves_inputs {
                "This clip has no inputs. New ones will.".into()
            } else {
                "This clip has no inputs. Turn on Input overlay in Settings first.".into()
            };
            return;
        }
        let place = (!on).then(|| self.usual_place());
        self.pick = if on { Pick::Nothing } else { Pick::Inputs };
        self.change(|e| {
            e.share |= !on;
            e.look.keys = place;
        });
    }
    /// Words, pictures and a song over a finished video.
    fn layers_page(&mut self, ui: &mut Ui, x: f32, w: f32, blocked: bool) {
        let look = self.project.as_ref().unwrap().edit.look.clone();
        let third = |i: usize, y: f32| rect(x + i as f32 * (w + 6.) / 3., y, (w - 12.) / 3., 34.);
        let part = |i: usize| rect(x + i as f32 * (w + 6.) / 6., 214., (w - 30.) / 6., 34.);
        // A narrow panel has no room for the signs.
        let plus = |name: &str| format!("{}{name}", if w < 440. { "" } else { "+ " });
        let camera = if w < 440. { "Cam" } else { "Webcam" };
        if button(ui, part(5), camera, look.cam.is_some()) {
            self.toggle_webcam();
            return;
        }
        if button(ui, part(4), "Inputs", look.keys.is_some()) {
            self.toggle_inputs();
            return;
        }
        if button(ui, part(0), plus("Text"), false) {
            self.add_layer(Layer {
                text: "Your text".into(),
                size: 8.,
                y: 70.,
                ..Layer::default()
            });
            return;
        }
        let pictures = ui.id().with("pictures");
        if button(ui, part(1), plus("Picture"), false) {
            bloom::toggle(ui.ctx(), pictures, part(1));
        }
        let kinds = [
            bloom::Choice::new("From a file", "a logo, an emote", false),
            bloom::Choice::new("Part of the game", "the map, the score", false),
        ];
        match bloom::menu(ui, pictures, 300., &kinds) {
            Some(0) => {
                self.add_picture(None);
                return;
            }
            Some(_) => {
                self.add_cutout();
                return;
            }
            None => {}
        }
        let sounds = ui.id().with("sounds");
        if button(ui, part(2), plus("Audio"), false) {
            bloom::toggle(ui.ctx(), sounds, part(2));
        }
        let mut list = vec![bloom::Choice::new("From a file", "songs, voice", false)];
        list.extend(sfx::NAMES.map(|(name, about)| bloom::Choice::new(name, about, false)));
        match bloom::menu(ui, sounds, 290., &list) {
            Some(0) => {
                self.add_song(None);
                return;
            }
            Some(i) => {
                self.add_effect(sfx::NAMES[i - 1].0);
                return;
            }
            None => {}
        }
        if button(ui, part(3), plus("Clip"), self.adding.is_some()) {
            self.choose();
            return;
        }
        let half = (w - 14.) * 0.5;
        let cell = |i: usize, y: f32| rect(x + i as f32 * (half + 14.), y, half, 30.);
        match self.pick {
            Pick::Song(i) if i < look.songs.len() => {
                let song = look.songs[i].clone();
                let tune = tuned(&self.tunes, &song.file);
                let name = song.file.file_stem().unwrap_or_default().to_string_lossy();
                let room = (w / 9.) as usize;
                text(ui, x, 264., recorder::short(&name, room), 15., WHITE);
                if let Some(pace) = tune.and_then(|t| t.pace) {
                    right(ui, x + w, 264., format!("{pace:.0} BPM"), 14., MUTED);
                }
                let most = tune.map_or(60., |t| (t.seconds() - 1.).max(1.));
                let ready = tune.is_some_and(|t| t.pace.is_some());
                type Change = fn(&mut edit::Song, f32);
                type Row = (&'static str, f32, f32, (f64, f32), Change);
                let sliders: [Row; 4] = [
                    ("Volume %", song.level as f32, 200., (5., 80.), |s, v| {
                        s.level = v as u32
                    }),
                    ("Clip %", song.clip as f32, 200., (5., 60.), |s, v| {
                        s.clip = v as u32
                    }),
                    ("Start at", song.from, most, (0.1, 0.), |s, v| s.from = v),
                    ("Fade out", song.fade, 10., (0.1, 1.), |s, v| s.fade = v),
                ];
                for (k, (name, now, most, step, set)) in sliders.into_iter().enumerate() {
                    let r = cell(k % 2, 278. + (k / 2) as f32 * 30.);
                    let now = now.min(most);
                    if let Some(v) = Self::slide(ui, r, name, now, 0.0..=most, step) {
                        self.touch(|e| {
                            set(&mut e.look.songs[i], v);
                        });
                    }
                }
                let cut = ui
                    .add_enabled_ui(ready, |ui| {
                        button(ui, third(0, 340.), "Cut on beats", false)
                    })
                    .inner;
                if cut {
                    self.cut_on_beats(i);
                }
                if button(ui, third(1, 340.), "Other file", false) {
                    self.add_song(Some(i));
                }
                if button(ui, third(2, 340.), "Remove", false) {
                    self.discard();
                }
            }
            Pick::Layer(i) if i < look.layers.len() => {
                let layer = look.layers[i].clone();
                let quarter =
                    |k: usize, y: f32| rect(x + k as f32 * (w + 6.) / 4., y, (w - 18.) / 4., 34.);
                if layer.file.is_some() {
                    let name = recorder::short(&layer.name(), (w / 9.) as usize);
                    text(ui, x, 270., name, 16., WHITE);
                } else {
                    self.words(ui, rect(x, 252., w, 36.), i, &layer, blocked);
                }
                let set = |s: &mut Self, change: &dyn Fn(&mut Layer)| {
                    s.touch(|e| change(&mut e.look.layers[i]));
                };
                let range = if layer.file.is_some() {
                    5.0..=100.
                } else {
                    2.0..=30.
                };
                let usual = if layer.file.is_some() { 30. } else { 8. };
                let y = 293.;
                if let Some(v) =
                    Self::slide(ui, cell(0, y), "Size %", layer.size, range, (0.5, usual))
                {
                    set(self, &|l| l.size = v);
                }
                if layer.file.is_some() {
                    let now = layer.opacity as f32;
                    if let Some(v) =
                        Self::slide(ui, cell(1, y), "Opacity", now, 0.0..=100., (5., 100.))
                    {
                        set(self, &|l| l.opacity = v as u32);
                    }
                    if button(ui, quarter(0, 330.), "Replace", false) {
                        self.add_picture(Some(i));
                    }
                } else {
                    let step = half / layers::COLORS.len() as f32;
                    for (k, [r, g, b]) in layers::COLORS.into_iter().enumerate() {
                        let middle = pos2(cell(1, y).left() + (k as f32 + 0.5) * step, y + 15.);
                        let spot = Rect::from_center_size(middle, Vec2::splat(step));
                        let hit = interaction(ui, spot, &format!("Colour {}", k + 1));
                        let size = if hit.hovered() { 9. } else { 8. };
                        let ring = if layer.color == k { 255 } else { 60 };
                        let edge = Stroke::new(1.6_f32, Color32::from_white_alpha(ring));
                        ui.painter()
                            .circle(middle, size, Color32::from_rgb(r, g, b), edge);
                        if hit.clicked() {
                            set(self, &|l| l.color = k);
                        }
                    }
                    if button(ui, quarter(0, 330.), layers::FONTS[layer.font].0, false) {
                        set(self, &|l| l.font = (l.font + 1) % layers::FONTS.len());
                    }
                    if button(ui, quarter(1, 330.), layers::STYLES[layer.style], false) {
                        set(self, &|l| l.style = (l.style + 1) % layers::STYLES.len());
                    }
                }
                if button(ui, quarter(2, 330.), layers::MOTIONS[layer.motion], false) {
                    set(self, &|l| l.motion = (l.motion + 1) % layers::MOTIONS.len());
                }
                if button(ui, quarter(3, 330.), "Remove", false) {
                    self.discard();
                }
            }
            Pick::Cutout(i) if i < look.cutouts.len() => {
                let cutout = look.cutouts[i].clone();
                text(ui, x, 270., "Part of the game", 16., WHITE);
                let size = cutout.size;
                if let Some(v) =
                    Self::slide(ui, cell(0, 293.), "Size %", size, inputs::SIZES, (1., 30.))
                {
                    self.touch(|e| e.look.cutouts[i].size = v);
                }
                let third =
                    |i: usize| rect(x + i as f32 * (w + 6.) / 3., 330., (w - 12.) / 3., 34.);
                let label = if self.aiming { "Done" } else { "Choose part" };
                if button(ui, third(0), label, self.aiming) {
                    self.aiming = !self.aiming;
                }
                if button(ui, third(1), "Round", cutout.round) {
                    self.change(|e| e.look.cutouts[i].round = !cutout.round);
                }
                if button(ui, third(2), "Remove", false) {
                    self.discard();
                }
            }
            Pick::Webcam if look.cam.is_some() => {
                let place = look.cam.clone().unwrap();
                text(ui, x, 270., "Your webcam", 16., WHITE);
                if let Some(v) = Self::slide(
                    ui,
                    cell(0, 293.),
                    "Size %",
                    place.size,
                    inputs::SIZES,
                    (1., 22.),
                ) {
                    self.touch(|e| e.look.cam.iter_mut().for_each(|p| p.size = v));
                }
                let quarter =
                    |i: usize| rect(x + i as f32 * (w + 6.) / 4., 330., (w - 18.) / 4., 34.);
                if button(ui, quarter(0), "Circle", place.round) {
                    self.change(|e| e.look.cam.iter_mut().for_each(|p| p.round = !p.round));
                }
                if button(ui, quarter(1), "Mirror", place.mirror) {
                    self.change(|e| e.look.cam.iter_mut().for_each(|p| p.mirror = !p.mirror));
                }
                if button(ui, quarter(2), "Next corner", false) {
                    let ratio = look.ratio();
                    self.change(|e| {
                        let Some(place) = &mut e.look.cam else {
                            return;
                        };
                        // Clockwise, a little away from the edges.
                        (place.x, place.y) = match (place.x > 50., place.y > 50.) {
                            (false, false) => (100., 0.),
                            (true, false) => (100., 100.),
                            (true, true) => (0., 100.),
                            (false, true) => (0., 0.),
                        };
                        place.settle(ratio, 1.);
                        place.x += (50. - place.x).signum() * 1.5;
                        place.y += (50. - place.y).signum() * 1.5 * ratio.max(1.);
                    });
                }
                if button(ui, quarter(3), "Remove", false) {
                    self.discard();
                }
            }
            Pick::Inputs if look.keys.is_some() => {
                let place = look.keys.clone().unwrap();
                text(ui, x, 270., "Keys and buttons you pressed", 16., WHITE);
                let set = |s: &mut Self, change: &dyn Fn(&mut inputs::Place)| {
                    s.touch(|e| e.look.keys.iter_mut().for_each(change));
                };
                let sizes = inputs::SIZES;
                if let Some(v) =
                    Self::slide(ui, cell(0, 293.), "Size %", place.size, sizes, (1., 25.))
                {
                    set(self, &|p| p.size = v);
                }
                let now = place.opacity as f32;
                if let Some(v) =
                    Self::slide(ui, cell(1, 293.), "Opacity", now, 10.0..=100., (5., 100.))
                {
                    set(self, &|p| p.opacity = v as u32);
                }
                let corners = [
                    ("Left", 0., 100.),
                    ("Middle", 50., 100.),
                    ("Right", 100., 100.),
                ];
                for (i, (name, px, py)) in corners.into_iter().enumerate() {
                    let quarter = rect(x + i as f32 * (w + 6.) / 4., 330., (w - 18.) / 4., 34.);
                    if button(ui, quarter, name, false) {
                        let ratio = look.ratio();
                        self.change(|e| {
                            if let Some(place) = &mut e.look.keys {
                                (place.x, place.y) = (px, py);
                                // A little away from the edges.
                                place.settle(ratio, 1.);
                                place.x += (50. - place.x).signum() * 1.5 * f32::from(px != 50.);
                                place.y -= 2.;
                            }
                        });
                    }
                }
                let last = rect(x + 3. * (w + 6.) / 4., 330., (w - 18.) / 4., 34.);
                if button(ui, last, "Remove", false) {
                    self.discard();
                }
            }
            _ => {
                for (i, line) in [
                    "Put words, pictures, songs and sounds over the video.",
                    "Drop files here too. Drag them on the picture and the timeline.",
                ]
                .into_iter()
                .enumerate()
                {
                    text(ui, x, 276. + i as f32 * 22., line, 15., MUTED);
                }
            }
        }
    }
    fn words(&mut self, ui: &mut Ui, field: Rect, i: usize, layer: &Layer, blocked: bool) {
        surface(ui, field, 18, Surface::Well);
        let mut words = layer.text.clone();
        let entry = ui.add_enabled_ui(!blocked, |ui| {
            ui.put(
                field,
                TextEdit::singleline(&mut words)
                    .id_salt(("studio-words", i))
                    .frame(false)
                    .char_limit(200)
                    .margin(Margin::symmetric(16, 8))
                    .hint_text(RichText::new("Words").color(MUTED))
                    .font(FontId::proportional(16.)),
            )
        });
        if entry.inner.changed() {
            self.touch(|e| e.look.layers[i].text = words);
        }
        if entry.inner.lost_focus() {
            self.finish();
        }
    }
    /// Move the end of every piece to the nearest beat of the song.
    fn cut_on_beats(&mut self, song: usize) {
        let Some(p) = &self.project else {
            return;
        };
        let song = &p.edit.look.songs[song];
        let Some(tune) = tuned(&self.tunes, &song.file) else {
            return;
        };
        let end = song.end(p.edit.pace(p.clip.fps).length());
        let beats: Vec<f64> = (tune.beats.iter())
            .map(|b| f64::from(b - song.from + song.at))
            .filter(|b| (f64::from(song.at).max(0.001)..end).contains(b))
            .collect();
        let (fps, frames) = (p.clip.fps, p.clip.frames);
        self.change(|e| e.follow_beats(&beats, fps, frames));
    }
    fn regrade(&mut self, action: impl FnOnce(&mut grade::Grade)) {
        self.touch(|e| {
            e.share = true;
            action(&mut e.look.grade);
        });
    }
    /// Colour styles, light and wheels. All at once in the tall panel.
    fn color_page(&mut self, ui: &mut Ui, x: f32, w: f32, tall: bool) {
        let now = self.project.as_ref().unwrap().edit.look.grade.clone();
        let mut y = 214.;
        if !tall {
            let parts = [("Styles", 0), ("Light", 1), ("Wheels", 2)];
            if let Some(part) = Self::choices(ui, (x, y, w), Some(self.part), &parts) {
                self.part = part;
            }
            y += 40.;
        }
        let show = |part: usize| tall || self.part == part;
        let (styles, light, wheels) = (show(0), show(1), show(2));
        if styles {
            let list = grade::STYLES;
            let lit = list.iter().position(|name| grade::style(name) == now);
            for row in 0..2 {
                let names: Vec<_> = (row * 4..row * 4 + 4).map(|i| (list[i], i)).collect();
                if let Some(i) = Self::choices(ui, (x, y, w), lit, &names) {
                    self.change(|e| {
                        e.share = true;
                        e.look.grade = grade::style(list[i]);
                    });
                }
                y += 38.;
            }
            y += 12.;
        }
        if wheels {
            let across = (w - 32.) / 3.;
            let size = if tall { across - 6. } else { 78. };
            for (i, name) in grade::WHEELS.into_iter().enumerate() {
                let middle = x + across * 0.5 + i as f32 * (across + 16.);
                let circle =
                    Rect::from_center_size(pos2(middle, y + size * 0.5), Vec2::splat(size));
                if let Some(to) = wheel(ui, circle, name, now.wheels[i]) {
                    self.regrade(|g| g.wheels[i] = to);
                }
                let line = y + size + 13.;
                let mut level = typed::rest(now.wheels[i][2], -100., 1.);
                ui.spacing_mut().slider_width = across - 14.;
                let bar = rect(middle - across * 0.5, line - 12., across, 24.);
                let slider = Slider::new(&mut level, -100.0..=100.)
                    .step_by(1.)
                    .show_value(false);
                let moved = ui.push_id(name, |ui| ui.put(bar, slider)).inner;
                if moved.double_clicked() {
                    self.regrade(|g| g.wheels[i][2] = 0.);
                } else if moved.changed() {
                    self.regrade(|g| g.wheels[i][2] = level);
                }
                let (left, end) = (middle - across * 0.5 + 2., middle + across * 0.5);
                text(ui, left, line + 21., name, 14., MUTED);
                let place = rect(end - 44., line + 9., 44., 24.);
                let at = now.wheels[i][2];
                if let Some(v) = typed::number(ui, (name, ""), place, at, &(-100.0..=100.), 1.) {
                    self.regrade(|g| g.wheels[i][2] = v);
                }
            }
            y += size + 50.;
        }
        if light {
            let half = (w - 14.) * 0.5;
            for (i, (name, field)) in grade::SLIDERS.into_iter().enumerate() {
                let r = rect(
                    x + (i % 2) as f32 * (half + 14.),
                    y + (i / 2) as f32 * 30.,
                    half,
                    28.,
                );
                let at = *field(&mut now.clone());
                if let Some(v) = Self::slide(ui, r, name, at, -100.0..=100., (1., 0.)) {
                    self.regrade(|g| *field(g) = v);
                }
            }
            y += 4. * 30. + 10.;
        }
        if !tall && !styles {
            return;
        }
        let third = (w - 12.) / 3.;
        let at = |i: usize| rect(x + i as f32 * (third + 6.), y, third, 34.);
        let name = now
            .file
            .as_ref()
            .and_then(|f| Some(recorder::short(&f.file_stem()?.to_string_lossy(), 13)));
        let lit = name.is_some();
        if button(ui, at(0), name.unwrap_or("Load LUT…".into()), lit) {
            if lit {
                self.change(|e| e.look.grade.file = None);
            } else if let Ok(Some(path)) = player::pick(self.owner, 4) {
                if grade::Cube::load(&path).is_some() {
                    self.change(|e| {
                        e.share = true;
                        e.look.grade.file = Some(path);
                    });
                } else {
                    self.note = "Not a 3D .cube table".into();
                }
            }
        }
        if button(ui, at(1), "Reset", false) {
            self.change(|e| e.look.grade = grade::style("Original"));
        }
        let held = at(2);
        let compare = interaction(ui, held, "Compare with the original");
        self.comparing = compare.is_pointer_button_down_on();
        surface(
            ui,
            held,
            17,
            Surface::Control(f32::from(self.comparing || compare.hovered())),
        );
        ui.painter().text(
            held.center(),
            Align2::CENTER_CENTER,
            if self.comparing {
                "Original"
            } else {
                "Hold to compare"
            },
            FontId::proportional(15.),
            WHITE,
        );
        if lit && tall {
            let r = rect(x, y + 38., w, 26.);
            if let Some(v) = Self::slide(ui, r, "LUT %", now.amount, 0.0..=100., (1., 100.)) {
                self.regrade(|g| g.amount = v);
            }
        }
    }
    fn page(&mut self, ui: &mut Ui, page: Page, at: (f32, f32), tall: bool, rest: (&Path, bool)) {
        let (x, w) = at;
        match page {
            Page::Edit => self.edit_page(ui, x, w, rest.0),
            Page::Share => self.share_page(ui, x, w),
            Page::Picture => self.picture_page(ui, x, w),
            Page::Color => self.color_page(ui, x, w, tall),
            Page::Layers => self.layers_page(ui, x, w, rest.1),
        }
    }
    fn tools(&mut self, ui: &mut Ui, area: Rect, folder: &Path, blocked: bool) -> bool {
        let (x, all) = (area.left() + 28., area.width() - 57.);
        // Wide panels show two pages next to each other.
        let second = ((area.width() - 800.) / 60.).clamp(0., 1.);
        let w = if second > 0. { (all - 32.) * 0.5 } else { all };
        let p = self.project.as_ref().unwrap();
        let fps = f64::from(p.clip.fps);
        let title = recorder::short(&p.title, ((all - 118.) / 7.8) as usize);
        text(ui, x, 163., title, 16., WHITE);
        let library = button(ui, rect(x + all - 100., 102., 100., 38.), "Library", false);
        // Close to the menu of pages where the panel is narrow.
        let wide = (all - 306.).clamp(98., 120.);
        if self.timelines(ui, rect(x + all - 108. - wide, 102., wide, 38.)) {
            return library;
        }
        let p = self.project.as_ref().unwrap();
        let pieces = p.edit.spans.len();
        let summary = format!(
            "{} of {}   ·   {} piece{}{}",
            time(p.edit.pace(p.clip.fps).length() * fps, fps),
            time(p.clip.frames as f64, fps),
            pieces,
            if pieces == 1 { "" } else { "s" },
            if all > 460. {
                "   ·   Original kept"
            } else {
                ""
            }
        );
        text(ui, x, 187., summary, 15., MUTED);
        let sounds = !p.edit.sounds.is_empty();
        self.preset_menu(ui, rect(x + all - 100., 150., 100., 34.));
        let sections: Vec<_> = (Page::ALL.iter())
            .map(|(name, page)| bloom::Choice::new(*name, page.about(), *page == self.page))
            .collect();
        let place = rect(x - 6., 98., 190., 46.);
        if let Some(i) = bloom::heading(ui, place, self.page.name(), 330., &sections) {
            self.page = Page::ALL[i].1;
        }
        let tall = area.height() > 600.;
        let page = self.page;
        // A new section glides in from the side it lies on.
        let now = ui.input(|i| i.time);
        let index = |page| Page::ALL.iter().position(|(_, p)| *p == page).unwrap() as f32;
        if self.turned.0 != page {
            let way = (index(page) - index(self.turned.0)).signum();
            self.turned = (page, now, way);
        }
        let still = ui.style().animation_time == 0. || optics::Frame::get(ui.ctx()).light;
        let part = ((now - self.turned.1) as f32 / 0.24).clamp(0., 1.);
        let part = if still { 1. } else { 1. - (1. - part).powi(3) };
        if part < 1. {
            ui.ctx().request_repaint();
        }
        let from = x + 26. * (1. - part) * self.turned.2;
        ui.push_id("page", |ui| {
            ui.multiply_opacity(part);
            self.page(ui, page, (from, w), tall, (folder, blocked));
        });
        if second > 0. {
            let (name, page) = page.companion();
            let left = x + w + 32.;
            let mut side = ui.new_child(UiBuilder::new().id_salt("companion"));
            side.set_clip_rect(ui.clip_rect());
            side.multiply_opacity(second);
            text(&side, left, 189., name, 18., WHITE);
            side.painter().line_segment(
                [
                    pos2(left - 16., 176.),
                    pos2(left - 16., area.bottom() - 26.),
                ],
                Stroke::new(1_f32, Color32::from_white_alpha(20)),
            );
            self.page(&mut side, page, (left, w), false, (folder, blocked));
        }
        let share = self.project.as_ref().unwrap().edit.share;
        let label = if share {
            "Export for sharing"
        } else {
            "Export"
        };
        let foot = area.bottom();
        if std::mem::take(&mut self.show_posts) {
            let posts = folder.join(edit::TIKTOK);
            self.note = if !posts.is_dir() {
                "Export first. The copy goes in its own folder".into()
            } else if recorder::open_folder(&posts).is_err() {
                "Could not open the TikTok folder".into()
            } else {
                String::new()
            };
        }
        let own = self.saves_to().is_some();
        // The clip itself can have the changes, or a new video.
        let wide = if own { (w - 8.) * 0.56 } else { w };
        if own {
            let r = rect(x + wide + 8., foot - 104., w - wide - 8., 44.);
            if button(ui, r, "Save to clip", false) {
                if self.changed() {
                    self.asked = Some(true);
                } else {
                    self.note = "Nothing has changed yet".into();
                }
            }
        }
        if button(ui, rect(x, foot - 104., wide, 44.), label, true) {
            self.asked = Some(false);
        }
        let busy = self.queue.busy();
        // Puts a finished GIF on the clipboard.
        self.sending(ui.ctx());
        let status = if !busy && !self.progress.is_empty() {
            self.progress.clone()
        } else if busy || self.note.is_empty() {
            self.queue.status()
        } else {
            self.note.clone()
        };
        let restore = self.has_original() && !busy;
        let status = if status.is_empty() {
            match self.page {
                _ if restore => "The original clip is kept.".into(),
                Page::Edit if self.plain => {
                    "Playback keeps the recorded sound levels. Export uses yours.".into()
                }
                Page::Edit if sounds => "Drag the dots on a track to fade. Shift fades all.".into(),
                Page::Share if share && self.moving_picture() => {
                    "Silent, up to 20 seconds and 640 pixels wide.".into()
                }
                Page::Share if share && self.tall() && self.lit => {
                    "Bright lights as the game had them. This preview stays SDR.".into()
                }
                Page::Share if share && self.tall() => match work::nvidia() {
                    true => "Bright lights by RTX. This preview stays SDR.",
                    false => "Bright lights are lifted. This preview stays SDR.",
                }
                .into(),
                Page::Share if share && self.modern() => {
                    "AV1 is sharper in small files. Old devices can't play it.".into()
                }
                Page::Share if share && self.posting() => {
                    "The copy plays slowly until it is posted.".into()
                }
                Page::Share if share => "Drag the picture to choose what stays in view.".into(),
                Page::Picture if self.single => {
                    "These belong to the piece under the playhead.".into()
                }
                Page::Picture => "Blur and sharpening show in the exported file.".into(),
                Page::Layers if self.aiming => {
                    "Drag the frame over the map, the score or anything else.".into()
                }
                Page::Layers
                    if matches!(self.pick, Pick::Inputs | Pick::Webcam | Pick::Cutout(_)) =>
                {
                    "Drag it to move it, or its corner to resize it.".into()
                }
                Page::Layers => "Hold Alt to place a layer without snapping.".into(),
                Page::Color => "Drag a wheel towards a colour. Double-click resets.".into(),
                _ => String::new(),
            }
        } else {
            recorder::short(&status, 34)
        };
        text(ui, x, foot - 30., status, 15., MUTED);
        let r = rect(x + w - 146., foot - 48., 146., 36.);
        if restore && button(ui, r, "Restore original", false) {
            self.restore(ui.ctx());
        }
        if busy
            && button(
                ui,
                rect(x + w - 100., foot - 48., 100., 36.),
                "Cancel",
                false,
            )
        {
            self.queue.cancel();
        }
        library
    }
    /// Sound levels and the tools that work on the whole clip.
    fn edit_page(&mut self, ui: &mut Ui, x: f32, w: f32, folder: &Path) {
        let edit = &self.project.as_ref().unwrap().edit;
        let sounds = edit.sounds.clone();
        // With several pieces, the sliders can belong to one of them.
        let several = edit.spans.len() > 1 && !sounds.is_empty();
        let piece = (several && self.single).then(|| self.piece());
        let loud = piece.map(|i| edit.shot(i).loud);
        if sounds.is_empty() {
            text(
                ui,
                x,
                232.,
                "This clip has no separate sound tracks",
                16.,
                MUTED,
            );
        }
        for (i, Sound { name, muted, level }) in sounds.iter().enumerate() {
            let y = 230. + i as f32 * (102. / sounds.len() as f32).min(36.);
            text(ui, x, y, name, 17., if *muted { MUTED } else { WHITE });
            let shown = loud.map_or(*level, |l| l.get(i).copied().unwrap_or(100).into());
            let mut value = typed::rest(shown as f32, 0., 5.);
            ui.spacing_mut().slider_width = w - 207.;
            let slider = Slider::new(&mut value, 0.0..=200.0)
                .step_by(5.)
                .show_value(false);
            let moved = ui.put(rect(x + 82., y - 14., w - 199., 28.), slider);
            let place = rect(x + w - 104., y - 13., 54., 26.);
            let typed = typed::number(ui, (name, "%"), place, shown as f32, &(0.0..=200.), 5.);
            if let Some(value) = typed.or(moved.changed().then_some(value)) {
                self.touch(|e| match piece {
                    Some(piece) => {
                        if let Some(v) = e.shot_mut(piece).loud.get_mut(i) {
                            *v = value as u16;
                        }
                    }
                    None => e.sounds[i].level = value as u32,
                });
            }
            let spot = Rect::from_center_size(pos2(x + w - 20., y), Vec2::splat(34.));
            let label = format!("{} {name}", if *muted { "Unmute" } else { "Mute" });
            if icon_button(ui, spot, &label, false, |p, c, ink| {
                icons::speaker(p, c, *muted, ink)
            }) {
                self.change(|e| e.sounds[i].muted = !e.sounds[i].muted);
            }
        }
        let tools = ["Highlights", "Marker", "Save frame", "This piece"];
        let count = if several { 4 } else { 3 };
        for (i, label) in tools.into_iter().take(count).enumerate() {
            let ready = i != 2 || self.still.is_none();
            let step = (w + 6.) / count as f32;
            let r = rect(x + i as f32 * step, 332., step - 6., 36.);
            let lit = i == 3 && piece.is_some();
            let hit = ui
                .add_enabled_ui(ready, |ui| button(ui, r, label, lit))
                .inner;
            match i {
                _ if !hit => {}
                0 => self.highlights(),
                1 => self.mark(),
                3 => self.single = !self.single,
                _ => self.snapshot(folder, ui.ctx()),
            }
        }
    }
}
/// A colour wheel. Dragging anywhere moves the dot by a little, so fine
/// changes are easy. Returns the new push and keeps the brightness.
fn wheel(ui: &Ui, r: Rect, name: &str, at: [f32; 3]) -> Option<[f32; 3]> {
    let hit = ui
        .interact(r, ui.id().with(("wheel", name)), Sense::click_and_drag())
        .on_hover_cursor(CursorIcon::Grab)
        .on_hover_text(name);
    let (c, radius) = (r.center(), r.width() * 0.5);
    let p = ui.painter();
    let mut mesh = Mesh::default();
    mesh.colored_vertex(c, Color32::from_gray(46));
    const PARTS: u32 = 48;
    for i in 0..PARTS {
        let turn = i as f32 / PARTS as f32 * std::f32::consts::TAU;
        let color = grade::push(turn.cos(), turn.sin())
            .map(|v| ((0.42 + v * 0.42).clamp(0., 1.) * 255.) as u8);
        let edge = c + vec2(turn.cos(), -turn.sin()) * (radius - 1.);
        mesh.colored_vertex(edge, Color32::from_rgb(color[0], color[1], color[2]));
        mesh.add_triangle(0, i + 1, (i + 1) % PARTS + 1);
    }
    p.add(Shape::mesh(mesh));
    let faint = Stroke::new(1_f32, Color32::from_white_alpha(26));
    p.hline(r.x_range().shrink(6.), c.y, faint);
    p.vline(c.x, r.y_range().shrink(6.), faint);
    let ring = if hit.hovered() || hit.dragged() {
        150
    } else {
        70
    };
    p.circle_stroke(
        c,
        radius - 0.5,
        Stroke::new(1.5_f32, Color32::from_white_alpha(ring)),
    );
    let dot = c + vec2(at[0], -at[1]) * (radius - 8.);
    p.circle(
        dot,
        5.5,
        WHITE,
        Stroke::new(2_f32, Color32::from_black_alpha(150)),
    );
    if hit.double_clicked() {
        return Some([0., 0., at[2]]);
    }
    if !hit.dragged() || hit.drag_delta() == Vec2::ZERO {
        return None;
    }
    let map = ui
        .ctx()
        .layer_transform_to_global(ui.layer_id())
        .unwrap_or_default();
    let by = hit.drag_delta() / map.scaling / (radius - 8.) * 0.7;
    let to = vec2(at[0] + by.x, at[1] - by.y);
    let to = to / to.length().max(1.);
    Some([to.x, to.y, at[2]])
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    #[test]
    fn bars_hold_on_to_the_nearest_place() {
        // The end is nearer to 100 than the start is to 40.
        assert_eq!(hold(&[30., 90.], 8., &[0., 40., 100.], 5.), Some((2., 40.)));
        assert_eq!(
            hold(&[30., 90.], 9., &[0., 45., 100.], 5.),
            Some((1., 100.))
        );
        assert_eq!(hold(&[90.], 3., &[0., 40., 100.], 5.), None);
    }
    #[test]
    fn a_song_that_is_shorter_than_the_video_ends_with_its_file() {
        let mut e = Edit::new(1200, &["Game".into()]);
        e.look.songs.push(edit::Song {
            at: 2.,
            from: 1.,
            ..edit::Song::new("C:/a.mp3".into())
        });
        let tune = |seconds: usize| tune::Tune {
            file: "C:/a.mp3".into(),
            tape: PathBuf::new(),
            peaks: vec![0; seconds * PEAKS],
            beats: vec![],
            pace: None,
        };
        assert_eq!(fitted(&e, &[tune(4)], 120)[0].long, 3.);
        assert_eq!(fitted(&e, &[tune(40)], 120)[0].long, 0.);
        assert_eq!(fitted(&e, &[], 120)[0].long, 0.);
    }
    #[test]
    fn sounds_at_the_same_time_get_their_own_rows() {
        let mut e = Edit::new(1200, &["Game".into()]);
        for (at, long) in [(0., 4.), (3., 0.), (5., 2.), (9., 0.), (12., 0.)] {
            e.look.songs.push(edit::Song {
                at,
                long,
                ..edit::Song::new("C:/a.mp3".into())
            });
        }
        let all = staves(&e, &[], 10.);
        assert_eq!(all[0], (0, [0., 4.]));
        assert_eq!(all[1], (1, [3., 10.]));
        assert_eq!(all[2], (0, [5., 7.]));
        assert_eq!(all[3], (0, [9., 10.]));
        // One that starts after the end is empty, and still there to drag.
        assert_eq!(all[4].1, [10., 10.]);
    }
    #[test]
    fn dropped_files_are_told_apart() {
        for (name, kind) in [
            ("a.MP4", Some(Kind::Video)),
            ("a.b.mov", Some(Kind::Video)),
            ("song.Mp3", Some(Kind::Sound)),
            ("voice.wav", Some(Kind::Sound)),
            ("me.PNG", Some(Kind::Picture)),
            ("notes.txt", None),
            ("mp4", None),
        ] {
            assert_eq!(Kind::of(Path::new(name)), kind, "{name}");
        }
        let mut s = Studio::default();
        s.receive_files(&Context::default(), vec!["a.txt".into()]);
        assert!(s.note.contains("MP4"));
        s.receive_files(&Context::default(), vec!["a.mp3".into()]);
        assert!(s.note.contains("video first") && s.project.is_none());
    }
    pub fn studio() -> Studio {
        let names = ["Game".to_owned(), "Mic".to_owned()];
        let clip = Clip {
            fps: 120,
            frame: edit::Frame::default(),
            frames: 1200,
            keys: (0..10).map(|k| k * 120).collect(),
            names: names.to_vec(),
            streams: [1, 2]
                .map(|stream| listen::Source { stream, padding: 0 })
                .to_vec(),
            reels: vec![],
        };
        Studio {
            project: Some(Project {
                path: PathBuf::new(),
                title: "Clip".into(),
                id: "clip:1:1".into(),
                key: "clip:1:1".into(),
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
    fn a_finished_video_opens_with_its_edit() {
        let dir = std::env::temp_dir().join(format!("vesper-origin-{}", std::process::id()));
        let moved = dir.join("moved");
        std::fs::create_dir_all(&moved).unwrap();
        let source = dir.join("Vesper-1-1.mp4");
        std::fs::write(&source, b"recording").unwrap();
        let mut s = studio();
        s.home = dir.clone();
        s.split(500);
        let p = s.project.as_mut().unwrap();
        (p.path, p.id) = (source.clone(), identity(&source).unwrap().0);
        p.key.clone_from(&p.id);
        p.edit.share = true;
        let made = p.edit.clone();
        s.export(&dir, false, false);
        let order = origin::order(
            (&source, "", 1),
            &s.project.as_ref().unwrap().clip,
            &made,
            vec![],
            &dir,
        );
        let video = dir.join(work::name_of(&order).unwrap());
        std::fs::write(&video, b"video").unwrap();
        let clip = s.project.as_ref().unwrap().clip.clone();
        // The clip gets another edit later. The video still has its own.
        s.split(800);
        s.open(video.clone(), "Video".into());
        assert_eq!(s.chosen.as_ref().unwrap().0, source);
        s.begin(clip.clone());
        let p = s.project.as_ref().unwrap();
        assert_eq!((&p.edit, p.undo.len()), (&made, 0));
        // Its changes stay apart from those of the clip.
        s.split(200);
        s.open(video.clone(), "Video".into());
        s.begin(clip.clone());
        let p = s.project.as_ref().unwrap();
        assert_eq!(
            (p.edit.spans.len(), p.undo.as_slice()),
            (3, &[made.clone()][..])
        );
        s.step_back(false);
        assert_eq!(s.project.as_ref().unwrap().edit, made);
        s.open(source.clone(), "Clip".into());
        s.begin(clip);
        assert_eq!(
            s.project.as_ref().unwrap().edit.spans,
            [[0, 500], [500, 800], [800, 1200]]
        );
        // Both files in another folder still belong together.
        let (a, b) = (
            moved.join("Vesper-1-1.mp4"),
            moved.join(video.file_name().unwrap()),
        );
        std::fs::rename(&source, &a).unwrap();
        std::fs::rename(&video, &b).unwrap();
        let found = origin::find(&dir, &b);
        assert!(matches!(found, origin::Found::Here(o) if o.source == a));
        std::fs::remove_file(a).unwrap();
        assert!(matches!(origin::find(&dir, &b), origin::Found::Gone));
        assert!(matches!(
            origin::find(&dir, &moved.join("Share-1.mp4")),
            origin::Found::Unknown
        ));
        std::fs::remove_dir_all(dir).unwrap();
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
        // A moment that is there twice. Half a second of its first showing.
        s.toggle();
        s.change(|e| e.set_spans(vec![[0, 360], [120, 360], [360, 900]]));
        s.go(300);
        pump(&mut s, 0.8, "again");
        s.toggle();
        pump(&mut s, 3.5, "twice");
        assert!(!s.plain, "the mixer failed");
        s.close();
        let _ = std::fs::remove_dir_all(home);
    }
}
