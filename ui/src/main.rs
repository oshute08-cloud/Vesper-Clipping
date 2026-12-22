#![windows_subsystem = "windows"]
mod density;
mod glass;
#[cfg(test)]
mod hover_tests;
#[cfg(test)]
mod keyboard_tests;
mod mark;
mod motion;
#[cfg(test)]
mod session_tests;
#[cfg(test)]
mod tests;
#[cfg(windows)]
mod tray;
use eframe::egui::*;
use glass::{Surface, surface};
use std::time::{Duration, Instant};
use vesper_core::demo::{Demo, Draft, Output, Scene, Source};

const WHITE: Color32 = Color32::from_gray(242);
const MUTED: Color32 = Color32::from_gray(181);
const LINE: Color32 = Color32::from_gray(60);
const TABS: [&str; 5] = ["Home", "Library", "Capture", "Studio", "Live"];
const TRACKS: [&str; 3] = ["Game", "Mic", "Discord"];
const RATES: [u16; 5] = [30, 60, 120, 144, 240];

// egui 0.31 transforms painting and hit testing, but leaves AccessKit nodes in
// design coordinates. Mirror the active layer, including page motion, once
// per subtree. The root already handles the monitor's pixels per point.
fn accessible_layer(ctx: &Context, layer: LayerId, name: &str, draw: impl FnOnce()) {
    let id = layer.id.with(name);
    let t = ctx.layer_transform_to_global(layer).unwrap_or_default();
    ctx.accesskit_node_builder(id, |node| {
        node.set_role(accesskit::Role::GenericContainer);
        node.set_transform(accesskit::Affine::new([
            t.scaling.into(),
            0.,
            0.,
            t.scaling.into(),
            t.translation.x.into(),
            t.translation.y.into(),
        ]));
    });
    ctx.with_accessibility_parent(id, draw);
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), vec2(w, h))
}
fn text(ui: &Ui, x: f32, y: f32, s: impl ToString, n: f32, c: Color32) {
    ui.painter().text(
        pos2(x, y),
        Align2::LEFT_CENTER,
        s.to_string(),
        FontId::proportional(n),
        c,
    );
}
fn right(ui: &Ui, x: f32, y: f32, s: impl ToString, n: f32, c: Color32) {
    ui.painter().text(
        pos2(x, y),
        Align2::RIGHT_CENTER,
        s.to_string(),
        FontId::proportional(n),
        c,
    );
}
fn panel(ui: &Ui, r: Rect) {
    surface(ui, r, 20, Surface::Panel);
}
fn media_slot(ui: &Ui, r: Rect) {
    surface(ui, r, 18, Surface::Well);
}
fn interaction(ui: &Ui, r: Rect, label: &str) -> Response {
    let id = ui.id().with((r.min.x as i32, r.min.y as i32));
    let response = ui
        .interact(r, id, Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), label));
    response
}
fn tween(ui: &Ui, id: Id, on: bool) -> f32 {
    let duration = ui.style().animation_time;
    if duration == 0. {
        return u8::from(on) as f32;
    }
    ui.ctx()
        .animate_bool_with_time_and_easing(id, on, duration, emath::easing::quadratic_in_out)
}
fn button(ui: &mut Ui, r: Rect, s: impl Into<String>, lit: bool) -> bool {
    draw_button(ui, r, s.into(), lit, false)
}
fn draw_button(ui: &mut Ui, r: Rect, label: String, lit: bool, primary: bool) -> bool {
    let response = interaction(ui, r, &label);
    let active = tween(ui, response.id.with("on"), lit);
    let hover = tween(ui, response.id.with("hover"), response.hovered());
    let pressed = tween(
        ui,
        response.id.with("down"),
        response.is_pointer_button_down_on(),
    );
    let r = r.shrink(1.4 * pressed);
    let radius = (r.height() * 0.41) as u8;
    surface(
        ui,
        r,
        radius,
        if primary {
            Surface::Pearl
        } else {
            Surface::Control(active)
        },
    );
    let p = ui.painter();
    p.rect_filled(
        r,
        radius,
        Color32::from_white_alpha((hover * if primary { 80. } else { 16. }) as u8),
    );
    p.rect_filled(r, radius, Color32::from_black_alpha((pressed * 28.) as u8));
    if response.has_focus() {
        p.rect_stroke(
            r.expand(2.),
            radius + 2,
            Stroke::new(1.5_f32, WHITE),
            StrokeKind::Outside,
        );
    }
    if primary {
        let ink = Color32::from_gray(22);
        let key = Rect::from_center_size(r.right_center() - vec2(42., 0.), vec2(44., 29.));
        p.rect(
            key,
            8,
            Color32::from_black_alpha(12),
            Stroke::new(1_f32, Color32::from_black_alpha(49)),
            StrokeKind::Inside,
        );
        p.text(
            key.center(),
            Align2::CENTER_CENTER,
            "F8",
            FontId::proportional(16.),
            ink,
        );
        let center = r.left_center() + vec2(32., 0.);
        p.circle_stroke(center, 9., Stroke::new(1.7_f32, ink));
        p.line(
            vec![center - vec2(0., 5.), center, center + vec2(4., 2.)],
            Stroke::new(1.6_f32, ink),
        );
        p.text(
            r.left_center() + vec2(55., 0.),
            Align2::LEFT_CENTER,
            label,
            FontId::proportional(19.),
            ink,
        );
    } else {
        p.text(
            r.center(),
            Align2::CENTER_CENTER,
            label,
            FontId::proportional(18.),
            WHITE,
        );
    }
    response.clicked()
}
fn row(ui: &mut Ui, x: f32, y: f32, label: &str, value: impl Into<String>) -> bool {
    text(ui, x, y + 19., label, 18., MUTED);
    button(ui, rect(x + 153., y, 250., 38.), value, false)
}
fn camera(ui: &Ui, r: Rect, s: Scene, connected: bool) -> Rect {
    let cam = Rect::from_min_size(
        r.min + vec2(r.width() * s.x, r.height() * s.y),
        r.size() * s.size,
    );
    if s.camera {
        ui.painter().rect(
            cam,
            9,
            Color32::from_gray(28),
            Stroke::new(2_f32, WHITE),
            StrokeKind::Inside,
        );
        ui.painter().text(
            cam.center(),
            Align2::CENTER_CENTER,
            if connected { "Camera" } else { "Missing" },
            FontId::proportional(16.),
            WHITE,
        );
    }
    cam
}
fn clock(seconds: f32) -> String {
    format!("{:02}:{:02}", seconds as i32 / 60, seconds as i32 % 60)
}
// Only the model and navigation cross the inherited pipes. The new view
// recreates GPU resources and starts with preview playback paused.
#[derive(serde::Serialize, serde::Deserialize)]
struct App {
    demo: Demo,
    #[serde(skip)]
    motion: motion::Motion,
    #[serde(skip)]
    density: density::Density,
    tab: usize,
    selected: usize,
    draft: Option<Draft>,
    settings: bool,
    #[serde(skip, default = "Instant::now")]
    start: Instant,
    notice: String,
    favorite_only: bool,
    query: String,
    live_tracks: [bool; 3],
    fps: usize,
    recording: bool,
    #[serde(skip)]
    playing: bool,
    #[serde(skip, default = "Instant::now")]
    last: Instant,
    collapsed: bool,
    page: usize,
    #[serde(skip)]
    review: Option<std::path::PathBuf>,
    #[serde(skip)]
    step: usize,
    #[serde(skip)]
    pending: bool,
    #[serde(skip)]
    quit: bool,
    #[serde(skip)]
    confirm_stop: bool,
    #[cfg(windows)]
    #[serde(skip)]
    draws: Option<usize>,
}
impl App {
    fn new(ctx: &Context) -> Self {
        let mut fonts = FontDefinitions::default();
        if let Ok(bytes) = std::fs::read("C:/Windows/Fonts/segoeui.ttf") {
            fonts
                .font_data
                .insert("Segoe".into(), FontData::from_owned(bytes).into());
            fonts
                .families
                .get_mut(&FontFamily::Proportional)
                .unwrap()
                .insert(0, "Segoe".into());
        }
        ctx.set_fonts(fonts);
        ctx.set_visuals(Visuals::dark());
        ctx.style_mut(|s| s.animation_time = if motion::enabled() { 0.105 } else { 0. });
        let mut demo = Demo::default();
        demo.target(Source::Siege, true, Duration::ZERO);
        let review = std::env::var_os("VESPER_REVIEW_DIR").map(std::path::PathBuf::from);
        if review.is_some() && std::env::var_os("VESPER_REVIEW_FULLSCREEN").is_none() {
            // Exercise rasterisation at different pixel densities without
            // touching Windows display settings or the interactive demo.
            let scale = match std::env::var("VESPER_REVIEW_SCALE").as_deref() {
                Ok("125") => 1.25,
                Ok("150") => 1.5,
                _ => 1.,
            };
            ctx.set_zoom_factor(scale / ctx.native_pixels_per_point().unwrap_or(1.));
            ctx.style_mut(|s| s.animation_time = 0.);
        }
        Self {
            demo,
            motion: motion::Motion::default(),
            density: density::Density::default(),
            tab: 0,
            selected: 0,
            draft: None,
            settings: false,
            start: Instant::now(),
            notice: String::new(),
            favorite_only: false,
            query: String::new(),
            live_tracks: [true; 3],
            fps: 2,
            recording: false,
            playing: false,
            last: Instant::now(),
            collapsed: false,
            page: 0,
            review,
            step: 0,
            pending: false,
            quit: false,
            confirm_stop: false,
            #[cfg(windows)]
            draws: None,
        }
    }
    #[cfg(any(windows, test))]
    fn restore(self, data: &[u8], elapsed: Duration) -> serde_json::Result<Self> {
        let mut view = if data.is_empty() {
            self
        } else {
            serde_json::from_slice(data)?
        };
        view.start = Instant::now() - elapsed;
        Ok(view)
    }
    fn go(&mut self, tab: usize) {
        self.tab = tab;
        self.playing = false;
        self.settings = false;
        self.draft = None;
        self.notice.clear();
    }
    fn save(&mut self) {
        self.notice = match self.demo.save(self.start.elapsed()) {
            Ok(id) => {
                self.selected = 0;
                self.page = 0;
                self.favorite_only = false;
                self.query.clear();
                self.playing = false;
                format!("Demo clip #{id:02} saved to Library")
            }
            Err(e) => e.into(),
        };
    }
    fn source(&mut self) {
        let next = match self.demo.source {
            Source::Siege => Source::Lost,
            Source::Lost => Source::Waiting,
            Source::Waiting => Source::Siege,
        };
        self.demo
            .target(next, self.demo.enabled, self.start.elapsed());
        self.notice.clear();
    }
    fn name(&self) -> &'static str {
        match self.demo.source {
            Source::Siege => "Rainbow Six Siege",
            Source::Lost => "Source lost",
            Source::Waiting => "Select Siege",
        }
    }
    fn toggle(&mut self) {
        self.demo
            .target(self.demo.source, !self.demo.enabled, self.start.elapsed());
        self.notice.clear();
    }
    fn memory(&self) -> String {
        format!("{:.2} MB", self.demo.profile.payload_bytes() as f64 / 1e6)
    }
    fn change_length(&mut self) {
        self.demo.profile.seconds = match self.demo.profile.seconds {
            15 => 30,
            30 => 60,
            60 => 120,
            _ => 15,
        };
    }
    fn header(&mut self, ui: &mut Ui, now: f64) {
        let p = ui.painter();
        for pts in mark::FACETS {
            p.add(Shape::convex_polygon(
                pts.map(|(x, y)| pos2(x + 25., y + 6.)).to_vec(),
                WHITE,
                Stroke::NONE,
            ));
        }
        text(ui, 98., 38., "Vesper", 24., WHITE);
        text(ui, 187., 41., "DEMO", 13., MUTED);
        surface(ui, rect(374., 12., 652., 56.), 28, Surface::Well);
        let tab_rect = |i: f32| rect(382. + 129. * i, 18., 120., 44.);
        let indicator = if self.review.is_some()
            || ui.style().animation_time == 0.
            || !self.motion.initialized()
        {
            self.tab as f32
        } else {
            self.motion.indicator(now)
        };
        let alpha = tween(ui, ui.id().with("selection"), !self.settings);
        if alpha > 0. {
            ui.scope(|ui| {
                ui.set_opacity(alpha);
                surface(ui, tab_rect(indicator), 22, Surface::Lens);
            });
        }
        for (i, label) in TABS.iter().enumerate() {
            let r = tab_rect(i as f32);
            let res = interaction(ui, r, label);
            let hover = tween(ui, res.id.with("hover"), res.hovered());
            let selected = (1. - (indicator - i as f32).abs()).max(0.) * alpha;
            let border = if res.has_focus() {
                Stroke::new(1.5_f32, WHITE)
            } else {
                Stroke::new(
                    1_f32,
                    Color32::from_white_alpha((48. * hover * (1. - selected)) as u8),
                )
            };
            ui.painter().rect(
                r,
                22,
                Color32::from_white_alpha((16. * hover) as u8),
                border,
                StrokeKind::Inside,
            );
            ui.painter().text(
                r.center(),
                Align2::CENTER_CENTER,
                *label,
                FontId::proportional(18.),
                Color32::from_gray((185. + 62. * hover.max(selected)) as u8),
            );
            if res.clicked() {
                self.go(i);
            }
        }
        if button(ui, rect(1250., 19., 123., 42.), "Settings", self.settings) {
            self.settings = !self.settings;
            self.playing = false;
        }
    }
    fn footer(&mut self, ui: &mut Ui) {
        let seconds = self.demo.available(self.start.elapsed()).as_secs();
        let state = if !self.demo.enabled {
            "Replay off"
        } else if self.demo.source != Source::Siege {
            self.name()
        } else if seconds < u64::from(self.demo.profile.seconds) {
            "Warming up"
        } else {
            "Replay ready"
        };
        ui.painter().line_segment(
            [pos2(24., 802.), pos2(1376., 802.)],
            Stroke::new(1_f32, LINE),
        );
        text(
            ui,
            30.,
            833.,
            format!(
                "{state}    /    1080p    /    {} fps    /    {seconds} s    /    RAM",
                RATES[self.fps]
            ),
            17.,
            WHITE,
        );
        text(
            ui,
            530.,
            833.,
            if self.notice.is_empty() {
                concat!("Vesper v", env!("CARGO_PKG_VERSION"), "    ·    Demo only")
            } else {
                &self.notice
            },
            17.,
            MUTED,
        );
        if button(
            ui,
            rect(1160., 812., 210., 40.),
            "F8     Save demo clip",
            false,
        ) {
            self.save()
        }
    }
    fn home(&mut self, ui: &mut Ui) {
        let r = rect(24., 86., 872., 460.);
        media_slot(ui, r);
        if let Some(latest) = self.demo.clips.first() {
            camera(ui, r, latest.scene, true);
            ui.painter().rect_filled(
                rect(45., 106., 123., 39.),
                19,
                Color32::from_black_alpha(175),
            );
            text(ui, 66., 125., "Latest clip", 18., WHITE);
            text(ui, 55., 474., &latest.title, 30., WHITE);
            text(
                ui,
                55.,
                511.,
                format!("Rainbow Six Siege    ·    {}", clock(latest.seconds)),
                18.,
                MUTED,
            );
            if button(ui, rect(670., 475., 198., 46.), "Open in Studio   ↗", false) {
                self.selected = 0;
                self.go(3)
            }
            if button(ui, rect(425., 279., 70., 64.), "▶", false) {
                self.selected = 0;
                self.go(3);
                self.playing = true
            }
        }
        panel(ui, rect(916., 86., 460., 460.));
        text(ui, 944., 128., "Instant replay", 28., WHITE);
        if button(
            ui,
            rect(1260., 108., 86., 40.),
            if self.demo.enabled { "On" } else { "Off" },
            self.demo.enabled,
        ) {
            self.toggle()
        }
        if row(ui, 944., 171., "Game", self.name()) {
            self.source()
        }
        if row(
            ui,
            944.,
            225.,
            "Quality",
            format!("1080p    ·    {} fps", RATES[self.fps]),
        ) {
            self.go(2)
        }
        if row(
            ui,
            944.,
            279.,
            "Buffer",
            format!("{} s    ·    {}", self.demo.profile.seconds, self.memory()),
        ) {
            self.change_length()
        }
        if row(
            ui,
            944.,
            333.,
            "Audio",
            format!("{} tracks", self.demo.tracks.iter().filter(|x| **x).count()),
        ) {
            self.go(2)
        }
        if draw_button(
            ui,
            rect(944., 396., 404., 57.),
            format!(
                "Save last {:.1} s",
                self.demo.available(self.start.elapsed()).as_secs_f32()
            ),
            true,
            true,
        ) {
            self.save()
        }
        if button(
            ui,
            rect(944., 472., 192., 49.),
            if self.recording {
                "Stop demo"
            } else {
                "Record"
            },
            self.recording,
        ) {
            self.recording = !self.recording;
            self.notice = if self.recording {
                "Recording simulated"
            } else {
                "Demo stopped"
            }
            .into()
        }
        if button(ui, rect(1150., 472., 198., 49.), "Set up stream", false) {
            self.go(4)
        }
        text(ui, 28., 586., "Recent clips", 27., WHITE);
        if button(ui, rect(1186., 566., 188., 42.), "View library   →", false) {
            self.go(1)
        }
        for i in 1..5 {
            self.tile(ui, i, rect(24. + (i - 1) as f32 * 342., 626., 326., 125.));
        }
    }
    fn tile(&mut self, ui: &mut Ui, i: usize, r: Rect) {
        media_slot(ui, r);
        let Some(c) = self.demo.clips.get(i) else {
            return;
        };
        let response = interaction(ui, r, &c.title);
        let glow = tween(
            ui,
            response.id.with("tile"),
            response.hovered() || response.has_focus(),
        );
        ui.painter().rect_stroke(
            r,
            16,
            Stroke::new(1.5_f32, WHITE.gamma_multiply(glow)),
            StrokeKind::Inside,
        );
        text(ui, r.left() + 4., r.bottom() + 21., &c.title, 19., WHITE);
        right(
            ui,
            r.right() - 5.,
            r.bottom() + 21.,
            format!("{:.1} s", c.seconds),
            17.,
            MUTED,
        );
        if response.clicked() {
            self.selected = i;
            self.go(3)
        }
    }
    fn library(&mut self, ui: &mut Ui) {
        text(ui, 26., 116., "Library", 31., WHITE);
        if ui
            .put(
                rect(215., 98., 340., 41.),
                TextEdit::singleline(&mut self.query)
                    .hint_text("Find clip by title")
                    .font(FontId::proportional(18.)),
            )
            .changed()
        {
            self.page = 0;
        }
        if button(
            ui,
            rect(580., 96., 185., 43.),
            "Favourites",
            self.favorite_only,
        ) {
            self.favorite_only = !self.favorite_only;
            self.page = 0;
        }
        let ids: Vec<_> = self
            .demo
            .clips
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                (!self.favorite_only || c.favorite)
                    && c.title.to_lowercase().contains(&self.query.to_lowercase())
            })
            .map(|(i, _)| i)
            .collect();
        if ids.is_empty() && (self.favorite_only || !self.query.is_empty()) {
            text(
                ui,
                30.,
                224.,
                "No clips match. Clear filters or press F8.",
                22.,
                MUTED,
            );
        }
        if self.page > 0 && button(ui, rect(1080., 97., 130., 42.), "Previous", false) {
            self.page -= 1;
        }
        if (self.page + 1) * 6 < ids.len() && button(ui, rect(1220., 97., 150., 42.), "Next", false)
        {
            self.page += 1;
        }
        for j in 0..6 {
            let slot = rect(
                25. + (j % 3) as f32 * 456.,
                171. + (j / 3) as f32 * 308.,
                438.,
                242.,
            );
            if let Some(&i) = ids.get(self.page * 6 + j) {
                self.tile(ui, i, slot);
            } else if !self.favorite_only && self.query.is_empty() {
                media_slot(ui, slot);
            }
        }
    }
    fn preview(&mut self, ui: &mut Ui, output: Output) {
        panel(ui, rect(24., 86., 872., 495.));
        text(ui, 50., 123., format!("{output:?} preview"), 25., WHITE);
        if button(ui, rect(632., 102., 239., 42.), self.name(), false) {
            self.source()
        }
        let r = rect(38., 157., 844., 409.);
        media_slot(ui, r);
        if self.demo.source == Source::Siege {
            camera(ui, r, self.demo.scene(output), self.demo.camera_connected);
        } else {
            text(
                ui,
                305.,
                320.,
                "Waiting for game · desktop excluded",
                21.,
                MUTED,
            );
        }
        if button(ui, rect(668., 495., 189., 48.), "Edit overlays   ↗", false)
            || ui
                .interact(
                    rect(50., 166., 800., 310.),
                    ui.id().with("preview"),
                    Sense::click(),
                )
                .clicked()
        {
            self.draft = Some(self.demo.edit(output));
        }
        panel(ui, rect(24., 599., 872., 181.));
        text(
            ui,
            48.,
            631.,
            if output == Output::Capture {
                "Audio tracks"
            } else {
                "Live mix · demo"
            },
            23.,
            WHITE,
        );
        for (i, name) in TRACKS.iter().enumerate() {
            let x = 48. + i as f32 * 279.;
            let on = if output == Output::Capture {
                &mut self.demo.tracks[i]
            } else {
                &mut self.live_tracks[i]
            };
            if button(
                ui,
                rect(x, 665., 250., 45.),
                format!("{name}   ·   {}", if *on { "On" } else { "Muted" }),
                *on,
            ) {
                *on = !*on;
            }
            for k in 0..25 {
                ui.painter().rect_filled(
                    rect(x + 10. * k as f32, 731., 6., 15.),
                    2,
                    if *on && k < [18, 8, 13][i] {
                        MUTED
                    } else {
                        LINE
                    },
                );
            }
        }
    }
    fn capture(&mut self, ui: &mut Ui) {
        if !self.collapsed {
            self.preview(ui, Output::Capture);
        } else {
            panel(ui, rect(24., 86., 872., 694.));
            text(ui, 54., 137., "Capture details", 28., WHITE);
            for (k, s) in [
                "H.264 NVENC   /   P3   /   CBR",
                "1 second GOP   /   No B frames or lookahead",
                "SDR   /   Rec. 709   /   16:9",
                "MP4   /   48 kHz AAC   /   Game, Mic, Discord",
                "RAM payload estimate excludes keyframe and writer reserves.",
                "Demo only. No files are written.",
            ]
            .iter()
            .enumerate()
            {
                text(ui, 54., 219. + k as f32 * 70., *s, 21., MUTED);
            }
        }
        panel(ui, rect(916., 86., 460., 307.));
        text(ui, 944., 123., "Recording", 25., WHITE);
        if button(
            ui,
            rect(1165., 104., 181., 39.),
            if self.collapsed {
                "Show preview"
            } else {
                "More settings"
            },
            false,
        ) {
            self.collapsed = !self.collapsed
        }
        for (i, (label, value)) in [
            ("Resolution", "1920 × 1080"),
            ("Encoder", "NVENC H.264"),
            ("Format", "MP4"),
        ]
        .iter()
        .enumerate()
        {
            let y = [172., 218., 356.][i];
            text(ui, 944., y, *label, 18., MUTED);
            right(ui, 1345., y, *value, 18., WHITE);
        }
        if row(
            ui,
            944.,
            244.,
            "Frame rate",
            format!("{} fps     ›", RATES[self.fps]),
        ) {
            self.fps = (self.fps + 1) % RATES.len()
        }
        if row(
            ui,
            944.,
            291.,
            "Bitrate",
            format!("{} Mbps     ›", self.demo.profile.video_kbps / 1000),
        ) {
            self.demo.profile.video_kbps = match self.demo.profile.video_kbps {
                25000 => 40000,
                40000 => 60000,
                _ => 25000,
            };
        }
        panel(ui, rect(916., 410., 460., 218.));
        text(ui, 944., 447., "Instant replay", 25., WHITE);
        if button(
            ui,
            rect(1260., 428., 86., 40.),
            if self.demo.enabled { "On" } else { "Off" },
            self.demo.enabled,
        ) {
            self.toggle()
        }
        if row(
            ui,
            944.,
            482.,
            "Length",
            format!("{} seconds     ›", self.demo.profile.seconds),
        ) {
            self.change_length()
        }
        text(ui, 944., 554., "RAM payload", 18., MUTED);
        right(ui, 1345., 554., self.memory(), 20., WHITE);
        text(
            ui,
            944.,
            594.,
            if self.demo.profile.payload_bytes() > 512_000_000 {
                "Exceeds proposed 512 MB cap"
            } else {
                "F8     Save available history"
            },
            18.,
            MUTED,
        );
        panel(ui, rect(916., 646., 460., 134.));
        text(ui, 944., 683., "Storage", 24., WHITE);
        if row(
            ui,
            944.,
            718.,
            "Videos / Vesper",
            if self.demo.low_space {
                "Low space"
            } else {
                "Demo destination"
            },
        ) {
            self.settings = true
        }
    }
    fn live(&mut self, ui: &mut Ui) {
        self.preview(ui, Output::Live);
        panel(ui, rect(916., 86., 460., 694.));
        text(ui, 945., 130., "Live setup", 28., WHITE);
        for (i, (a, b)) in [
            ("Status", "Offline"),
            ("Destination", "Disconnected"),
            ("Output", "1080p  ·  60 fps"),
            ("Bitrate", "6 Mbps"),
            ("Privacy", "Local demo"),
        ]
        .into_iter()
        .enumerate()
        {
            let y = 210. + i as f32 * 65.;
            text(ui, 945., y, a, 19., MUTED);
            right(ui, 1344., y, b, 19., WHITE);
        }
        text(
            ui,
            945.,
            587.,
            "No account or network connection.",
            19.,
            MUTED,
        );
        if button(ui, rect(945., 674., 400., 55.), "Test scene locally", true) {
            self.notice = if self.demo.source != Source::Siege {
                "Source missing"
            } else if self.demo.scene(Output::Live).camera && !self.demo.camera_connected {
                "Camera disconnected"
            } else {
                "Demo scene ready · offline"
            }
            .into();
        }
    }
    fn studio(&mut self, ui: &mut Ui) {
        let i = self.selected;
        let r = rect(24., 86., 872., 489.);
        media_slot(ui, r);
        panel(ui, rect(24., 594., 872., 186.));
        panel(ui, rect(916., 86., 460., 694.));
        text(ui, 944., 130., "Studio", 28., WHITE);
        let Some(c) = self.demo.clips.get_mut(i) else {
            text(
                ui,
                944.,
                199.,
                "Save a clip with F8 to start editing.",
                19.,
                MUTED,
            );
            if button(ui, rect(944., 235., 403., 48.), "Open Library", false) {
                self.go(1)
            }
            return;
        };
        camera(ui, r, c.scene, true);
        text(ui, 50., 634., &c.title, 25., WHITE);
        right(
            ui,
            865.,
            634.,
            format!("{:.2}  /  {:.2} s", c.cursor, c.seconds),
            18.,
            MUTED,
        );
        if button(
            ui,
            rect(52., 685., 127., 48.),
            if self.playing { "Pause" } else { "Play" },
            false,
        ) {
            if c.cursor >= c.seconds {
                c.cursor = 0.;
            }
            self.playing = !self.playing;
        }
        ui.spacing_mut().slider_width = 646.;
        ui.put(
            rect(203., 681., 650., 52.),
            Slider::new(&mut c.cursor, 0.0..=c.seconds).show_value(false),
        );
        if button(
            ui,
            rect(1160., 110., 188., 43.),
            if c.favorite {
                "Favourited"
            } else {
                "Favourite"
            },
            c.favorite,
        ) {
            c.favorite = !c.favorite;
        }
        text(ui, 944., 199., "Audio mix", 22., WHITE);
        for (j, name) in TRACKS.iter().enumerate() {
            if row(
                ui,
                944.,
                236. + j as f32 * 57.,
                name,
                if c.tracks[j] { "On" } else { "Muted" },
            ) {
                c.tracks[j] = !c.tracks[j];
            }
        }
        text(ui, 944., 452., "Sample export", 22., WHITE);
        text(
            ui,
            944.,
            496.,
            "From playhead · limited to clip length",
            18.,
            MUTED,
        );
        if button(ui, rect(944., 543., 403., 53.), "Queue 3 s sample", true)
            && let Some(s) = self.demo.queue(i)
        {
            self.notice = format!("{s:.2} s sample queued · demo only");
        }
        text(
            ui,
            944.,
            648.,
            format!("{} queued", self.demo.jobs.len()),
            20.,
            WHITE,
        );
        if !self.demo.jobs.is_empty()
            && button(ui, rect(944., 693., 403., 47.), "Cancel last sample", false)
        {
            self.demo.jobs.pop();
            self.notice = "Sample cancelled".into();
        }
    }
    fn preferences(&mut self, ui: &mut Ui) {
        panel(ui, rect(24., 86., 1352., 694.));
        text(ui, 62., 141., "Demo settings", 29., WHITE);
        text(
            ui,
            62.,
            186.,
            "Simulate a failure or change the in-memory session. No devices or files are opened.",
            20.,
            MUTED,
        );
        if row(
            ui,
            63.,
            244.,
            "Camera",
            if self.demo.camera_connected {
                "Connected"
            } else {
                "Disconnected"
            },
        ) {
            self.demo.camera_connected = !self.demo.camera_connected;
        }
        if row(
            ui,
            63.,
            302.,
            "Storage",
            if self.demo.low_space {
                "Low space"
            } else {
                "Available"
            },
        ) {
            self.demo.low_space = !self.demo.low_space;
        }
        if row(ui, 63., 360., "Source", self.name()) {
            self.source()
        }
        if row(
            ui,
            63.,
            418.,
            "Replay",
            if self.demo.enabled { "On" } else { "Off" },
        ) {
            self.toggle()
        }
        for (j, s) in [
            "Ctrl + 1–5     Change tab",
            "F8                   Save demo clip",
            "Esc                 Discard draft or close settings",
            "Tab                 Move keyboard focus",
            "Space             Activate focused button",
            "F11                 Toggle fullscreen",
        ]
        .iter()
        .enumerate()
        {
            text(ui, 680., 265. + j as f32 * 58., *s, 19., MUTED);
        }
        text(
            ui,
            63.,
            592.,
            "Close to tray keeps your demo session. Quitting clears all demo clips and edits.",
            19.,
            MUTED,
        );
        if button(ui, rect(63., 679., 220., 49.), "Return", true) {
            self.settings = false;
        }
        if button(
            ui,
            rect(1080., 679., 248., 49.),
            if self.recording {
                "Stop demo and quit"
            } else {
                "Quit demo"
            },
            false,
        ) {
            if self.recording {
                self.confirm_stop = true;
            } else {
                self.quit_demo(ui.ctx());
            }
        }
    }
    fn quit_demo(&mut self, ctx: &Context) {
        self.recording = false;
        self.confirm_stop = false;
        self.quit = true;
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }
    fn stop_dialog(&mut self, ctx: &Context) {
        let frame = Frame::popup(&ctx.style())
            .corner_radius(18)
            .inner_margin(24)
            .fill(Color32::from_gray(25));
        let dialog = Modal::new(Id::new("confirm-stop"))
            .frame(frame)
            .backdrop_color(Color32::from_black_alpha(160))
            .show(ctx, |ui| {
                ui.set_width(385.);
                ui.label(RichText::new("Stop recording and quit?").size(23.).color(WHITE));
                ui.add_space(10.);
                let warning = "Quitting stops the simulated recording and clears all demo clips, edits and queued samples.";
                ui.label(RichText::new(warning).size(16.).color(MUTED));
                ui.add_space(22.);
                ui.horizontal(|ui| {
                    let keep = Button::new(RichText::new("Keep open").size(17.)).corner_radius(14);
                    let cancel = ui.add_sized([175.,42.], keep);
                    if ui.memory(|m| m.focused().is_none()) {
                        cancel.request_focus();
                    }
                    if cancel.clicked() {
                        self.confirm_stop = false;
                    }
                    let stop = Button::new(RichText::new("Stop and quit").size(17.))
                        .fill(Color32::from_gray(64)).corner_radius(14);
                    if ui.add_sized([198.,42.], stop).clicked() {
                        self.quit_demo(ctx);
                    }
                });
            });
        if dialog.should_close() {
            self.confirm_stop = false;
        }
    }
    fn editor(&mut self, ui: &mut Ui, mut d: Draft) {
        text(
            ui,
            32.,
            43.,
            format!("{:?}   /   Overlay editor", d.output),
            26.,
            WHITE,
        );
        if button(ui, rect(1032., 20., 148., 46.), "Cancel", false) {
            self.draft = None;
            self.notice.clear();
            return;
        }
        if button(ui, rect(1195., 20., 175., 46.), "Apply", true) {
            match self.demo.apply(d) {
                Ok(()) => {
                    self.draft = None;
                    self.notice = "Demo layout applied".into();
                    return;
                }
                Err(e) => self.notice = e.into(),
            }
        }
        let r = rect(25., 89., 1024., 576.);
        media_slot(ui, r);
        ui.painter().rect_stroke(
            r.shrink(27.),
            3,
            Stroke::new(1_f32, Color32::from_white_alpha(110)),
            StrokeKind::Inside,
        );
        let cam = camera(ui, r, d.scene, self.demo.camera_connected);
        panel(ui, rect(1070., 89., 305., 576.));
        text(ui, 1094., 135., "Layers", 25., WHITE);
        text(ui, 1094., 193., "Game   ·   Locked", 18., MUTED);
        let s = &mut d.scene;
        if button(
            ui,
            rect(1094., 238., 256., 45.),
            if s.camera { "Camera on" } else { "Add camera" },
            s.camera,
        ) {
            s.camera = !s.camera;
        }
        if s.camera {
            let res = ui.interact(cam, ui.id().with("drag"), Sense::drag());
            if res.dragged() {
                s.x += res.drag_delta().x / r.width();
                s.y += res.drag_delta().y / r.height();
            }
            let dir = ui.input(|i| {
                vec2(
                    i.key_down(Key::ArrowRight) as i32 as f32
                        - i.key_down(Key::ArrowLeft) as i32 as f32,
                    i.key_down(Key::ArrowDown) as i32 as f32
                        - i.key_down(Key::ArrowUp) as i32 as f32,
                )
            });
            s.x += dir.x * 0.005;
            s.y += dir.y * 0.005;
            text(ui, 1094., 337., "Size", 18., MUTED);
            ui.spacing_mut().slider_width = 244.;
            ui.put(
                rect(1094., 359., 247., 40.),
                Slider::new(&mut s.size, 0.12..=0.45).show_value(false),
            );
            s.x = s.x.clamp(0., 1. - s.size);
            s.y = s.y.clamp(0., 1. - s.size);
            text(
                ui,
                1094.,
                449.,
                format!("X  {:.0}%      Y  {:.0}%", s.x * 100., s.y * 100.),
                18.,
                WHITE,
            );
            if !self.demo.camera_connected {
                text(
                    ui,
                    1094.,
                    506.,
                    "Camera disconnected",
                    18.,
                    Color32::LIGHT_RED,
                );
            }
        }
        text(
            ui,
            32.,
            718.,
            "Drag the camera or use arrow keys. Escape discards changes.",
            20.,
            MUTED,
        );
        text(ui, 32., 771., &self.notice, 20., WHITE);
        text(ui, 32., 824., "DEMO    /    Private draft", 18., MUTED);
        self.draft = Some(d);
    }
    fn screenshots(&mut self, ctx: &Context) {
        let Some(dir) = self.review.clone() else {
            return;
        };
        let names = [
            "Home",
            "Library",
            "Capture",
            "Studio",
            "Live",
            "Capture-draft",
            "Live-draft",
            "Settings",
        ];
        if self.pending {
            let shot = ctx.input(|i| {
                i.events.iter().find_map(|e| {
                    if let Event::Screenshot { image, .. } = e {
                        Some(image.clone())
                    } else {
                        None
                    }
                })
            });
            if let Some(img) = shot {
                if self.step == 0 {
                    std::fs::write(
                        dir.join("pixels-per-point.txt"),
                        ctx.pixels_per_point().to_string(),
                    )
                    .expect("write review scale");
                }
                let bytes: Vec<_> = img.pixels.iter().flat_map(|p| p.to_array()).collect();
                image::save_buffer(
                    dir.join(format!("{}.png", names[self.step])),
                    &bytes,
                    img.width() as u32,
                    img.height() as u32,
                    image::ColorType::Rgba8,
                )
                .unwrap();
                self.step += 1;
                self.pending = false;
                if self.step == names.len() {
                    self.quit = true;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                    return;
                }
                self.go(self.step.min(4));
                match self.step {
                    5 | 6 => {
                        let mut d = self.demo.edit(if self.step == 5 {
                            Output::Capture
                        } else {
                            Output::Live
                        });
                        d.scene.camera = self.step == 6;
                        self.draft = Some(d);
                    }
                    7 => self.settings = true,
                    _ => {}
                }
            }
        } else {
            ctx.send_viewport_cmd(ViewportCommand::Screenshot(Default::default()));
            self.pending = true;
        }
        ctx.request_repaint();
    }
}
impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        if self.quit || ctx.input(|i| i.viewport().minimized.unwrap_or(false)) {
            self.last = Instant::now();
            return;
        }
        #[cfg(windows)]
        if let Some(count) = &mut self.draws {
            *count += 1;
            tray::report_draws(_frame, *count);
        }
        let full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        if self.review.is_none()
            && !self.confirm_stop
            && ctx.input(|i| {
                i.events.iter().any(|e| {
                    matches!(
                        e,
                        Event::Key {
                            key: Key::F11,
                            pressed: true,
                            repeat: false,
                            ..
                        }
                    )
                })
            })
        {
            ctx.send_viewport_cmd(ViewportCommand::Fullscreen(!full));
        }
        if self.review.is_none() || std::env::var_os("VESPER_REVIEW_FULLSCREEN").is_some() {
            if self.review.is_some() && !full {
                ctx.send_viewport_cmd(ViewportCommand::Fullscreen(true));
                ctx.request_repaint();
                if self.start.elapsed() > Duration::from_secs(5) {
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
                return;
            }
            if self.density.fit(ctx) {
                // A different font atlas invalidates cached page glyph UVs.
                self.motion = motion::Motion::default();
            }
            if self.review.is_some()
                && (!self.density.ready() || self.start.elapsed() < Duration::from_millis(350))
            {
                ctx.request_repaint();
                return;
            }
        }
        self.draw(ctx);
    }

    #[cfg(windows)]
    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        if !self.quit && self.review.is_none() {
            use std::io::Write;
            let data = serde_json::to_vec(self).expect("serialize demo");
            std::io::stdout()
                .lock()
                .write_all(&data)
                .expect("send demo to tray");
        }
    }
}
impl App {
    fn draw(&mut self, ctx: &Context) {
        let now = Instant::now();
        if self.playing
            && self.tab == 3
            && let Some(clip) = self.demo.clips.get_mut(self.selected)
        {
            clip.cursor = (clip.cursor + (now - self.last).as_secs_f32()).min(clip.seconds);
            self.playing = clip.cursor < clip.seconds;
            ctx.request_repaint_after(Duration::from_millis(16));
        }
        self.last = now;
        if !self.confirm_stop && ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.draft = None;
            self.settings = false;
            self.notice.clear();
        }
        if !self.confirm_stop
            && ctx.input(|i| {
                i.events.iter().any(|e| {
                    matches!(
                        e,
                        Event::Key {
                            key: Key::F8,
                            pressed: true,
                            repeat: false,
                            ..
                        }
                    )
                })
            })
        {
            self.save()
        }
        if self.draft.is_none() && !self.confirm_stop {
            for (j, key) in [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5]
                .into_iter()
                .enumerate()
            {
                if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, key)) {
                    self.go(j);
                }
            }
        }
        if self.demo.enabled
            && self.demo.source == Source::Siege
            && self.demo.available(self.start.elapsed()).as_secs()
                < u64::from(self.demo.profile.seconds)
            && !ctx.input(|i| i.viewport().minimized.unwrap_or(false))
        {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
        self.screenshots(ctx);
        CentralPanel::default()
            .frame(Frame::NONE.fill(Color32::from_gray(8)))
            .show(ctx, |ui| {
                glass::background(ui);
                let screen = ui.max_rect();
                let scale = density::fit_scale(screen.size());
                let offset = screen.center().to_vec2() - vec2(700., 430.) * scale;
                let layer = LayerId::new(Order::Middle, Id::new("shell"));
                ctx.set_transform_layer(layer, emath::TSTransform::new(offset, scale));
                let design = rect(0., 0., 1400., 860.);
                let mut shell = ui.new_child(UiBuilder::new().layer_id(layer).max_rect(design));
                shell.set_clip_rect(design);
                let time = ctx.input(|i| i.time);
                let animated = self.review.is_none() && shell.style().animation_time > 0.;
                let editing = self.draft.is_some();
                if !editing {
                    accessible_layer(ctx, layer, "header", || self.header(&mut shell, time));
                }
                let page = if editing {
                    motion::Page::Editor
                } else if self.settings {
                    motion::Page::Settings
                } else {
                    motion::Page::Tab(self.tab)
                };
                let body = LayerId::new(Order::Middle, Id::new("page"));
                ctx.set_transform_layer(body, emath::TSTransform::new(offset, scale));
                // Layout widgets such as Library search expand the page's hit
                // area back to its origin. Keep it clear of the shared chrome.
                let page_rect = if editing {
                    design
                } else {
                    Rect::from_x_y_ranges(design.x_range(), 80.0..=802.0)
                };
                let mut content = shell.new_child(
                    UiBuilder::new()
                        .id_salt(("body", self.tab, self.settings, editing))
                        .layer_id(body)
                        .max_rect(page_rect),
                );
                content.set_clip_rect(page_rect);
                self.motion
                    .begin(&mut content, page, self.tab, time, animated);
                accessible_layer(ctx, body, "content", || {
                    let ui = &mut content;
                    if let Some(d) = self.draft {
                        self.editor(ui, d);
                    } else if self.settings {
                        self.preferences(ui)
                    } else {
                        match self.tab {
                            0 => self.home(ui),
                            1 => self.library(ui),
                            2 => self.capture(ui),
                            3 => self.studio(ui),
                            _ => self.live(ui),
                        }
                    }
                });
                if animated {
                    self.motion.remember(&content, time);
                }
                if !editing {
                    accessible_layer(ctx, layer, "footer", || self.footer(&mut shell));
                }
            });
        if self.confirm_stop {
            self.stop_dialog(ctx);
        }
    }
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(windows)]
    let session = if std::env::var_os("VESPER_REVIEW_DIR").is_some() {
        None
    } else if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--demo-view")) {
        Some(tray::Session::read()?)
    } else {
        return Ok(tray::run()?);
    };
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_icon(IconData {
                rgba: include_bytes!(concat!(env!("OUT_DIR"), "/vesper.rgba")).to_vec(),
                width: 128,
                height: 128,
            })
            .with_inner_size([1400., 860.])
            .with_min_inner_size([960., 590.]),
        ..Default::default()
    };
    eframe::run_native(
        "Vesper  ·  Demo",
        options,
        Box::new(move |cc| {
            let app = App::new(&cc.egui_ctx);
            #[cfg(windows)]
            if let Some(session) = session {
                let mut app = app.restore(&session.data, session.started.elapsed())?;
                app.draws = session.measure.then_some(0);
                return Ok(Box::new(app));
            }
            Ok(Box::new(app))
        }),
    )?;
    Ok(())
}
