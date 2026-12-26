//! Render the player's states for lab/review-ui.ps1 with real pointer input.
use super::*;

/// Name, fullscreen, and pointer position in a 1600 x 900 window.
const SHOTS: [(&str, bool, Option<Pos2>); 55] = [
    ("Player", false, None),
    ("Player-full", true, None),
    ("Player-speed", true, Some(pos2(302., 829.))),
    ("Player-rate", true, Some(pos2(302., 829.))),
    ("Player-scrub", true, Some(pos2(700., 779.))),
    ("Player-clear", true, None),
    ("Home", false, None),
    ("Tour", false, None),
    ("Tour-1", false, None),
    ("Tour-3", false, None),
    ("Tour-8", false, None),
    ("Tour-11", false, None),
    ("Tour-15", false, None),
    ("Customise", false, Some(pos2(708., 538.))),
    ("Capture-picker", false, Some(pos2(708., 538.))),
    ("Capture-desktop", false, None),
    ("Library", false, Some(pos2(330., 380.))),
    ("Library-pick", false, None),
    ("Library-games", false, Some(pos2(1255., 206.))),
    ("Settings", false, None),
    ("Settings-recording", false, None),
    ("Settings-extras", false, None),
    ("Settings-sound", false, None),
    ("Settings-shortcuts", false, None),
    ("Settings-storage", false, None),
    ("Settings-appearance", false, None),
    ("Settings-pc", false, None),
    ("Live-stream", false, None),
    ("Live-air", false, None),
    ("Live-scene", false, None),
    ("Hardware", false, None),
    ("Hardware-pick", false, None),
    ("Studio", false, None),
    ("Studio-fade", false, Some(pos2(305., 673.))),
    ("Studio-trim", false, Some(pos2(757., 637.))),
    ("Studio-order", false, Some(pos2(420., 637.))),
    ("Studio-sections", false, Some(pos2(949., 146.))),
    ("Studio-timelines", false, Some(pos2(1282., 155.))),
    ("Studio-choose", false, None),
    ("Studio-watch", false, None),
    ("Studio-presets", false, Some(pos2(1406., 201.))),
    ("Studio-format", false, None),
    ("Studio-bright", false, None),
    ("Studio-vertical", false, None),
    ("Studio-look", false, None),
    ("Studio-colour", false, None),
    ("Studio-layers", false, None),
    ("Studio-song", false, None),
    ("Studio-piece", false, None),
    ("Studio-inputs", false, None),
    ("Studio-pad", false, None),
    ("Studio-webcam", false, None),
    ("Studio-cutout", false, None),
    ("Studio-aim", false, None),
    ("Studio-lost", false, None),
];
#[derive(Default)]
pub struct Reel {
    step: usize,
    since: Option<Instant>,
    pending: bool,
    held: bool,
    pointer: Option<Pos2>,
    switches: Option<Switches>,
    film: Option<Film>,
    trial: studio::Trial,
}
impl Reel {
    /// Whether pages should move as they do in use.
    pub fn is_moving(&self) -> bool {
        self.switches.is_some() || self.film.is_some()
    }
    /// Count tab switches and memory instead of rendering images.
    pub fn switching() -> Self {
        Self {
            switches: Some(Switches::default()),
            ..Self::default()
        }
    }
    pub fn point(&mut self, input: &mut RawInput) {
        if let Some(film) = &self.film {
            input.time = Some(film.clock);
            return;
        }
        if self.switches.is_some() {
            return;
        }
        let Some((name, _, target)) = SHOTS.get(self.step) else {
            // Let go of the last drag.
            if std::mem::take(&mut self.held) {
                input.events.push(Event::PointerButton {
                    pos: self.pointer.unwrap_or_default(),
                    button: PointerButton::Primary,
                    pressed: false,
                    modifiers: Modifiers::NONE,
                });
            }
            return;
        };
        let elapsed = self.since.map_or(0., |s| s.elapsed().as_secs_f32());
        // Fold the menu of sections away again.
        if *name == "Studio-format" && elapsed < 0.1 {
            input.events.push(Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            });
        }
        // Click the speed control twice, then hold the timeline and creep.
        let mut pos = target.unwrap_or(pos2(-50., -50.));
        let press = match *name {
            "Player-speed" | "Library-games" | "Studio-sections" | "Studio-timelines"
            | "Studio-presets" => (0.2..0.3).contains(&elapsed),
            "Player-rate" => {
                pos = pos2(646., 717.);
                (0.2..0.3).contains(&elapsed)
            }
            "Player-scrub" => {
                pos.x += (elapsed - 0.4).max(0.) * 40.;
                elapsed > 0.2
            }
            // Shrink the first widget from its lower right corner.
            "Studio-trim" | "Studio-fade" => {
                pos.x += (elapsed - 0.4).clamp(0., 1.) * 60.;
                elapsed > 0.2
            }
            "Studio-order" => {
                pos.x += (elapsed - 0.4).clamp(0., 1.) * 560.;
                elapsed > 0.2
            }
            "Customise" => {
                pos -= vec2(80., 62.) * ((elapsed - 0.4) * 2.).clamp(0., 1.);
                elapsed > 0.2
            }
            _ => false,
        };
        if self.pointer != Some(pos) {
            self.pointer = Some(pos);
            input.events.push(Event::PointerMoved(pos));
        }
        if press != self.held {
            self.held = press;
            input.events.push(Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: press,
                modifiers: Modifiers::NONE,
            });
        }
    }
}
impl App {
    pub fn render_clip(&mut self, ctx: &Context) {
        if self.reel.as_ref().is_some_and(|r| r.switches.is_some()) {
            self.draw(ctx);
            if let Some(s) = self.reel.as_mut().and_then(|r| r.switches.as_mut()) {
                s.draws += 1;
            }
            self.measure_switches(ctx);
            return;
        }
        if self.reel.is_some() && std::env::var_os("VESPER_REVIEW_FILM").is_some() {
            self.film(ctx);
            return;
        }
        let (Some(reel), Some(dir)) = (&mut self.reel, &self.review) else {
            return;
        };
        // `VESPER_REVIEW_ONLY=Library,Settings` skips every other render.
        if let Ok(only) = std::env::var("VESPER_REVIEW_ONLY") {
            while SHOTS
                .get(reel.step)
                .is_some_and(|s| !only.split(',').any(|o| o == s.0))
            {
                reel.step += 1;
            }
            if reel.step >= SHOTS.len() {
                ctx.send_viewport_cmd(ViewportCommand::Close);
                self.quit = true;
                return;
            }
        }
        let since = *reel.since.get_or_insert_with(Instant::now);
        let shot = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if let Some(image) = shot {
            // The picture would look fine, only without its colours.
            let colourless = self.cinema.as_ref().is_some_and(|c| c.colourless());
            assert!(!colourless, "the grade shader failed");
            let bytes: Vec<_> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
            image::save_buffer(
                dir.join(format!(
                    "{}.png",
                    SHOTS.get(reel.step).map_or("Studio-blend", |s| s.0)
                )),
                &bytes,
                image.width() as u32,
                image.height() as u32,
                image::ColorType::Rgba8,
            )
            .expect("write review image");
            reel.step += 1;
            reel.since = None;
            reel.pending = false;
        } else if reel.step < SHOTS.len()
            && !reel.pending
            && since.elapsed() > Duration::from_millis(1200)
        {
            ctx.send_viewport_cmd(ViewportCommand::Screenshot(Default::default()));
            reel.pending = true;
        }
        let shown = reel.step;
        let shot = SHOTS.get(shown);
        if shot.is_some_and(|s| s.0.starts_with("Studio")) {
            if self.tab != 3 {
                self.desk = studio::Studio::load(dir.join("studio"));
                self.go(3);
                let clip = std::env::var_os("VESPER_REVIEW_CLIP").unwrap();
                self.desk.open(clip.into(), "Review clip".into());
            }
            if shot.is_some_and(|s| s.0 == "Studio-lost") {
                self.desk.pose_lines(true);
                self.draw(ctx);
                ctx.request_repaint();
                return;
            }
            // Loading time is not part of the pause before a render.
            if !self.desk.review() {
                self.reel.as_mut().unwrap().since = None;
            } else if let Some(s) = shot {
                self.desk.pose(s.0);
                if s.0 == "Studio-bright" && !self.desk.bright_ready(ctx) {
                    self.reel.as_mut().unwrap().since = None;
                }
                if s.0 == "Studio-timelines" {
                    self.desk.pose_lines(false);
                }
                let watch = s.0 == "Studio-watch";
                if s.0 != "Studio-choose" && !watch {
                    self.desk.choosing = None;
                } else if self.desk.choosing.is_none()
                    && let Some(lib) = &self.shelf
                {
                    self.desk.choose();
                    if let Some(chooser) = &mut self.desk.choosing {
                        lib.pose_choice(chooser);
                    }
                }
                if let Some(lib) = self.shelf.as_mut().filter(|_| watch) {
                    lib.pose_watch();
                    if lib.player.as_ref().is_none_or(|m| m.sharp().is_none()) {
                        self.reel.as_mut().unwrap().since = None;
                    }
                }
                // Wait for the pictures of the first rows.
                let bare = self.shelf.as_ref().is_some_and(|l| l.images() < 12);
                if s.0 == "Studio-choose" && bare && self.start.elapsed() < Duration::from_secs(120)
                {
                    self.reel.as_mut().unwrap().since = None;
                }
            }
            self.draw(ctx);
            ctx.request_repaint();
            return;
        }
        if let Some(s) = shot.filter(|s| s.0.starts_with("Hardware")) {
            let card = hardware::Hardware {
                processor: "Ryzen 5 5600".into(),
                threads: 12,
                memory_gb: 16,
                card: "NVIDIA GeForce RTX 3060".into(),
                maker: hardware::Maker::Nvidia,
                records: "NVIDIA's own encoder".into(),
                card_gb: 11.8,
                width: 2560,
                height: 1440,
                hertz: 165,
                hdr: true,
                h264: true,
                hevc: true,
                ten_bits: true,
                free_gb: 42,
                ..Default::default()
            };
            let mut now = self.choice();
            (now.profile.fps, now.advanced.effort) = (60, 1);
            (now.limit, now.used) = (None, 35);
            let pick = s.0 == "Hardware-pick";
            self.hardware = Some(hardware::Setup::posed(card, &now, pick));
            self.go(0);
            self.draw(ctx);
            self.hardware = None;
            ctx.request_repaint();
            return;
        }
        if let Some(s) = shot.filter(|s| s.0.starts_with("Tour")) {
            let step = s.0.strip_prefix("Tour-").and_then(|n| n.parse().ok());
            self.tour = Some(tour::Tour::posed(step));
            tour::pose(self, step);
            if let Some(lib) = &mut self.shelf {
                lib.player = None;
            }
            self.draw(ctx);
            self.tour = None;
            ctx.request_repaint();
            return;
        }
        if shot.is_some_and(|s| s.0 == "Home") {
            self.settings = false;
            if self.tab != 0 {
                self.go(0);
            }
            if let Some(lib) = &mut self.shelf {
                lib.player = None;
                // Loading time is not part of the pause before a render.
                if !lib.sharp() && self.start.elapsed() < Duration::from_secs(20) {
                    self.reel.as_mut().unwrap().since = None;
                }
            }
            self.draw(ctx);
            ctx.request_repaint();
            return;
        }
        if shot.is_some_and(|s| s.0 == "Customise") {
            if !self.workspace.editing() {
                self.go(0);
                self.workspace.begin(0);
            }
            self.draw(ctx);
            ctx.request_repaint();
            return;
        }
        if shot.is_some_and(|s| s.0 == "Capture-picker") {
            // Never list the real windows of this PC in a review image.
            if !self.recorder.open {
                self.go(2);
                self.recorder.open = true;
            }
            self.draw(ctx);
            ctx.request_repaint();
            return;
        }
        if shot.is_some_and(|s| s.0 == "Capture-desktop") {
            self.recorder.open = false;
            self.recorder.automation.follow = true;
            self.draw(ctx);
            ctx.request_repaint();
            return;
        }
        if shot.is_none() && self.tab == 3 {
            let dir = dir.clone();
            // One picture from the middle of a blend while it plays.
            if (0.3..0.7).contains(&self.desk.veil()) && reel.step == SHOTS.len() {
                ctx.send_viewport_cmd(ViewportCommand::Screenshot(UserData::default()));
            }
            let trial = &mut reel.trial;
            if let Some(report) = self.desk.rehearse(trial, &dir) {
                std::fs::write(dir.join("studio.txt"), report).expect("write Studio report");
                ctx.send_viewport_cmd(ViewportCommand::Close);
                self.quit = true;
                return;
            }
            self.draw(ctx);
            ctx.request_repaint();
            return;
        }
        if let Some(s) = shot.filter(|s| s.0.starts_with("Library") || s.0.starts_with("Settings"))
        {
            self.recorder.open = false;
            if s.0 == "Library" && self.tab != 1 {
                self.go(1);
            }
            self.settings = s.0.starts_with("Settings");
            let first = SHOTS.iter().position(|s| s.0 == "Settings").unwrap();
            self.section = shown.saturating_sub(first);
            if let Some(lib) = &mut self.shelf {
                lib.player = None;
                lib.pose_pick(s.0 == "Library-pick");
            }
            self.draw(ctx);
            ctx.request_repaint();
            return;
        }
        if let Some(s) = shot.filter(|s| s.0.starts_with("Live")) {
            self.settings = false;
            if self.tab != 4 {
                self.go(4);
            }
            self.live_scene.pose(s.0);
            self.draw(ctx);
            ctx.request_repaint();
            return;
        }
        if shot.is_some_and(|s| s.0 == "Player")
            && let Some(lib) = &mut self.shelf
        {
            lib.pose();
        }
        let movie = self.shelf.as_mut().and_then(|s| s.player.as_mut());
        let (Some(&(name, full, _)), Some(movie)) = (shot, movie) else {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            self.quit = true;
            return;
        };
        movie.fullscreen = full;
        movie.review(name == "Player-clear");
        movie.pose_inputs(dir.join("pressed.json"));
        self.draw(ctx);
        ctx.request_repaint();
    }
}

