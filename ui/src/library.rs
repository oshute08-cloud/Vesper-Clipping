use super::*;
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{self, Receiver},
    },
    time::SystemTime,
};
use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};

pub(super) fn settings() -> PathBuf {
    PathBuf::from(std::env::var_os("LOCALAPPDATA").expect("Windows local application data"))
        .join("Vesper")
}
fn default_root() -> PathBuf {
    player::folder(None)
        .ok()
        .flatten()
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join("Videos")
        })
        .join("Vesper")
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

fn date(time: SystemTime) -> String {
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
struct Clip {
    path: PathBuf,
    title: String,
    modified: SystemTime,
    bytes: u64,
    id: String,
}
impl Clip {
    fn new(path: PathBuf) -> Option<Self> {
        if !path.extension()?.eq_ignore_ascii_case("mp4") {
            return None;
        }
        let metadata = path.symlink_metadata().ok()?;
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
                        .filter_map(|f| Clip::new(f.path())),
                );
            }
        } else if let Some(c) = Clip::new(item.path()) {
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
fn thumbnail(path: &Path, small: Option<Small>) -> (Option<ColorImage>, f64, Option<Small>) {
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
    let (picture, seconds) = player::thumbnail(path);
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
    earlier: bool,
    first: bool,
    clips: Vec<Clip>,
    favorites: HashSet<String>,
    scroll: f32,
    pub(super) error: String,
    previews: HashMap<String, (Option<TextureHandle>, f64)>,
    small: HashMap<String, Small>,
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
    files: worker::Worker,
    pictures: worker::Worker,
}
impl Library {
    pub fn recent(&mut self, ui: &mut Ui, growth: f32) -> bool {
        self.tick(ui.ctx());
        let (dx, dy) = extra(ui);
        let r = rect(24., 86., 872. + dx, 460. + growth);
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
            let count = (((1368. + dx) / 320.) as usize).clamp(1, 8);
            let step = (1368. + dx) / count as f32;
            for i in 0..count {
                let r = rect(
                    24. + i as f32 * step,
                    626. + growth,
                    step - 16.,
                    125. + dy - growth,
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
    pub fn count(&self) -> usize {
        self.clips.len()
    }
    pub fn saved(&mut self, ctx: &Context, path: PathBuf) {
        self.latest = Some(path);
        self.switch(false, ctx);
    }
    pub fn load() -> Self {
        let config = settings();
        let configured =
            read::<PathBuf>(&config.join("clip-root.json")).filter(|p| p.is_absolute());
        let first = configured.is_none();
        let root = configured.unwrap_or_else(default_root);
        Self {
            root,
            owner: 0,
            player: None,
            parked: None,
            earlier: false,
            first,
            clips: vec![],
            favorites: read(&config.join("favorites.json")).unwrap_or_default(),
            scroll: 0.,
            error: String::new(),
            previews: HashMap::new(),
            small: HashMap::new(),
            pending: None,
            loading: None,
            recovery: None,
            recovery_status: String::new(),
            joining: None,
            parts: vec![],
            last: None,
            latest: None,
            edit: None,
            files: worker::Worker::default(),
            pictures: worker::Worker::default(),
        }
    }
    fn refresh(&mut self, ctx: &Context) {
        let earlier = self.earlier;
        let path = if earlier {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .unwrap()
                .join("runs")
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
            let python = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default())
                .join(r"Python\pythoncore-3.12-64\python.exe");
            let result = std::process::Command::new(python)
                .creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
                .current_dir(recorder::root())
                .args(["-B", "lab/recover.py"])
                .arg(root)
                .stderr(std::process::Stdio::null())
                .output()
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
    pub fn close(&mut self) {
        self.player = None;
        self.parked = None;
    }
    /// Thumbnails belong to Home and Library. Small compressed copies stay, so
    /// they return quickly.
    pub fn unload_images(&mut self) {
        self.pending = None;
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
    /// Loaded thumbnails, for checks.
    pub fn images(&self) -> usize {
        self.previews.values().filter(|(t, _)| t.is_some()).count()
    }
    pub fn open(&mut self, path: PathBuf) {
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
    pub fn watch(&mut self, ui: &mut Ui, blocked: bool, capturing: bool) {
        if let Some(movie) = &mut self.player {
            let title = self
                .clips
                .iter()
                .find(|c| c.path == movie.path)
                .map(|c| c.title.clone())
                .unwrap_or_else(|| "Saved replay".into());
            if movie.show(ui, &title, blocked) {
                self.player = None;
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
                    self.player = None;
                    self.error.clear();
                    self.joining = Some(join::Job::start(
                        ui.ctx(),
                        self.root.clone(),
                        std::mem::take(&mut self.parts),
                    ));
                    self.scroll = 0.;
                    ui.ctx().request_repaint();
                }
            }
        }
    }
    fn tile(&mut self, ui: &mut Ui, index: usize, r: Rect, compact: bool) {
        let clip = &self.clips[index];
        let id = clip.id.clone();
        let response = interaction(ui, r, &format!("Play {}", clip.title))
            .on_hover_text(clip.path.display().to_string());
        let hover = tween(
            ui,
            response.id.with("clip"),
            response.hovered() || response.has_focus(),
        );
        let r = r.translate(vec2(0., -2.0 * hover));
        media_slot(ui, r);
        let mut length = String::new();
        let ready = self.previews.get(&id).is_some_and(|(t, _)| t.is_some());
        let loaded = tween(ui, response.id.with(("loaded", &id)), ready);
        if let Some((texture, seconds)) = self.previews.get(&id) {
            if let Some(t) = texture {
                let size = t.size_vec2();
                let fraction = (size.x / size.y) / (r.width() / r.height());
                let uv = Rect::from_center_size(
                    pos2(0.5, 0.5),
                    vec2((1. / fraction).min(1.), fraction.min(1.)) * (1. - 0.044 * hover),
                );
                Image::new(t)
                    .uv(uv)
                    .tint(Color32::from_white_alpha((loaded * 255.) as u8))
                    .corner_radius(16)
                    .paint_at(ui, r);
            }
            if *seconds > 0. {
                length = clock(*seconds as f32);
            }
        } else if self.pending.is_none() {
            let (tx, rx) = mpsc::channel();
            let path = clip.path.clone();
            let key = id.clone();
            let ctx = ui.ctx().clone();
            self.pending = Some(rx);
            let small = self.small.get(&id).cloned();
            self.pictures.run(move || {
                let (image, duration, small) = thumbnail(&path, small);
                let _ = tx.send((key, image, duration, small));
                ctx.request_repaint();
            });
        }
        ui.painter().rect_stroke(
            r,
            16,
            Stroke::new(1.5_f32, WHITE.gamma_multiply(hover)),
            StrokeKind::Inside,
        );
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
                self.open(clip.path.clone());
            }
            return;
        }
        text(
            ui,
            r.left() + 3.,
            r.bottom() + 18.,
            recorder::short(&clip.title, ((r.width() - 106.) / 10.) as usize),
            18.,
            WHITE,
        );
        text(
            ui,
            r.left() + 3.,
            r.bottom() + 41.,
            format!(
                "MP4    ·    {:.1} MB    {}",
                clip.bytes as f64 / 1e6,
                length
            ),
            15.,
            MUTED,
        );
        let favorite = self.favorites.contains(&id);
        if button(
            ui,
            rect(r.right() - 92., r.bottom() + 7., 92., 36.),
            if favorite { "Starred" } else { "Star" },
            favorite,
        ) {
            let mut changed = self.favorites.clone();
            if !changed.remove(&id) {
                changed.insert(id);
            }
            if store(&settings().join("favorites.json"), &changed).is_ok() {
                self.favorites = changed;
            } else {
                self.error = "Could not update favourites.".into();
            }
        }
        if response.clicked() {
            self.open(clip.path.clone());
        }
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
            if button(ui, rect(1124., 96., 244., 43.), "Cancel join", false) {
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
        let dir = self.root.display().to_string();
        let message = if !self.recovery_status.is_empty() && self.error.is_empty() {
            self.recovery_status.clone()
        } else if self.error.is_empty() {
            format!(
                "Save folder    {}",
                recorder::short(&dir, ((840. + dx) / 9.) as usize)
            )
        } else {
            self.error.clone()
        };
        text(ui, 420., 173., message, 17., MUTED);
        let ui = grid;
        let needle = query.to_lowercase();
        let ids: Vec<_> = self
            .clips
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                (!favorites || self.favorites.contains(&c.id))
                    && (c.title.to_lowercase().contains(&needle)
                        || c.path
                            .file_name()
                            .unwrap()
                            .to_string_lossy()
                            .to_lowercase()
                            .contains(&needle))
            })
            .map(|(i, _)| i)
            .collect();
        let cols = (((1368. + dx) / 410.) as usize).clamp(1, 6);
        if ids.is_empty() {
            let empty = if self.loading.is_some() {
                "Looking for clips…"
            } else if favorites || !query.is_empty() {
                "No matches. Clear search or favourites."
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
        let width = (viewport.width() - 12.) / cols as f32;
        let height = ((width - 16.) * 9. / 16.).clamp(170., 345.) + 69.;
        let mut body = ui.new_child(UiBuilder::new().max_rect(viewport).id_salt("clip-scroll"));
        body.set_clip_rect(viewport.intersect(ui.clip_rect()));
        body.spacing_mut().item_spacing.y = 0.;
        let view = ScrollArea::vertical()
            .auto_shrink([false, false])
            .vertical_scroll_offset(self.scroll)
            .show_rows(&mut body, height, ids.len().div_ceil(cols), |ui, rows| {
                let first = rows.start * cols;
                let end = (rows.end * cols).min(ids.len());
                let visible = &ids[first.min(end)..end];
                if self.previews.len() > 36 {
                    self.previews
                        .retain(|key, _| visible.iter().any(|&i| self.clips[i].id == *key));
                }
                let top = ui.cursor().top();
                for (j, &index) in visible.iter().enumerate() {
                    let r = rect(
                        25. + (j % cols) as f32 * width,
                        top + 5. + (j / cols) as f32 * height,
                        width - 16.,
                        height - 69.,
                    );
                    ui.push_id(index, |ui| self.tile(ui, index, r, false));
                }
            });
        self.scroll = view.state.offset.y;
    }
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
        lib.last = Some(Instant::now());
        for i in 0..50 {
            let id = format!("Replay {i}");
            lib.previews.insert(id.clone(), (None, 1.));
            lib.clips.push(Clip {
                path: PathBuf::from(format!("{i}.mp4")),
                title: id.clone(),
                id,
                bytes: 1,
                modified: SystemTime::now(),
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
