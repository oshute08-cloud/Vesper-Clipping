use super::*;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver},
    },
    time::SystemTime,
};
use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
#[path = "chooser.rs"]
mod chooser;
pub use chooser::{Chooser, Verdict};
#[path = "picking.rs"]
mod picking;
#[path = "shelf.rs"]
mod shelf;

pub(super) fn settings() -> PathBuf {
    PathBuf::from(std::env::var_os("LOCALAPPDATA").expect("Windows local application data"))
        .join("Vesper")
}
pub fn default_root() -> PathBuf {
    player::folder(None)
        .ok()
        .flatten()
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join("Videos")
        })
        .join("Vesper")
}
fn configured() -> Option<PathBuf> {
    read::<PathBuf>(&settings().join("clip-root.json")).filter(|p| p.is_absolute())
}
/// The folder that clips are saved to.
pub fn root() -> PathBuf {
    configured().unwrap_or_else(default_root)
}
pub(super) fn store<T: serde::Serialize>(file: &Path, value: &T) -> io::Result<()> {
    fs::create_dir_all(file.parent().unwrap())?;
    let temp = file.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&temp, serde_json::to_vec(value)?)?;
    fs::rename(temp, file)
}
pub(super) fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}
pub fn check_folder(path: &Path) -> io::Result<()> {
    if !path.is_absolute() {
        return Err(io::Error::other("Use an absolute folder"));
    }
    if !path.exists() && path == default_root() {
        fs::create_dir_all(path)?;
    }
    let probe = path.join(format!(
        ".vesper-write-{}-{}.tmp",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    drop(fs::File::create_new(&probe)?);
    fs::remove_file(probe)
}

pub(super) fn date(time: SystemTime) -> String {
    use windows_sys::Win32::{
        Storage::FileSystem::FileTimeToLocalFileTime, System::Time::FileTimeToSystemTime,
    };
    let ticks = time
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
        / 100
        + 116444736000000000;
    let file = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    unsafe {
        let mut local: FILETIME = std::mem::zeroed();
        let mut t: SYSTEMTIME = std::mem::zeroed();
        if FileTimeToLocalFileTime(&file, &mut local) == 0
            || FileTimeToSystemTime(&local, &mut t) == 0
        {
            return String::new();
        }
        format!(
            "{:04}-{:02}-{:02}   {:02}:{:02}:{:02}",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
        )
    }
}
/// The order of clips in Library.
#[derive(Clone, Copy, Default, PartialEq)]
enum Sort {
    #[default]
    Newest,
    Oldest,
    Largest,
    Title,
}
impl Sort {
    const ALL: [(Self, &'static str); 4] = [
        (Self::Newest, "Newest first"),
        (Self::Oldest, "Oldest first"),
        (Self::Largest, "Largest first"),
        (Self::Title, "By title"),
    ];
    fn name(self) -> &'static str {
        Self::ALL.iter().find(|(s, _)| *s == self).unwrap().1
    }
}
/// Old clips to give up so the folder fits its limit. Only clips Vesper saved
/// itself count as old, never a starred or named one.
fn surplus(clips: &[Clip], limit: u64, kept: impl Fn(&Clip) -> bool) -> Vec<usize> {
    let mut total: u64 = clips.iter().map(|c| c.bytes).sum();
    let mut order: Vec<usize> = (0..clips.len()).collect();
    order.sort_by_key(|&i| clips[i].modified);
    let newest = order.len().saturating_sub(3);
    order[..newest]
        .iter()
        .copied()
        .filter(|&i| {
            let name = clips[i].path.file_name().unwrap_or_default();
            let old = recorder::valid_clip(&name.to_string_lossy()) && !kept(&clips[i]);
            let go = old && total > limit;
            if go {
                total -= clips[i].bytes;
            }
            go
        })
        .collect()
}

/// The large picture on Home. A card's picture would look soft there.
struct Poster {
    id: String,
    size: (u32, u32),
    /// Until it is there.
    coming: Option<Receiver<(Option<ColorImage>, Option<Small>)>>,
    texture: Option<TextureHandle>,
    /// Hundreds of kilobytes. It stays while another page is open.
    small: Option<Small>,
}
/// A clip that was closed, on its way back into its tile.
struct Return {
    path: PathBuf,
    picture: TextureHandle,
    from: Rect,
    at: f64,
    /// Where its tile is, once that was drawn.
    to: Option<Rect>,
}
const RETURN: f64 = 0.28;
#[derive(Clone)]
struct Clip {
    path: PathBuf,
    title: String,
    modified: SystemTime,
    bytes: u64,
    id: String,
    /// How wide it is for its height.
    shape: f32,
}
/// The shapes of clips seen so far, by their id. Reading one takes a moment.
static SHAPES: Mutex<BTreeMap<String, f32>> = Mutex::new(BTreeMap::new());
fn shape_of(path: &Path, id: &str) -> f32 {
    if let Some(shape) = SHAPES.lock().unwrap().get(id) {
        return *shape;
    }
    let shape = work::mp4::shape(path)
        .filter(|s| (0.2..5.).contains(s))
        .unwrap_or(shelf::WIDE);
    SHAPES.lock().unwrap().insert(id.into(), shape);
    shape
}
impl Clip {
    /// `metadata` comes with a folder listing, without opening the file.
    fn new(path: PathBuf, metadata: io::Result<fs::Metadata>) -> Option<Self> {
        if !path.extension()?.eq_ignore_ascii_case("mp4") {
            return None;
        }
        let metadata = metadata.ok()?;
        if !metadata.is_file() || metadata.len() == 0 {
            return None;
        }
        let modified = metadata.modified().ok()?;
        let bytes = metadata.len();
        let name = path.file_name()?.to_string_lossy();
        let title = if name.starts_with("Joined-")
            && recorder::valid_clip(&name.replacen("Joined-", "Recording-", 1))
        {
            format!("Joined recording   {}", date(modified))
        } else if name.starts_with("Recording-") && recorder::valid_clip(&name) {
            format!("Recording   {}", date(modified))
        } else if name.starts_with("Edit-") {
            format!("Edit   {}", date(modified))
        } else if name.starts_with("Reel-") {
            format!("Highlight reel   {}", date(modified))
        } else if name.starts_with("Share-") {
            format!("Shared video   {}", date(modified))
        } else if name.starts_with("Vertical-") {
            format!("Vertical video   {}", date(modified))
        } else if recorder::valid_clip(&name) {
            format!("Replay   {}", date(modified))
        } else {
            path.file_stem()?.to_string_lossy().into_owned()
        };
        let id = format!(
            "{}:{}:{}",
            name,
            bytes,
            modified
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        Some(Self {
            shape: shape_of(&path, &id),
            path,
            title,
            modified,
            bytes,
            id,
        })
    }
}
fn scan(dir: &Path, earlier: bool) -> io::Result<Vec<Clip>> {
    let mut clips = vec![];
    for item in fs::read_dir(dir)?.flatten() {
        if earlier {
            if !item.file_name().to_string_lossy().starts_with("window-")
                || !item.file_type().is_ok_and(|t| t.is_dir())
            {
                continue;
            }
            if let Ok(files) = fs::read_dir(item.path()) {
                clips.extend(
                    files
                        .flatten()
                        .filter(|f| recorder::valid_clip(&f.file_name().to_string_lossy()))
                        .filter_map(|f| Clip::new(f.path(), f.metadata())),
                );
            }
        } else if let Some(c) = Clip::new(item.path(), item.metadata()) {
            clips.push(c)
        }
    }
    // Put small early lab samples after the full-size recordings without hiding any files.
    clips.sort_by_key(|c| {
        (
            earlier && c.bytes < 1_000_000,
            std::cmp::Reverse(c.modified),
        )
    });
    Ok(clips)
}
pub const UNPLAYABLE: &str = "Cannot play this clip. Check the file and its video codec.";
/// A compressed thumbnail and the clip length.
type Small = (Arc<[u8]>, f64);
type Preview = (String, Option<ColorImage>, f64, Option<Small>);
/// Windows starts a thread for each thumbnail it returns, which leaves memory
/// behind in the graphics driver. Ask once, then reuse a compressed copy.
fn thumbnail(
    path: &Path,
    size: (u32, u32),
    small: Option<Small>,
) -> (Option<ColorImage>, f64, Option<Small>) {
    use image::{ImageFormat, codecs::jpeg::JpegEncoder};
    if let Some((bytes, seconds)) = &small
        && let Ok(picture) = image::load_from_memory_with_format(bytes, ImageFormat::Jpeg)
    {
        let rgb = picture.into_rgb8();
        let size = [rgb.width() as usize, rgb.height() as usize];
        return (
            Some(ColorImage::from_rgb(size, rgb.as_raw())),
            *seconds,
            None,
        );
    }
    let (picture, seconds) = player::thumbnail(path, size);
    let small = picture.as_ref().and_then(|p| {
        let rgb: Vec<u8> = p
            .pixels
            .iter()
            .flat_map(|c| [c.r(), c.g(), c.b()])
            .collect();
        let mut bytes = Vec::new();
        JpegEncoder::new_with_quality(&mut bytes, 92)
            .encode(
                &rgb,
                p.size[0] as u32,
                p.size[1] as u32,
                image::ExtendedColorType::Rgb8,
            )
            .ok()?;
        Some((bytes.into(), seconds))
    });
    (picture, seconds, small)
}
pub struct Library {
    pub root: PathBuf,
    pub owner: usize,
    pub player: Option<player::Player>,
    parked: Option<player::Parked>,
    returning: Option<Return>,
    /// Press this tile, for renders.
    pub posed: Option<usize>,
    earlier: bool,
    first: bool,
    clips: Vec<Clip>,
    favorites: HashSet<String>,
    scroll: f32,
    pub(super) error: String,
    previews: HashMap<String, (Option<TextureHandle>, f64)>,
    small: HashMap<String, Small>,
    poster: Option<Poster>,
    pending: Option<Receiver<Preview>>,
    loading: Option<Receiver<io::Result<Vec<Clip>>>>,
    recovery: Option<Receiver<Option<(usize, usize)>>>,
    recovery_status: String,
    joining: Option<join::Job>,
    parts: join::Parts,
    last: Option<Instant>,
    pub latest: Option<PathBuf>,
    /// A clip to open in Studio, with its title.
    pub edit: Option<(PathBuf, String)>,
    pub details: details::Details,
    /// Whether the player shows what is known about its clip.
    aside: bool,
    /// The title being typed, with the clip it belongs to.
    typing: Option<(String, String)>,
    /// When Delete was pressed once.
    sure: Option<Instant>,
    done: Option<(Instant, &'static str)>,
    /// Clips chosen for one action, by their id. None while not choosing.
    picked: Option<Vec<String>>,
    /// Clips being dragged out of the window, and whether Windows had them.
    pulled: Vec<PathBuf>,
    handed: bool,
    /// Clips on their way to the Recycle Bin, and what came of it.
    leaving: Vec<PathBuf>,
    left: Option<Receiver<Vec<PathBuf>>>,
    /// Clips to put on a new timeline in Studio.
    pub together: Option<Vec<PathBuf>>,
    /// A clip to make small enough for a chat, and how that is going.
    pub small_copy: Option<(PathBuf, String)>,
    pub small_state: String,
    sort: Sort,
    /// Show one game. An empty name shows clips without one.
    game: Option<String>,
    /// The game being typed for a clip.
    naming: Option<(String, String)>,
    /// Gigabytes the clip folder may use. None never removes anything.
    pub limit: Option<u32>,
    cleaning: Option<Receiver<usize>>,
    files: worker::Worker,
    pictures: worker::Worker,
}
impl Library {
    pub fn recent(&mut self, ui: &mut Ui, [r, _, below]: [Rect; 3]) -> bool {
        self.tick(ui.ctx());
        {
            let mut zone = widgets::section(ui, 0);
            let ui = &mut zone;
            if self.clips.is_empty() {
                media_slot(ui, r);
                if self.loading.is_none() {
                    text(
                        ui,
                        54.,
                        130.,
                        if self.error.is_empty() {
                            "Your latest clip will appear here"
                        } else {
                            "Check your clip folder in Library"
                        },
                        22.,
                        MUTED,
                    );
                }
            } else {
                self.tile(ui, 0, r, true);
            }
        }
        {
            let mut zone = widgets::section(ui, 2);
            let ui = &mut zone;
            let wide = below.width() + 16.;
            let room = below.height() - 77.;
            // One row, or as many as an upright window has space for.
            let (across, rows) = if room > 300. {
                let across = ((wide / 440.).round() as usize).clamp(2, 6);
                let tall = (wide / across as f32 - 16.) * 9. / 16. + 16.;
                (across, ((room + 16.) / tall).round().max(1.) as usize)
            } else {
                (((wide / 320.) as usize).clamp(1, 8), 1)
            };
            let step = vec2(wide / across as f32, (room + 16.) / rows as f32);
            for i in 0..across * rows {
                let place = vec2((i % across) as f32, (i / across) as f32);
                let r = Rect::from_min_size(
                    below.min + vec2(0., 64.) + step * place,
                    step - vec2(16., 16.),
                );
                if self.clips.len() > i + 1 {
                    self.tile(ui, i + 1, r, true);
                } else {
                    media_slot(ui, r);
                }
            }
        }
        self.player.is_some()
    }
    /// The game shown in the clip at `path`.
    pub fn game_of(&self, path: &Path) -> String {
        self.clips
            .iter()
            .find(|c| c.path == path)
            .map_or(String::new(), |c| self.details.game(&c.id, path).into())
    }
    /// Every game in the open folder with its number of clips, by name.
    fn games(&self) -> Vec<(String, usize)> {
        let mut found = std::collections::BTreeMap::<&str, usize>::new();
        for c in &self.clips {
            *found.entry(self.details.game(&c.id, &c.path)).or_default() += 1;
        }
        found.into_iter().map(|(g, n)| (g.into(), n)).collect()
    }
    /// Gigabytes for each game in the open folder, the largest first.
    pub fn weights(&self) -> Vec<(String, f64)> {
        let mut found = HashMap::<&str, u64>::new();
        for c in &self.clips {
            *found.entry(self.details.game(&c.id, &c.path)).or_default() += c.bytes;
        }
        let mut all: Vec<_> = found
            .into_iter()
            .map(|(g, n)| (g.to_owned(), n as f64 / 1e9))
            .collect();
        all.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        all
    }
    pub fn count(&self) -> usize {
        self.clips.len()
    }
    pub fn saved(&mut self, ctx: &Context, path: PathBuf) {
        self.latest = Some(path);
        self.switch(false, ctx);
    }
    pub fn load() -> Self {
        let config = settings();
        let configured = configured();
        let first = configured.is_none();
        let root = configured.unwrap_or_else(default_root);
        Self {
            root,
            owner: 0,
            player: None,
            parked: None,
            returning: None,
            posed: None,
            earlier: false,
            first,
            clips: vec![],
            favorites: read(&config.join("favorites.json")).unwrap_or_default(),
            scroll: 0.,
            error: String::new(),
            previews: HashMap::new(),
            small: HashMap::new(),
            poster: None,
            pending: None,
            loading: None,
            recovery: None,
            recovery_status: String::new(),
            joining: None,
            parts: vec![],
            last: None,
            latest: None,
            edit: None,
            details: details::Details::load(),
            aside: true,
            typing: None,
            sure: None,
            done: None,
            picked: None,
            pulled: vec![],
            handed: false,
            leaving: vec![],
            left: None,
            together: None,
            small_copy: None,
            small_state: String::new(),
            sort: Sort::default(),
            game: None,
            naming: None,
            limit: read(&config.join("storage-limit.json")).flatten(),
            cleaning: None,
            files: worker::Worker::default(),
            pictures: worker::Worker::default(),
        }
    }
    fn refresh(&mut self, ctx: &Context) {
        let earlier = self.earlier;
        let path = if earlier {
            recorder::root().join("runs")
        } else {
            self.root.clone()
        };
        let (tx, rx) = mpsc::channel();
        self.loading = Some(rx);
        self.last = Some(Instant::now());
        let ctx = ctx.clone();
        self.files.run(move || {
            let mut result = scan(&path, earlier);
            if result
                .as_ref()
                .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
                && (earlier || path == default_root())
            {
                result = Ok(vec![]);
            }
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }
    fn switch(&mut self, earlier: bool, ctx: &Context) {
        if self.recovery.is_none() {
            self.recovery_status.clear();
        }
        self.earlier = earlier;
        self.first = false;
        self.scroll = 0.;
        self.error.clear();
        self.clips.clear();
        self.previews.clear();
        self.small.clear();
        self.refresh(ctx);
    }
    fn recover(&mut self, ctx: &Context) {
        use std::os::windows::process::CommandExt;
        let (tx, rx) = mpsc::channel();
        self.recovery = Some(rx);
        self.error.clear();
        self.recovery_status = "Checking interrupted saves…".into();
        let ctx = ctx.clone();
        let root = self.root.clone();
        std::thread::spawn(move || {
            let result = std::env::current_exe()
                .and_then(|app| {
                    std::process::Command::new(app)
                        .creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
                        .args(["--work", "recover"])
                        .arg(root)
                        .stderr(std::process::Stdio::null())
                        .output()
                })
                .ok()
                .filter(|v| v.status.success())
                .and_then(|v| {
                    let s = std::str::from_utf8(&v.stdout).ok()?;
                    let (a, b) = s.trim().split_once(' ')?;
                    Some((a.parse().ok()?, b.parse().ok()?))
                });
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }
    fn tick(&mut self, ctx: &Context) {
        if let Some(job) = &self.joining {
            let (status, done) = job.status();
            self.recovery_status = status;
            if done {
                self.joining = None;
                self.refresh(ctx);
            }
        }
        if let Some(rx) = &self.recovery
            && let Ok(result) = rx.try_recv()
        {
            self.recovery = None;
            self.recovery_status = match result {
                Some((0, 0)) => "No interrupted saves found.".into(),
                Some((n, m)) => format!("Recovered {n} clips · {m} left unchanged"),
                None => "Recovery unavailable. Check folder and capture tools.".into(),
            };
            self.refresh(ctx);
        }
        if let Some(rx) = &self.loading
            && let Ok(result) = rx.try_recv()
        {
            self.loading = None;
            match result {
                Ok(clips) => {
                    if self.error.starts_with("Folder unavailable") {
                        self.error.clear();
                    }
                    self.clips = clips;
                    let leaving = &self.leaving;
                    self.clips.retain(|c| !leaving.contains(&c.path));
                    self.details.refresh();
                    self.clean(ctx);
                    if self.first && self.clips.is_empty() {
                        self.switch(true, ctx)
                    }
                }
                Err(_) => {
                    self.error =
                        "Folder unavailable. Choose another folder or reconnect the drive.".into()
                }
            }
            self.first = false;
        }
        if self.loading.is_none()
            && self
                .last
                .is_none_or(|t| t.elapsed() > Duration::from_secs(6))
        {
            self.refresh(ctx)
        }
        self.farewell(ctx);
        if let Some(rx) = &self.pending
            && let Ok((id, image, duration, small)) = rx.try_recv()
        {
            self.pending = None;
            if let Some(small) = small {
                // Tens of kilobytes each.
                if self.small.len() >= 100 {
                    self.small.clear();
                }
                self.small.insert(id.clone(), small);
            }
            let texture =
                image.map(|i| ctx.load_texture("clip thumbnail", i, TextureOptions::LINEAR));
            self.previews.insert(id, (texture, duration));
        }
        ctx.request_repaint_after(Duration::from_secs(6));
    }
    /// Study new clips while the PC is quiet. Works while minimised too.
    pub fn study(&mut self, ctx: &Context, capturing: bool) {
        let clips = self.clips.iter().map(|c| (c.id.as_str(), c.path.as_path()));
        let clips = clips.take(if self.earlier { 0 } else { usize::MAX });
        self.details.tick(ctx, capturing, clips);
    }
    pub fn set_limit(&mut self, ctx: &Context, limit: Option<u32>) {
        self.limit = limit;
        if store(&settings().join("storage-limit.json"), &limit).is_err() {
            self.error = "The storage limit applies to this session only.".into();
        }
        self.clean(ctx);
    }
    /// Gigabytes used by the clips in this folder.
    pub fn used(&self) -> f64 {
        self.clips.iter().map(|c| c.bytes).sum::<u64>() as f64 / 1e9
    }
    /// Keep the clip folder within its limit through the Recycle Bin.
    fn clean(&mut self, ctx: &Context) {
        if let Some(rx) = &self.cleaning {
            match rx.try_recv() {
                Ok(0) => {
                    // Never try again and again when Windows refuses.
                    self.limit = None;
                    self.error = "Old clips could not be moved to the Recycle Bin.".into();
                }
                Ok(_) => {}
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => self.limit = None,
            }
            self.cleaning = None;
        }
        let Some(limit) = self.limit else {
            return;
        };
        if cfg!(test) || self.earlier || self.player.is_some() || self.parked.is_some() {
            return;
        }
        let edited = strip::used(&settings().join("studio/timelines"));
        let old: Vec<_> = surplus(&self.clips, u64::from(limit) * 1_000_000_000, |c| {
            self.favorites.contains(&c.id)
                || self.details.title(&c.id).is_some()
                || edited.contains(&c.path)
        })
        .into_iter()
        .map(|i| self.clips[i].path.clone())
        .collect();
        if old.is_empty() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.cleaning = Some(rx);
        let ctx = ctx.clone();
        self.files.run(move || {
            let moved = old.iter().take_while(|p| studio::discard(p)).count();
            let _ = tx.send(moved);
            ctx.request_repaint();
        });
    }
    fn title<'a>(&'a self, clip: &'a Clip) -> &'a str {
        self.details.title(&clip.id).unwrap_or(&clip.title)
    }
    fn title_of(&self, path: &Path) -> String {
        let clip = self.clips.iter().find(|c| c.path == path);
        clip.map_or(String::new(), |c| self.title(c).to_owned())
    }
    pub fn close(&mut self) {
        self.player = None;
        self.parked = None;
    }
    /// Whether Home shows its large picture and the small ones, for renders.
    pub fn sharp(&self) -> bool {
        self.poster.as_ref().is_some_and(|p| p.texture.is_some()) && self.previews.len() >= 5
    }
    fn unload_poster(&mut self) {
        if let Some(poster) = &mut self.poster {
            (poster.coming, poster.texture) = (None, None);
        }
    }
    /// The large picture of a clip, as soon as it is there.
    fn poster(&mut self, ui: &Ui, index: usize, r: Rect) -> Option<TextureId> {
        let clip = &self.clips[index];
        let wide = r.width() * ui.ctx().pixels_per_point();
        let (long, short) = if wide > 1300. {
            (1920, 1080)
        } else {
            (1280, 720)
        };
        let size = if clip.shape < 1. {
            (short, long)
        } else {
            (long, short)
        };
        let fits = |p: &Poster| p.id == clip.id && p.size.0 >= size.0;
        if !self.poster.as_ref().is_some_and(fits) {
            self.poster = Some(Poster {
                id: clip.id.clone(),
                size,
                coming: None,
                texture: None,
                small: None,
            });
        }
        let poster = self.poster.as_mut()?;
        if let Some(texture) = &poster.texture {
            return Some(texture.id());
        }
        match &poster.coming {
            None => {
                let (tx, rx) = mpsc::channel();
                let (path, size) = (clip.path.clone(), poster.size);
                let (small, ctx) = (poster.small.clone(), ui.ctx().clone());
                poster.coming = Some(rx);
                self.pictures.run(move || {
                    let (image, _, small) = thumbnail(&path, size, small);
                    let _ = tx.send((image, small));
                    ctx.request_repaint();
                });
            }
            Some(rx) => {
                // Without a picture this stays, so it is asked for only once.
                let (image, small) = rx.try_recv().ok()?;
                poster.small = small.or(poster.small.take());
                poster.texture = image.map(|i| {
                    ui.ctx()
                        .load_texture("latest clip", i, TextureOptions::LINEAR)
                });
                ui.ctx().request_repaint();
            }
        }
        None
    }
    /// Thumbnails belong to Home and Library. Small compressed copies stay, so
    /// they return quickly.
    pub fn unload_images(&mut self) {
        self.pending = None;
        self.unload_poster();
        if !self.previews.is_empty() {
            self.previews.clear();
            player::compact();
        }
    }
    /// Release images and the clip's decoder while the window is minimised.
    pub fn sleep(&mut self) {
        self.unload_images();
        if let Some(movie) = self.player.take() {
            self.parked = Some(movie.park());
        }
    }
    pub fn wake(&mut self) {
        if let Some(parked) = self.parked.take() {
            self.player = parked.wake();
            if self.player.is_none() {
                self.error = UNPLAYABLE.into();
            }
        }
    }
    /// Show an example of Smart Titles in review images.
    pub fn pose(&mut self) {
        let Some(movie) = &self.player else {
            return;
        };
        let Some(clip) = self.clips.iter().find(|c| c.path == movie.path) else {
            return;
        };
        if self.details.suggestion(&clip.id).is_some() {
            return;
        }
        let evidence = [
            (5.5, "Goal"),
            (21., "Epic save"),
            (38., "Aerial goal"),
            (40.5, "Hat trick"),
        ];
        self.details = details::Details::with(
            &clip.id,
            details::Study {
                game: "Rocket League".into(),
                title: "Hat trick and aerial goal".into(),
                evidence: evidence.map(|(at, s)| (at, s.into())).into(),
                moments: vec![moments::Moment {
                    at: 30.,
                    score: 4.,
                    reason: "Loud voice".into(),
                }],
                ..Default::default()
            },
        );
        let games = ["Rocket League", "VALORANT", "Rainbow Six Siege"];
        for (i, c) in self.clips.iter().enumerate().filter(|(i, _)| i % 5 != 4) {
            self.details.set_game(&c.id, games[i % 5 % 3]);
        }
    }
    /// Loaded thumbnails, for checks.
    pub fn images(&self) -> usize {
        self.previews.values().filter(|(t, _)| t.is_some()).count()
    }
    /// Open a clip, which grows out of its tile.
    fn open_from(&mut self, ui: &Ui, path: PathBuf, id: &str, r: Rect) {
        self.open(path);
        let picture = self.previews.get(id).and_then(|(t, _)| t.clone());
        if let (Some(movie), Some(picture)) = (&mut self.player, picture) {
            let map = ui.ctx().layer_transform_to_global(ui.layer_id());
            // The picture can be smaller than its tile.
            let size = picture.size_vec2();
            let same = (0.7..1.45).contains(&(size.x / size.y / r.aspect_ratio()));
            let fit = (r.width() / size.x).min(r.height() / size.y);
            let r = if same {
                r
            } else {
                Rect::from_center_size(r.center(), size * fit)
            };
            movie.grow(ui.ctx(), map.unwrap_or_default() * r, picture);
        }
    }
    /// Draw a closed clip shrinking into its tile.
    fn come_back(&mut self, ctx: &Context) {
        let Some(back) = &self.returning else {
            return;
        };
        let t = ((ctx.input(|i| i.time) - back.at) / RETURN) as f32;
        let (Some(to), true) = (back.to, t < 1. && ctx.style().animation_time > 0.) else {
            self.returning = None;
            return;
        };
        ctx.request_repaint();
        let p = t * t * (3. - 2. * t);
        let layer = LayerId::new(Order::Foreground, Id::new("clip-returns"));
        let whole = Rect::from_min_max(Pos2::ZERO, pos2(1., 1.));
        let tint = Color32::WHITE.gamma_multiply(((1. - t) * 5.).min(1.));
        ctx.layer_painter(layer).add(
            epaint::RectShape::filled(bloom::between(back.from, to, p), 14, tint)
                .with_texture(back.picture.id(), whole),
        );
    }
    pub fn open(&mut self, path: PathBuf) {
        self.returning = None;
        self.parked = None;
        self.error.clear();
        self.parts = if path.parent() == Some(&self.root) {
            join::sequence(
                &path,
                self.clips.iter().map(|c| (c.path.as_path(), c.bytes)),
            )
        } else {
            vec![]
        };
        self.player = player::Player::open(path);
        if self.player.is_none() {
            self.error = UNPLAYABLE.into();
        }
    }
    pub(super) fn choose(&mut self, ctx: &Context, rec: &mut recorder::Recorder) {
        if self.recovery.is_some() || self.joining.is_some() {
            self.error = "Wait for the Library job to finish before changing folders.".into();
            return;
        }
        if rec.active {
            self.error = "Stop recording before changing the save folder.".into();
            return;
        }
        match player::folder(Some(self.owner)) {
            Ok(Some(dir)) => {
                if select_root(&dir, &settings().join("clip-root.json")).is_err() {
                    self.error =
                        "Cannot save to this folder. The previous folder is still selected.".into();
                } else {
                    self.root = dir.clone();
                    rec.destination = Some(dir);
                    self.switch(false, ctx);
                }
            }
            Ok(None) => {}
            Err(()) => self.error = "Could not open the folder picker.".into(),
        }
    }
    /// Everything known about the open clip, beside the picture.
    fn aside(&mut self, ui: &mut Ui, blocked: bool) {
        let (dx, dy) = extra(ui);
        let Some(movie) = &self.player else {
            return;
        };
        let path = movie.path.clone();
        let Some(clip) = self.clips.iter().find(|c| c.path == path) else {
            return;
        };
        let (id, bytes, when) = (clip.id.clone(), clip.bytes, date(clip.modified));
        let current = self.title(clip).to_owned();
        let area = rect(1022. + dx, 155., 352., 633. + dy);
        panel(ui, area);
        let (x, w) = (area.left() + 22., area.width() - 44.);
        if self.typing.as_ref().is_none_or(|(of, _)| *of != id) {
            self.typing = Some((id.clone(), current.clone()));
        }
        text(ui, x, 184., "Title", 17., MUTED);
        let field = rect(x, 200., w, 40.);
        surface(ui, field, 20, Surface::Well);
        let draft = &mut self.typing.as_mut().unwrap().1;
        let entry = ui
            .add_enabled_ui(!blocked, |ui| {
                ui.put(
                    field,
                    TextEdit::singleline(draft)
                        .id_salt("clip-title")
                        .frame(false)
                        .char_limit(120)
                        .margin(Margin::symmetric(16, 9))
                        .font(FontId::proportional(17.)),
                )
            })
            .inner;
        if entry.lost_focus() {
            let typed = draft.trim().to_owned();
            if ui.input(|i| i.key_pressed(Key::Escape)) || typed == current {
            } else if !self.details.rename(&id, &typed) {
                self.error = "Could not save this title.".into();
            }
            self.typing = None;
        }
        self.game_row(ui, rect(x, 252., w, 38.), &id, &path, blocked);
        let day = when.split(' ').next().unwrap_or_default();
        let facts = [&format!("{:.1} MB", bytes as f64 / 1e6), day].join("  ·  ");
        text(ui, x + 2., 312., recorder::short(&facts, 47), 14., MUTED);
        let mut y = 348.;
        if let Some(offer) = self.details.suggestion(&id).map(str::to_owned) {
            text(ui, x, y, "Suggested title", 17., MUTED);
            let card = rect(x, y + 14., w, 44.);
            surface(ui, card, 16, Surface::Bar);
            text(
                ui,
                x + 16.,
                card.center().y,
                recorder::short(&offer, 34),
                17.,
                WHITE,
            );
            if button(ui, rect(x, y + 68., 100., 38.), "Accept", true) {
                if !self.details.accept(&id) {
                    self.error = "Could not save this title.".into();
                }
                self.typing = None;
            }
            if button(ui, rect(x + 108., y + 68., 86., 38.), "Edit", false) {
                self.typing = Some((id.clone(), offer));
                ui.memory_mut(|m| m.request_focus(entry.id));
            }
            if button(ui, rect(x + 202., y + 68., 106., 38.), "Dismiss", false) {
                self.details.dismiss(&id);
            }
            y += 136.;
        }
        let bottom = area.bottom() - 124.;
        let signs = self.details.signs(&id, &path);
        text(ui, x, y, "Moments", 17., MUTED);
        let mut wanted = None;
        let room = (((bottom - y - 36.) / 38.) as usize).max(1);
        for (i, sign) in signs.iter().take(room).enumerate() {
            let r = rect(x - 8., y + 16. + i as f32 * 38., w + 16., 36.);
            let hit = interaction(ui, r, &format!("Jump to {}", sign.label));
            if hit.hovered() || hit.has_focus() {
                ui.painter()
                    .rect_filled(r, 10, Color32::from_white_alpha(12));
            }
            let ink = if sign.own { WHITE } else { MUTED };
            text(
                ui,
                x,
                r.center().y,
                recorder::short(&sign.label, 28),
                16.,
                ink,
            );
            right(ui, x + w, r.center().y, clock(sign.at as f32), 16., ink);
            ui.painter().line_segment(
                [
                    r.left_bottom() + vec2(8., 1.),
                    r.right_bottom() + vec2(-8., 1.),
                ],
                Stroke::new(1_f32, Color32::from_white_alpha(18)),
            );
            if hit.clicked() && !blocked {
                wanted = Some(sign.at);
            }
        }
        if signs.is_empty() {
            let (hint, offer) = if !self.details.smart {
                ("Find plays and loud parts on this PC.", true)
            } else if self.details.known(&id) {
                ("Nothing stood out in this clip.", false)
            } else {
                ("Not checked yet.", false)
            };
            text(ui, x, y + 34., hint, 16., MUTED);
            if offer
                && button(
                    ui,
                    rect(x, y + 54., 214., 38.),
                    "Turn on Smart Titles",
                    false,
                )
                && !self.details.set_smart(true)
            {
                self.error = "Smart Titles stays on for this session only.".into();
            }
        }
        if self.details.smart && !self.details.known(&id) {
            text(ui, x, bottom - 6., self.details.status(), 14., MUTED);
        }
        if let Some(at) = wanted
            && let Some(movie) = &mut self.player
        {
            movie.visit(at);
        }
        let half = (w - 10.) * 0.5;
        let copied = self
            .done
            .is_some_and(|(at, what)| what == "Copied" && at.elapsed() < Duration::from_secs(2));
        // The middle one has the longest words.
        let side = (w - 16.) * 0.29;
        let middle = (w - 16.) * 0.42;
        if button(
            ui,
            rect(x, bottom + 14., side, 42.),
            if copied { "Copied" } else { "Copy file" },
            copied,
        ) && !blocked
        {
            if details::copy_file(&path) {
                self.done = Some((Instant::now(), "Copied"));
                ui.ctx().request_repaint_after(Duration::from_secs(2));
            } else {
                self.error = "Another program is using the clipboard.".into();
            }
        }
        let state = self.small_state.clone();
        let label = if state.is_empty() {
            "For Discord"
        } else {
            &*state
        };
        if button(
            ui,
            rect(x + side + 8., bottom + 14., middle, 42.),
            label,
            !state.is_empty(),
        ) && !blocked
            && state.is_empty()
        {
            self.small_copy = Some((path.clone(), self.title_of(&path)));
        }
        if button(
            ui,
            rect(x + side + middle + 16., bottom + 14., side, 42.),
            "In folder",
            false,
        ) && !blocked
            && !details::show_in_folder(&path)
        {
            self.error = "Could not open File Explorer.".into();
        }
        let favorite = self.favorites.contains(&id);
        if button(
            ui,
            rect(x, bottom + 64., half, 42.),
            if favorite { "Starred" } else { "Star" },
            favorite,
        ) && !blocked
        {
            self.star(&id);
        }
        // A second press within a few seconds, so one slip loses nothing.
        let sure = self
            .sure
            .is_some_and(|t| t.elapsed() < Duration::from_secs(4));
        if button(
            ui,
            rect(x + half + 10., bottom + 64., half, 42.),
            if sure { "Recycle this clip?" } else { "Delete" },
            sure,
        ) && !blocked
        {
            if sure {
                self.sure = None;
                // The decoder holds the file open.
                self.player = None;
                self.discard(ui.ctx(), vec![path.clone()]);
            } else {
                self.sure = Some(Instant::now());
                ui.ctx().request_repaint_after(Duration::from_secs(4));
            }
        }
    }
    /// The game of one clip, which can be corrected by hand.
    fn game_row(&mut self, ui: &mut Ui, r: Rect, id: &str, path: &Path, blocked: bool) {
        if self.naming.as_ref().is_some_and(|(of, _)| of != id) {
            self.naming = None;
        }
        let field = Id::new("clip-game");
        let mut chosen = None;
        if let Some((_, draft)) = &mut self.naming {
            surface(ui, r, 19, Surface::Well);
            let entry = ui.put(
                r,
                TextEdit::singleline(draft)
                    .id(field)
                    .frame(false)
                    .char_limit(60)
                    .margin(Margin::symmetric(16, 8))
                    .hint_text(RichText::new("Name of the game").color(MUTED))
                    .font(FontId::proportional(17.)),
            );
            if entry.lost_focus() {
                let typed = draft.trim().to_owned();
                if !typed.is_empty() && !ui.input(|i| i.key_pressed(Key::Escape)) {
                    chosen = Some(typed);
                }
                self.naming = None;
            }
        } else {
            let now = self.details.game(id, path).to_owned();
            let games: Vec<_> = self
                .games()
                .into_iter()
                .map(|(g, _)| g)
                .filter(|g| !g.is_empty())
                .collect();
            let mut choices = vec![
                bloom::Choice::new("Type a name…", "", false),
                bloom::Choice::new("No game", "", now.is_empty()),
            ];
            choices.extend(games.iter().map(|g| bloom::Choice::new(g, "", *g == now)));
            let label = if now.is_empty() { "Set game" } else { &now };
            let picked = ui
                .add_enabled_ui(!blocked, |ui| {
                    bloom::picker(ui, r, label, false, r.width(), &choices)
                })
                .inner;
            match picked {
                Some(0) => {
                    self.naming = Some((id.into(), String::new()));
                    ui.memory_mut(|m| m.request_focus(field));
                }
                Some(1) => chosen = Some(String::new()),
                Some(i) => chosen = Some(games[i - 2].clone()),
                None => {}
            }
        }
        if let Some(name) = chosen
            && !self.details.set_game(id, &name)
        {
            self.error = "Could not save this game.".into();
        }
    }
    /// Nothing here may hold a file that is about to be replaced.
    pub fn release(&mut self, path: &Path) {
        if self.player.as_ref().is_some_and(|m| m.path == path) {
            self.player = None;
        }
        self.parked = None;
    }
    /// A clip got its changes. It keeps its star and what it was named.
    pub fn replaced(&mut self, path: &Path, was: &str, now: &str, ctx: &Context) {
        if self.favorites.contains(was) {
            self.star(was);
            self.star(now);
        }
        self.details.moved(was, now);
        if self.clips.iter().any(|c| c.path == path) {
            self.refresh(ctx);
        }
    }
    fn star(&mut self, id: &str) {
        let mut changed = self.favorites.clone();
        if !changed.remove(id) {
            changed.insert(id.into());
        }
        // Tests leave the stars of this PC alone.
        if cfg!(test) || store(&settings().join("favorites.json"), &changed).is_ok() {
            self.favorites = changed;
        } else {
            self.error = "Could not update favourites.".into();
        }
    }
    pub fn watch(&mut self, ui: &mut Ui, blocked: bool, capturing: bool) {
        self.tick(ui.ctx());
        let known = self
            .player
            .as_ref()
            .is_some_and(|m| self.clips.iter().any(|c| c.path == m.path));
        let side = if self.aside && known { 366. } else { 0. };
        if let Some(movie) = &mut self.player {
            let clip = self.clips.iter().find(|c| c.path == movie.path);
            let title = clip.map_or("Saved replay", |c| {
                self.details.title(&c.id).unwrap_or(&c.title)
            });
            let title = title.to_owned();
            let id = clip.map(|c| c.id.clone());
            let place = self
                .picked
                .as_ref()
                .map(|all| all.iter().position(|p| Some(p) == id.as_ref()));
            if let Some(clip) = clip {
                movie.signs = self.details.signs(&clip.id, &clip.path);
            }
            if movie.show(ui, &title, side, blocked) {
                self.close_softly(ui.ctx());
                self.typing = None;
                self.sure = None;
            } else if let Some(place) = place {
                // Only a look at it while choosing several.
                let (label, on) = match place {
                    Some(n) => (format!("Selected   {}", n + 1), true),
                    None => ("Select this clip".into(), false),
                };
                let r = rect(1194. + extra(ui).0, 96., 180., 43.);
                if !blocked
                    && !movie.fullscreen
                    && button(ui, r, label, on)
                    && let Some(id) = id
                {
                    self.pick(&id);
                }
            } else if !blocked
                && !movie.fullscreen
                && button(
                    ui,
                    rect(1194. + extra(ui).0, 96., 180., 43.),
                    "Edit in Studio",
                    false,
                )
            {
                self.edit = Some((movie.path.clone(), title));
            } else if !blocked && !movie.fullscreen && !self.parts.is_empty() {
                let (dx, _) = extra(ui);
                let n = self.parts.len();
                if capturing || self.recovery.is_some() || self.joining.is_some() || n < 2 {
                    let reason = if capturing {
                        "Stop capture to join parts"
                    } else if self.recovery.is_some() || self.joining.is_some() {
                        "Library busy"
                    } else {
                        "No adjacent parts"
                    };
                    right(ui, 1174. + dx, 117., reason, 17., MUTED);
                } else if button(
                    ui,
                    rect(930. + dx, 96., 244., 43.),
                    format!("Join {n} parts"),
                    false,
                ) {
                    let game = self
                        .player
                        .as_ref()
                        .map_or(String::new(), |m| self.game_of(&m.path));
                    self.player = None;
                    self.error.clear();
                    self.joining = Some(join::Job::start(
                        ui.ctx(),
                        self.root.clone(),
                        std::mem::take(&mut self.parts),
                        &game,
                    ));
                    self.scroll = 0.;
                    ui.ctx().request_repaint();
                }
            }
        }
        let open = self.player.as_ref().is_some_and(|m| !m.fullscreen);
        if open && known && !blocked {
            let (dx, _) = extra(ui);
            let alone = self.parts.is_empty() || self.picked.is_some();
            let at = if alone { 1072. } else { 808. };
            if button(ui, rect(at + dx, 96., 112., 43.), "Details", self.aside) {
                self.aside = !self.aside;
            }
        }
        if open && side > 0. {
            self.aside(ui, blocked);
        }
    }
    /// A clip's picture, which loads once it is on screen. Returns its length.
    fn cover(&mut self, ui: &Ui, index: usize, r: Rect, hover: f32, key_id: Id) -> String {
        let clip = &self.clips[index];
        let id = clip.id.clone();
        media_slot(ui, r);
        let mut length = String::new();
        let ready = self.previews.get(&id).is_some_and(|(t, _)| t.is_some());
        let loaded = tween(ui, key_id.with(("loaded", &id)), ready);
        if let Some((texture, seconds)) = self.previews.get(&id) {
            if let Some(t) = texture {
                let tint = Color32::from_white_alpha((loaded * 255.) as u8);
                fitted(ui, r, (t.id(), t.size_vec2()), hover, tint);
            }
            if *seconds > 0. {
                length = clock(*seconds as f32);
            }
            if r.width() * ui.ctx().pixels_per_point() > 640. {
                let sharp = self.poster(ui, index, r);
                let clear = tween(ui, key_id.with(("sharp", &id)), sharp.is_some());
                let size =
                    (self.poster.as_ref()).and_then(|p| Some(p.texture.as_ref()?.size_vec2()));
                if let (Some(texture), Some(size)) = (sharp, size) {
                    // The same picture, so it simply comes into focus.
                    let tint = Color32::from_white_alpha((clear * 255.) as u8);
                    fitted(ui, r, (texture, size), hover, tint);
                }
            }
        } else if self.pending.is_none() {
            let (tx, rx) = mpsc::channel();
            let path = clip.path.clone();
            let key = id.clone();
            let ctx = ui.ctx().clone();
            self.pending = Some(rx);
            let small = self.small.get(&id).cloned();
            let size = if clip.shape < 1. {
                player::SMALL_UPRIGHT
            } else {
                player::SMALL
            };
            self.pictures.run(move || {
                let (image, duration, small) = thumbnail(&path, size, small);
                let _ = tx.send((key, image, duration, small));
                ctx.request_repaint();
            });
        }
        length
    }
    fn tile(&mut self, ui: &mut Ui, index: usize, r: Rect, compact: bool) {
        let clip = self.clips[index].clone();
        let id = clip.id.clone();
        let title = self.title(&clip).to_owned();
        let response = interaction(ui, r, &format!("Play {title}"))
            .interact(Sense::drag())
            .on_hover_text(clip.path.display().to_string());
        let hover = tween(
            ui,
            response.id.with("clip"),
            response.hovered() || response.has_focus(),
        );
        // Only what is drawn rises. Controls stay where they are, or a click
        // would be lost when they move between press and release.
        let still = r;
        let r = r.translate(vec2(0., -2.0 * hover));
        if let Some(back) = self.returning.as_mut().filter(|b| b.path == clip.path) {
            let map = ui.ctx().layer_transform_to_global(ui.layer_id());
            // Never over the bar above the clips.
            back.to = Some(map.unwrap_or_default() * r);
        }
        let length = self.cover(ui, index, r, hover, response.id);
        ui.painter().rect_stroke(
            r,
            16,
            Stroke::new(1.5_f32, WHITE.gamma_multiply(hover)),
            StrokeKind::Inside,
        );
        play_sign(ui, r, hover);
        let game = self.details.game(&id, &clip.path).to_owned();
        if !game.is_empty() {
            // The circle that chooses a clip needs the other corner.
            let room = match self.picked {
                Some(_) => (r.width() - 88.).min(r.width() * 0.6),
                None => r.width() * 0.6,
            };
            let label = recorder::short(&game, (room / 8.) as usize);
            let words = ui
                .painter()
                .layout_no_wrap(label, FontId::proportional(15.), WHITE);
            let tag = rect(r.left() + 12., r.top() + 12., words.size().x + 26., 28.);
            let hit = (!compact).then(|| {
                let place = tag.translate(still.min - r.min);
                interaction(ui, place, &format!("Show only {game}"))
            });
            let over = hit.as_ref().is_some_and(|h| h.hovered() || h.has_focus());
            let p = ui.painter();
            p.rect(
                tag,
                14,
                Color32::from_black_alpha(if over { 215 } else { 165 }),
                Stroke::new(1_f32, Color32::from_white_alpha(if over { 90 } else { 34 })),
                StrokeKind::Inside,
            );
            p.galley(
                tag.left_center() + vec2(13., -words.size().y * 0.5),
                words,
                WHITE,
            );
            if hit.is_some_and(|h| h.clicked()) {
                self.game = Some(game);
                self.scroll = 0.;
            }
        }
        let choosing = !compact && self.pickable_tile(ui, &id, (still, r), &response);
        self.pull(ui, &id, choosing, &response);
        if compact {
            let tag = rect(r.left() + 12., r.bottom() - 42., 116., 30.);
            ui.painter()
                .rect_filled(tag, 15, Color32::from_black_alpha(175));
            text(
                ui,
                tag.left() + 15.,
                tag.center().y,
                if index == 0 {
                    "Latest clip".to_string()
                } else if length.is_empty() {
                    "Replay".into()
                } else {
                    length
                },
                16.,
                WHITE,
            );
            if response.clicked() {
                self.open_from(ui, clip.path.clone(), &id, r);
            }
            return;
        }
        // A narrow tile has its button one line lower.
        let narrow = r.width() < 250.;
        let beside = if narrow { 6. } else { 106. };
        text(
            ui,
            r.left() + 3.,
            r.bottom() + 18.,
            recorder::short(&title, ((r.width() - beside) / 9.4) as usize),
            if narrow { 16. } else { 18. },
            WHITE,
        );
        let facts = match self.details.suggestion(&id) {
            Some(offer) => format!("Suggested: {offer}"),
            None => [format!("{:.1} MB", clip.bytes as f64 / 1e6), length]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("   ·   "),
        };
        text(
            ui,
            r.left() + 3.,
            r.bottom() + 41.,
            recorder::short(
                &facts,
                ((r.width() - if narrow { 70. } else { 106. }) / 7.6) as usize,
            ),
            15.,
            MUTED,
        );
        if choosing {
            // Look at a clip before choosing it.
            if response.clicked() && !ui.input(|i| i.modifiers.ctrl) {
                self.open_from(ui, clip.path.clone(), &id, r);
            }
            return;
        }
        let favorite = self.favorites.contains(&id);
        if button(
            ui,
            if narrow {
                rect(still.right() - 62., still.bottom() + 28., 62., 28.)
            } else {
                rect(still.right() - 92., still.bottom() + 7., 92., 36.)
            },
            if favorite { "Starred" } else { "Star" },
            favorite,
        ) {
            self.star(&id);
        }
        if response.clicked() || self.posed == Some(index) {
            self.open_from(ui, clip.path.clone(), &id, r);
        }
    }
    /// One of the first clips with this shape, for renders.
    pub fn example(&self, upright: bool) -> Option<usize> {
        (1..self.clips.len()).find(|i| (self.clips[*i].shape < 1.) == upright)
    }
    /// Close the open clip, which goes back into its tile.
    pub fn close_softly(&mut self, ctx: &Context) {
        let Some(movie) = self.player.take() else {
            return;
        };
        self.returning = movie.cover().map(|picture| Return {
            path: movie.path.clone(),
            picture,
            from: movie.shown_at,
            at: ctx.input(|i| i.time),
            to: None,
        });
    }
    /// Clips that match the search, game and favourites, in the chosen order.
    fn matches(&self, query: &str, favorites: bool) -> Vec<usize> {
        let needle = query.trim().to_lowercase();
        let mut ids: Vec<usize> = (0..self.clips.len())
            .filter(|&i| {
                let c = &self.clips[i];
                let name = c.path.file_name().unwrap_or_default().to_string_lossy();
                (!favorites || self.favorites.contains(&c.id))
                    && self
                        .game
                        .as_deref()
                        .is_none_or(|g| self.details.game(&c.id, &c.path) == g)
                    && (needle.is_empty()
                        || self.title(c).to_lowercase().contains(&needle)
                        || name.to_lowercase().contains(&needle)
                        || self.details.mentions(&c.id, &c.path, &needle))
            })
            .collect();
        match self.sort {
            Sort::Newest => {}
            Sort::Oldest => ids.sort_by_key(|&i| self.clips[i].modified),
            Sort::Largest => ids.sort_by_key(|&i| std::cmp::Reverse(self.clips[i].bytes)),
            Sort::Title => ids.sort_by_cached_key(|&i| self.title(&self.clips[i]).to_lowercase()),
        }
        ids
    }
    /// The best seconds of the clips on this page, in the order they happened.
    fn reel(&mut self, ctx: &Context, ids: &[usize]) {
        let mut clips: Vec<&Clip> = ids
            .iter()
            .map(|&i| &self.clips[i])
            // A reel of reels and exports would repeat the same moments.
            .filter(|c| {
                let name = c.path.file_name().unwrap_or_default().to_string_lossy();
                ![
                    "Reel-",
                    "Studio-",
                    "Share-",
                    "Vertical-",
                    "Edit-",
                    "Vesper rehearsal",
                ]
                .iter()
                .any(|start| name.starts_with(start))
            })
            .take(8)
            .collect();
        if clips.len() < 2 {
            self.error = "A reel needs two clips. Star some, or clear the search.".into();
            return;
        }
        clips.sort_by_key(|c| c.modified);
        let parts: Vec<_> = clips
            .iter()
            .map(|c| serde_json::json!({"path": c.path, "at": self.details.best(&c.id, &c.path)}))
            .collect();
        let mut games: Vec<_> = clips
            .iter()
            .map(|c| self.details.game(&c.id, &c.path))
            .collect();
        games.dedup();
        // A reel of several games belongs to none of them.
        let game = if games.len() == 1 { games[0] } else { "" }.to_owned();
        let input = serde_json::json!({"clips": parts, "each": 6}).to_string();
        self.error.clear();
        self.joining = Some(join::Job::launch_for(
            &game,
            ctx,
            "reel",
            vec![self.root.clone().into()],
            input.into_bytes(),
            "Making a highlight reel…".into(),
            |code| match code {
                0 => "Highlight reel ready",
                2 => "This highlight reel already exists",
                3 => "Not enough free space for a reel",
                4 => "Could not read or write clip files",
                6 => "Highlight reel cancelled",
                _ => "The reel could not be made from these clips",
            },
        ));
    }
    pub fn grid(
        &mut self,
        ui: &mut Ui,
        grid: &mut Ui,
        rec: &mut recorder::Recorder,
        query: &mut String,
        favorites: bool,
        reset: bool,
    ) {
        let (dx, dy) = extra(ui);
        self.tick(ui.ctx());
        if reset {
            self.scroll = 0.;
        }
        if button(ui, rect(783., 96., 177., 43.), "Choose folder", false) {
            self.choose(ui.ctx(), rec)
        }
        if let Some(job) = &self.joining {
            if button(ui, rect(1124., 96., 244., 43.), "Cancel", false) {
                job.cancel();
            }
        } else if !self.earlier
            && button(
                ui,
                rect(1124., 96., 244., 43.),
                if self.recovery.is_some() {
                    "Checking saves…"
                } else {
                    "Recover saves"
                },
                false,
            )
            && self.recovery.is_none()
        {
            if rec.active {
                self.error = "Stop recording before recovering saves.".into();
            } else {
                self.recover(ui.ctx());
            }
        }
        if button(ui, rect(972., 96., 139., 43.), "Refresh", false) {
            if self.recovery.is_none() {
                self.recovery_status.clear();
            }
            self.error.clear();
            self.refresh(ui.ctx());
        }
        if button(ui, rect(25., 154., 158., 38.), "My clips", !self.earlier) {
            self.switch(false, ui.ctx());
            query.clear();
        }
        if button(
            ui,
            rect(194., 154., 204., 38.),
            "Earlier captures",
            self.earlier,
        ) {
            self.switch(true, ui.ctx());
            query.clear();
        }
        let orders: Vec<_> = Sort::ALL
            .iter()
            .map(|(sort, name)| bloom::Choice::new(*name, "", *sort == self.sort))
            .collect();
        let place = rect(1210. + dx, 154., 158., 38.);
        if self.picked.is_none()
            && let Some(i) = bloom::picker(ui, place, self.sort.name(), false, 190., &orders)
        {
            self.sort = Sort::ALL[i].0;
            self.scroll = 0.;
        }
        let games = self.games();
        let mut space = 780. + dx;
        // One group is no choice, unless it hides behind a filter.
        if games.len() > 1 || self.game.is_some() {
            space -= 212.;
            let name = |g: &str| if g.is_empty() { "No game" } else { g }.to_owned();
            let mut choices = vec![bloom::Choice::new(
                "All games",
                self.clips.len().to_string(),
                self.game.is_none(),
            )];
            choices.extend(games.iter().map(|(g, n)| {
                bloom::Choice::new(name(g), n.to_string(), self.game.as_ref() == Some(g))
            }));
            let label = self.game.as_deref().map_or("All games".into(), name);
            let place = rect(998. + dx, 154., 202., 38.);
            let lit = self.game.is_some();
            if self.picked.is_none()
                && let Some(i) = bloom::picker(ui, place, &label, lit, 300., &choices)
            {
                self.game = i.checked_sub(1).map(|i| games[i].0.clone());
                self.scroll = 0.;
            }
        }
        if self.picked.is_some() {
            self.pick_bar(ui, rect(420., 154., 948. + dx, 38.), rec.active);
        }
        let picking = self.picked.is_some();
        let reel =
            self.joining.is_none() && self.recovery.is_none() && self.clips.len() > 1 && !picking;
        let choose = !self.clips.is_empty() && !picking;
        if choose {
            space -= 98.;
        }
        if reel {
            space -= 168.;
        }
        let dir = self.root.display().to_string();
        let message = if !self.recovery_status.is_empty() && self.error.is_empty() {
            self.recovery_status.clone()
        } else if self.error.is_empty() {
            format!(
                "Save folder    {}",
                recorder::short(&dir, ((space - 120.) / 9.) as usize)
            )
        } else {
            self.error.clone()
        };
        if !picking {
            text(ui, 420., 173., message, 17., MUTED);
        }
        if choose && button(ui, rect(420. + space, 154., 88., 38.), "Select", false) {
            self.picked = Some(vec![]);
        }
        let ids = self.matches(query, favorites);
        if reel
            && button(
                ui,
                rect(518. + space, 154., 158., 38.),
                "Highlight reel",
                false,
            )
        {
            if rec.active {
                self.error = "Stop recording before making a reel.".into();
            } else {
                self.reel(ui.ctx(), &ids);
            }
        }
        let ui = grid;
        let cols = (((1368. + dx) / 410.) as usize).clamp(1, 6);
        if ids.is_empty() {
            let empty = if self.loading.is_some() {
                "Looking for clips…"
            } else if favorites || !query.is_empty() || self.game.is_some() {
                "No matches. Clear the search, game or favourites."
            } else {
                "No clips here yet. Save a replay or choose a folder with MP4 files."
            };
            text(ui, 36., 260., empty, 21., MUTED);
        }
        let viewport = rect(24., 205., 1354. + dx, 584. + dy);
        // The page is painted on a transformed layer. Hit-test the viewport in
        // screen coordinates so the shell above it cannot swallow wheel events.
        let screen = ui
            .ctx()
            .layer_transform_to_global(ui.layer_id())
            .unwrap_or_default();
        let area = screen * viewport;
        if !rec.controls && ui.input(|i| i.pointer.hover_pos().is_some_and(|p| area.contains(p))) {
            let delta = ui.input_mut(|i| std::mem::take(&mut i.smooth_scroll_delta.y));
            self.scroll = (self.scroll - delta / screen.scaling).max(0.);
        }
        let shapes: Vec<_> = ids.iter().map(|&i| self.clips[i].shape).collect();
        let lines = shelf::lines(&shapes, viewport.width() - 12., cols);
        let total = lines.last().map_or(0., |l| l.top + l.height + shelf::WORDS);
        self.unload_poster();
        let mut body = ui.new_child(UiBuilder::new().max_rect(viewport).id_salt("clip-scroll"));
        body.set_clip_rect(viewport.intersect(ui.clip_rect()));
        body.spacing_mut().item_spacing.y = 0.;
        let view = ScrollArea::vertical()
            .auto_shrink([false, false])
            .vertical_scroll_offset(self.scroll)
            .show_viewport(&mut body, |ui, shown| {
                ui.set_height(total);
                let near = |l: &&shelf::Line| {
                    l.top < shown.max.y && l.top + l.height + shelf::WORDS > shown.min.y
                };
                let seen: Vec<_> = lines.iter().filter(near).collect();
                let visible = match (seen.first(), seen.last()) {
                    (Some(a), Some(b)) => &ids[a.clips.start..b.clips.end],
                    _ => &[],
                };
                if self.previews.len() > 48 {
                    self.previews
                        .retain(|key, _| visible.iter().any(|&i| self.clips[i].id == *key));
                }
                let top = ui.min_rect().top() + 5.;
                for line in seen {
                    for (i, r) in shelf::tiles(line, &shapes, 25., top + line.top) {
                        let index = ids[i];
                        ui.push_id(index, |ui| self.tile(ui, index, r, false));
                    }
                }
            });
        self.scroll = view.state.offset.y;
        self.come_back(ui.ctx());
    }
}

/// The sign in the middle of a tile that says it plays.
fn play_sign(ui: &Ui, r: Rect, hover: f32) {
    let disc = Rect::from_center_size(r.center(), Vec2::splat(44. + hover * 8.));
    surface(ui, disc, 26, Surface::Lens);
    let center = r.center();
    ui.painter().add(Shape::convex_polygon(
        vec![
            center + vec2(-5., -9.),
            center + vec2(10., 0.),
            center + vec2(-5., 9.),
        ],
        WHITE,
        Stroke::NONE,
    ));
}

/// A clip's picture in a tile. One of nearly the same shape fills it. Another
/// shape is shown whole, over a dim copy that fills the rest.
fn fitted(ui: &Ui, r: Rect, (texture, size): (TextureId, Vec2), hover: f32, tint: Color32) {
    let fraction = size.x / size.y / r.aspect_ratio();
    let zoom = 1. - 0.044 * hover;
    let filling = Rect::from_center_size(
        pos2(0.5, 0.5),
        vec2((1. / fraction).min(1.), fraction.min(1.)) * zoom,
    );
    let put = |r: Rect, radius: u8, tint: Color32, uv: Rect| {
        ui.painter()
            .add(epaint::RectShape::filled(r, radius, tint).with_texture(texture, uv));
    };
    if (0.7..1.45).contains(&fraction) {
        put(r, 16, tint, filling);
        return;
    }
    put(
        r,
        16,
        Color32::from_gray(70).gamma_multiply(f32::from(tint.a()) / 255.),
        filling,
    );
    let inner = r.size() * vec2(fraction.min(1.), (1. / fraction).min(1.));
    let whole = Rect::from_center_size(pos2(0.5, 0.5), Vec2::splat(1.));
    put(Rect::from_center_size(r.center(), inner), 0, tint, whole);
}

fn select_root(dir: &Path, config: &Path) -> io::Result<()> {
    check_folder(dir)?;
    store(config, &dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn library_scrolls_past_first_screen_and_resets_on_filter() {
        let ctx = Context::default();
        let mut app = App::new(&ctx);
        app.go(1);
        let mut lib = Library::load();
        // Never read the real folder instead, however slow this PC is.
        lib.last = Some(Instant::now() + Duration::from_secs(3600));
        for i in 0..50 {
            let id = format!("Replay {i}");
            lib.previews.insert(id.clone(), (None, 1.));
            lib.clips.push(Clip {
                path: PathBuf::from(format!("{i}.mp4")),
                title: id.clone(),
                id,
                bytes: 1,
                modified: SystemTime::now(),
                shape: shelf::WIDE,
            });
        }
        app.shelf = Some(lib);
        let draw = |app: &mut App, scroll: f32| {
            let mut events = vec![Event::PointerMoved(pos2(600., 440.))];
            if scroll != 0. {
                events.push(Event::MouseWheel {
                    unit: MouseWheelUnit::Point,
                    delta: vec2(0., scroll),
                    modifiers: Modifiers::NONE,
                });
            }
            let _ = ctx.run(
                RawInput {
                    events,
                    screen_rect: Some(rect(0., 0., 1400., 860.)),
                    ..Default::default()
                },
                |ctx| app.draw(ctx),
            );
        };
        draw(&mut app, 0.);
        for _ in 0..25 {
            draw(&mut app, -160.);
        }
        assert!(app.shelf.as_ref().unwrap().scroll > 600.);
        app.shelf.as_mut().unwrap().clips.truncate(1);
        draw(&mut app, 0.);
        assert_eq!(app.shelf.as_ref().unwrap().scroll, 0.);
    }
    pub fn clip(name: &str, bytes: u64, age: u64) -> Clip {
        Clip {
            path: PathBuf::from(name),
            title: name.into(),
            id: name.into(),
            bytes,
            modified: SystemTime::now() - Duration::from_secs(age),
            shape: shelf::WIDE,
        }
    }
    #[test]
    fn storage_limit_spares_what_matters() {
        let clips = [
            clip("Vesper-9-1.mp4", 10, 1),
            clip("Vesper-8-1.mp4", 10, 2),
            clip("Vesper-7-1.mp4", 10, 3),
            clip("Vesper-6-1.mp4", 10, 4),
            clip("Vesper-5-1.mp4", 10, 5),
            clip("Vesper-4-1.mp4", 10, 6),
            clip("holiday.mp4", 10, 9),
        ];
        let starred = |c: &Clip| c.id.starts_with("Vesper-5");
        assert!(surplus(&clips, 70, starred).is_empty());
        // The oldest goes first. Imported and starred files stay.
        assert_eq!(surplus(&clips, 60, starred), [5]);
        // Even a tiny limit leaves the three newest clips.
        assert_eq!(surplus(&clips, 1, starred), [5, 3]);
    }
    #[test]
    fn search_sort_and_games() {
        let mut lib = Library::load();
        lib.clips = vec![clip("Vesper-2-1.mp4", 5, 1), clip("Vesper-1-1.mp4", 9, 2)];
        lib.details = details::Details::with(
            "Vesper-1-1.mp4",
            details::Study {
                game: "Rocket League".into(),
                title: "Hat trick".into(),
                evidence: vec![(3., "Aerial goal".into())],
                ..Default::default()
            },
        );
        assert_eq!(lib.matches("", false), [0, 1]);
        assert_eq!(lib.matches("aerial", false), [1]);
        assert_eq!(lib.matches("rocket", false), [1]);
        lib.sort = Sort::Largest;
        assert_eq!(lib.matches("", false), [1, 0]);
        lib.game = Some("Rocket League".into());
        assert_eq!(lib.matches("", false), [1]);
        assert!(lib.matches("Vesper-2", false).is_empty());
    }
    #[test]
    fn folders_bookmarks_and_incomplete_saves() {
        let root = std::env::temp_dir().join(format!(
            "vesper-library-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let first = root.join("First directory");
        let second = root.join("Clips É");
        for dir in [&first, &second] {
            fs::create_dir_all(dir).unwrap();
        }
        let config = root.join("folder.json");
        select_root(&first, &config).unwrap();
        let original = first.join("Vesper-1234-50.mp4");
        fs::write(&original, b"sample").unwrap();
        fs::write(first.join("partial.mp4.partial"), b"incomplete").unwrap();
        fs::write(first.join("empty.mp4"), []).unwrap();
        let clips = scan(&first, false).unwrap();
        assert_eq!(clips.len(), 1);
        let favorites = HashSet::from([clips[0].id.clone()]);
        let saved = root.join("stars.json");
        store(&saved, &favorites).unwrap();
        select_root(&second, &config).unwrap();
        assert!(select_root(&root.join("offline"), &config).is_err());
        assert_eq!(read::<PathBuf>(&config).unwrap(), second);
        assert_eq!(fs::read(&original).unwrap(), b"sample");
        assert!(scan(&second, false).unwrap().is_empty());
        let session = second.join("window-42");
        fs::create_dir(&session).unwrap();
        fs::write(session.join("replay-45.mp4"), b"old").unwrap();
        fs::write(session.join("other.mp4"), b"unrelated").unwrap();
        assert_eq!(scan(&second, true).unwrap().len(), 1);
        let moved = second.join(original.file_name().unwrap());
        fs::rename(original, moved).unwrap();
        let reloaded = read::<HashSet<String>>(&saved).unwrap();
        assert!(reloaded.contains(&scan(&second, false).unwrap()[0].id));
        fs::remove_dir_all(root).unwrap();
    }
}