/// Renders animations one step at a time, on a clock of its own.
struct Film {
    clock: f64,
    step: usize,
    pending: bool,
    drawn: usize,
}
/// Frames of each scene, and the time between two of them.
const FRAMES: usize = 9;
const PACE: f64 = 0.045;
const SCENES: [&str; 11] = [
    "wide-open",
    "wide-close",
    "upright-open",
    "upright-close",
    "export-ask",
    "settings-open",
    "settings-close",
    "mixer-open",
    "mixer-close",
    "dialog-open",
    "dialog-close",
];
impl App {
    fn film(&mut self, ctx: &Context) {
        let dir = self.review.clone().unwrap();
        let film = self.reel.as_mut().unwrap().film.get_or_insert(Film {
            clock: 10.,
            step: 0,
            pending: false,
            drawn: 0,
        });
        let shot = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        film.drawn += 1;
        // `VESPER_REVIEW_ONLY=wide-open,wide-close` films only those.
        if let Ok(only) = std::env::var("VESPER_REVIEW_ONLY") {
            while SCENES
                .get(film.step / FRAMES)
                .is_some_and(|s| !only.split(',').any(|o| o == *s))
            {
                film.step += FRAMES;
            }
        }
        ctx.style_mut(|s| s.animation_time = 0.16);
        let (scene, frame) = (film.step / FRAMES, film.step % FRAMES);
        if let Some(image) = shot {
            let bytes: Vec<_> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
            let (w, h) = (image.width() as u32, image.height() as u32);
            let name = format!("{}-{frame}.png", SCENES[scene]);
            image::save_buffer(dir.join(name), &bytes, w, h, image::ColorType::Rgba8)
                .expect("write film frame");
            film.step += 1;
            film.pending = false;
            if let Some(lib) = &mut self.shelf {
                lib.posed = None;
            }
            // Let one scene settle before the next.
            if frame + 1 == FRAMES {
                film.clock += 2.;
                film.drawn = 35;
            } else {
                film.clock += PACE;
            }
        } else if scene < SCENES.len()
            && frame == 0
            && (self.tab != 1
                || (self.shelf.as_ref()).is_some_and(|l| l.player.is_some() || l.images() < 4))
            && matches!(SCENES[scene], "wide-open" | "upright-open")
        {
            // The clips and their pictures come first.
            self.tab = 1;
            film.drawn = 20;
            if let Some(lib) = &mut self.shelf {
                lib.player = None;
            }
        } else if film.drawn > 40 && !film.pending && scene < SCENES.len() {
            if frame == 0 {
                let press = |ctx: &Context, r: Rect| bloom::pressed_at(ctx, r);
                let lib = self.shelf.as_mut().unwrap();
                match SCENES[scene] {
                    "wide-open" => lib.posed = lib.example(false),
                    "upright-open" => lib.posed = lib.example(true),
                    "wide-close" | "upright-close" => lib.close_softly(ctx),
                    "export-ask" => {
                        self.tab = 3;
                        press(ctx, rect(916., 380., 240., 44.));
                        self.desk.sure = Some((false, "Rocket League".into()));
                    }
                    "settings-open" => self.settings = true,
                    "settings-close" => self.settings = false,
                    "mixer-open" => {
                        self.tab = 2;
                        press(ctx, rect(1100., 620., 190., 40.));
                        self.recorder.mixer.open = true;
                    }
                    "mixer-close" => self.recorder.mixer.open = false,
                    "dialog-open" => {
                        press(ctx, rect(44., 720., 212., 42.));
                        self.confirm_stop = true;
                    }
                    _ => self.confirm_stop = false,
                }
                if SCENES[scene] == "settings-open" {
                    self.desk.sure = None;
                }
            }
            ctx.send_viewport_cmd(ViewportCommand::Screenshot(Default::default()));
            self.reel.as_mut().unwrap().film.as_mut().unwrap().pending = true;
        } else if scene == SCENES.len() {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            self.quit = true;
            return;
        }
        self.draw(ctx);
        ctx.request_repaint();
    }
}

/// Visits every tab, then minimises with a clip open. See lab/switch_check.py.
#[derive(Default)]
struct Switches {
    count: usize,
    sleeps: usize,
    phase: usize,
    since: Option<Instant>,
    draws: usize,
    before: usize,
    rows: String,
}
const SLEEPS: usize = 5;

impl App {
    fn log_switch(&mut self, ctx: &Context, name: &str) {
        use windows_sys::Win32::System::{
            ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
            Threading::{GetCurrentProcess, GetProcessHandleCount},
        };
        let mut memory: PROCESS_MEMORY_COUNTERS_EX = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of_val(&memory) as u32;
        let mut handles = 0;
        // Both calls only read counters for this process.
        unsafe {
            GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut memory).cast(), size);
            GetProcessHandleCount(GetCurrentProcess(), &mut handles);
        }
        let textures: usize = ctx
            .tex_manager()
            .read()
            .allocated()
            .map(|(_, t)| t.bytes_used())
            .sum();
        let lib = self.shelf.as_ref();
        let images = lib.map_or(0, |l| l.images());
        let movie = lib.and_then(|l| l.player.as_ref());
        let frame = movie.and_then(|m| m.resting()).unwrap_or(-1);
        let open = usize::from(movie.is_some() || self.desk.movie.is_some());
        let s = self.reel.as_mut().unwrap().switches.as_mut().unwrap();
        let drawn = s.draws - s.before;
        s.before = s.draws;
        s.rows += &format!(
            "{name},{},{:.1},{handles},{:.1},{images},{open},{frame},{drawn}\n",
            s.count,
            memory.PrivateUsage as f64 / 1048576.,
            textures as f64 / 1048576.,
        );
    }
    pub fn measure_switches(&mut self, ctx: &Context) {
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        if self.quit {
            return;
        }
        let Some(s) = self.reel.as_mut().and_then(|r| r.switches.as_mut()) else {
            return;
        };
        let target = std::env::var("VESPER_REVIEW_CYCLE")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(100);
        let clip = std::env::var_os("VESPER_REVIEW_CLIP").map(std::path::PathBuf::from);
        let elapsed = s.since.get_or_insert_with(Instant::now).elapsed();
        let after = |ms| elapsed > Duration::from_millis(ms);
        let (count, phase, sleeps) = (s.count, s.phase, s.sleeps);
        let next = |app: &mut Self, phase| {
            let s = app.reel.as_mut().unwrap().switches.as_mut().unwrap();
            s.phase = phase;
            s.since = Some(Instant::now());
        };
        let hwnd = self.shelf.as_ref().map_or(0, |l| l.owner) as _;
        match phase {
            // Library also opens a clip, so every round creates a decoder.
            0 if self.tab == 1 && after(450) => {
                if let (Some(lib), Some(path)) = (&mut self.shelf, clip) {
                    lib.open(path);
                    if let Some(movie) = &mut lib.player {
                        movie.silence();
                    }
                }
                next(self, 1);
            }
            1 if after(500) => {
                self.log_switch(ctx, "clip");
                next(self, 2);
            }
            // Studio opens it too, with its waveforms.
            0 if self.tab == 3 && after(200) => {
                if let Some(path) = clip {
                    // Never touch the user's own edits.
                    let home = self.review.as_ref().unwrap().join("studio");
                    self.desk.move_home(home);
                    self.desk.open(path, "Clip".into());
                }
                next(self, 8);
            }
            // Words, a song and pieces, so all of it must be released again.
            8 if !after(1500) => {
                if self.desk.review() {
                    self.desk.pose("Studio-layers");
                    self.desk.pose("Studio-song");
                }
            }
            8 => {
                self.log_switch(ctx, "studio");
                next(self, 2);
            }
            0 | 2
                if (phase == 2 || (self.tab != 1 && self.tab != 3))
                    && (phase == 2 || after(380)) =>
            {
                if self.tab == 4 {
                    self.log_switch(ctx, "live");
                }
                if count == target {
                    self.go(1);
                    next(self, 3);
                } else {
                    self.go((self.tab + 1) % 5);
                    self.reel.as_mut().unwrap().switches.as_mut().unwrap().count += 1;
                    next(self, 0);
                }
            }
            3 if after(600) => {
                if let (Some(lib), Some(path)) = (&mut self.shelf, clip) {
                    lib.open(path);
                    if let Some(movie) = &mut lib.player {
                        movie.silence();
                    }
                }
                next(self, 4);
            }
            // Minimise without taking focus from another window.
            4 if after(900) => {
                self.log_switch(ctx, "playing");
                unsafe { ShowWindow(hwnd, SW_SHOWMINNOACTIVE) };
                next(self, 5);
            }
            5 if after(700) => {
                self.log_switch(ctx, "minimising");
                next(self, 6);
            }
            6 if after(1000) => {
                self.log_switch(ctx, "minimised");
                unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
                next(self, 7);
            }
            7 if after(1200) => {
                self.log_switch(ctx, "restored");
                let s = self.reel.as_mut().unwrap().switches.as_mut().unwrap();
                s.sleeps += 1;
                if sleeps + 1 < SLEEPS {
                    next(self, 3);
                } else {
                    let rows = std::mem::take(&mut s.rows);
                    let head = "phase,switches,private_mib,handles,texture_mib,thumbnails,clip,frame,draws\n";
                    std::fs::write(
                        self.review.as_ref().unwrap().join("switches.csv"),
                        head.to_owned() + &rows,
                    )
                    .expect("write switch report");
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                    self.quit = true;
                }
            }
            _ => {}
        }
        ctx.request_repaint_after(Duration::from_millis(15));
    }
}
