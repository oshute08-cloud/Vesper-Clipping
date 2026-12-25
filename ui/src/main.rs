#![windows_subsystem = "windows"]
#[cfg(windows)]
mod air;
mod chrome;
#[cfg(windows)]
mod cinema;
#[cfg(windows)]
mod clip_image;
mod density;
#[cfg(windows)]
mod details;
#[cfg(windows)]
mod detect;
#[cfg(windows)]
mod edit;
#[cfg(windows)]
mod export;
#[cfg(windows)]
mod extras;
#[cfg(windows)]
mod flow;
#[cfg(windows)]
mod framing;
mod glass;
#[cfg(windows)]
mod grade;
mod hotkey;
#[cfg(test)]
mod hover_tests;
mod icons;
#[cfg(windows)]
mod join;
#[cfg(test)]
mod keyboard_tests;
#[cfg(windows)]
mod library;
#[cfg(windows)]
mod listen;
#[cfg(windows)]
mod live;
mod mark;
#[cfg(windows)]
mod mixer;
#[cfg(windows)]
mod moments;
mod motion;
mod optics;
#[cfg(windows)]
mod player;
#[cfg(windows)]
mod preview;
#[cfg(windows)]
mod recorder;
#[cfg(windows)]
mod reel;
#[cfg(test)]
mod scale_tests;
#[cfg(test)]
mod session_tests;
#[cfg(windows)]
mod studio;
#[cfg(test)]
mod tests;
#[cfg(windows)]
mod tray;
#[cfg(test)]
mod walkthrough_tests;
mod widgets;
#[cfg(windows)]
mod worker;
use eframe::egui::*;
use glass::{Surface, surface};
use std::time::{Duration, Instant};
use vesper_core::demo::{Demo, Draft, Output, Scene, Source};

const WHITE: Color32 = Color32::from_gray(242);
const MUTED: Color32 = Color32::from_gray(181);
const LINE: Color32 = Color32::from_gray(60);
const TABS: [&str; 5] = ["Home", "Library", "Capture", "Studio", "Live"];
const TRACKS: [&str; 4] = ["Game", "Mic", "Discord", "Media"];
/// Read a value for each track. Files from before a track existed are shorter.
fn per_track<'de, D, T>(from: D) -> Result<[T; TRACKS.len()], D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::Deserialize<'de> + Default + Copy,
{
    let read = <Vec<T> as serde::Deserialize>::deserialize(from)?;
    let mut values = [T::default(); TRACKS.len()];
    for (to, from) in values.iter_mut().zip(read) {
        *to = from;
    }
    Ok(values)
}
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
// Pages reserve 80 points above and 58 below for navigation and status.
fn extra(ui: &Ui) -> (f32, f32) {
    let bounds = ui.max_rect();
    (bounds.width() - 1400., bounds.bottom() - 802.)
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
    if duration == 0. || optics::Frame::get(ui.ctx()).light {
        return u8::from(on) as f32;
    }
    ui.ctx()
        .animate_bool_with_time_and_easing(id, on, duration, emath::easing::quadratic_in_out)
}
fn button(ui: &mut Ui, r: Rect, s: impl Into<String>, lit: bool) -> bool {
    draw_button(ui, r, s.into(), lit, None)
}

fn replay_switch(ui: &Ui, r: Rect, on: bool) -> bool {
    let label = if on { "On" } else { "Off" };
    let response = interaction(ui, r, label);
    let amount = tween(ui, response.id.with("position"), on);
    let hover = tween(ui, response.id.with("hover"), response.hovered());
    surface(ui, r, 20, Surface::Control(amount));
    let p = ui.painter();
    let stretch = 5. * amount * (1. - amount) + 1.4 * hover;
    let center = r.left_center() + vec2(23. + (r.width() - 46.) * amount, 0.);
    let thumb = Rect::from_center_size(center, vec2(36. + stretch, 30.));
    let label_center = if on {
        r.left_center() + vec2(24., 0.)
    } else {
        r.right_center() - vec2(24., 0.)
    };
    p.text(
        label_center,
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(15.),
        WHITE.gamma_multiply((amount * 2. - 1.).abs()),
    );
    surface(ui, thumb, 15, Surface::Pearl);
    if response.has_focus() {
        p.rect_stroke(
            r.expand(2.),
            22,
            Stroke::new(1.5_f32, WHITE),
            StrokeKind::Outside,
        );
    }
    response.clicked()
}
fn draw_button(ui: &mut Ui, r: Rect, label: String, lit: bool, shortcut: Option<String>) -> bool {
    let primary = shortcut.is_some();
    let response = interaction(ui, r, &label);
    let active = tween(ui, response.id.with("on"), lit);
    let hover = tween(ui, response.id.with("hover"), response.hovered());
    let pressed = tween(
        ui,
        response.id.with("down"),
        response.is_pointer_button_down_on(),
    );
    let r = r
        .expand(0.8 * hover - 1.8 * pressed)
        .translate(vec2(0., -1.15 * hover + 1.2 * pressed));
    let radius = (r.height() * 0.5) as u8;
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
        Color32::from_white_alpha((hover * if primary { 35. } else { 4. }) as u8),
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
    if let Some(shortcut) = shortcut {
        let ink = Color32::from_gray(22);
        let width = (shortcut.len() as f32 * 8.5 + 16.).max(44.);
        let key = Rect::from_center_size(
            r.right_center() - vec2(20. + width / 2., 0.),
            vec2(width, 29.),
        );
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
            shortcut,
            FontId::proportional(15.),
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
    } else if label == "Settings" {
        icons::gear(p, r.left_center() + vec2(23., 0.), WHITE);
        p.text(
            r.center() + vec2(12., 0.),
            Align2::CENTER_CENTER,
            label,
            FontId::proportional(17.),
            WHITE,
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
    #[cfg(windows)]
    #[serde(default)]
    recorder: recorder::Recorder,
    #[cfg(windows)]
    #[serde(skip)]
    shelf: Option<library::Library>,
    #[cfg(windows)]
    #[serde(skip)]
    desk: studio::Studio,
    #[cfg(windows)]
    #[serde(skip)]
    live_scene: live::Scene,
    #[cfg(windows)]
    #[serde(skip)]
    care: Option<(&'static str, join::Job)>,
    #[cfg(windows)]
    #[serde(skip)]
    restore_sure: Option<Instant>,
    demo: Demo,
    #[serde(skip)]
    motion: motion::Motion,
    #[serde(skip)]
    glass_program: Option<optics::Program>,
    #[cfg(windows)]
    #[serde(skip)]
    cinema: Option<cinema::Screen>,
    #[cfg(windows)]
    #[serde(skip)]
    reel: Option<reel::Reel>,
    #[serde(default)]
    glass_quality: optics::Quality,
    #[serde(skip)]
    workspace: widgets::Workspace,
    #[serde(skip)]
    density: density::Density,
    #[serde(default)]
    ui_scale: density::Scale,
    tab: usize,
    selected: usize,
    draft: Option<Draft>,
    settings: bool,
    /// A storage limit that waits for a second press.
    #[cfg(windows)]
    pending_limit: Option<Option<u32>>,
    #[serde(skip, default = "Instant::now")]
    start: Instant,
    notice: String,
    favorite_only: bool,
    query: String,
    live_tracks: [bool; TRACKS.len()],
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
    #[cfg(windows)]
    #[serde(skip)]
    rounded: Option<bool>,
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
        // Capture settled controls even when fullscreen review renders quickly.
        let review = std::env::var_os("VESPER_REVIEW_DIR").map(std::path::PathBuf::from);
        ctx.style_mut(|s| {
            s.animation_time = if review.is_none() && motion::enabled() {
                0.155
            } else {
                0.
            }
        });
        let mut demo = Demo::default();
        demo.target(Source::Siege, true, Duration::ZERO);
        let mut ui_scale = density::Scale::Auto;
        if review.is_some()
            && let Ok(requested) = std::env::var("VESPER_REVIEW_UI_SCALE")
            && let Some((choice, _)) = density::Scale::OPTIONS
                .iter()
                .find(|(_, label)| *label == requested)
        {
            ui_scale = *choice;
        }
        if review.is_some() && std::env::var_os("VESPER_REVIEW_FULLSCREEN").is_none() {
            // Exercise rasterisation at different pixel densities without
            // touching Windows display settings or the interactive demo.
            let scale = match std::env::var("VESPER_REVIEW_SCALE").as_deref() {
                Ok("125") => 1.25,
                Ok("150") => 1.5,
                _ => 1.,
            };
            ctx.set_zoom_factor(
                scale * ui_scale.factor(ctx) / ctx.native_pixels_per_point().unwrap_or(1.),
            );
        }
        Self {
            demo,
            #[cfg(windows)]
            recorder: recorder::Recorder::default(),
            #[cfg(windows)]
            shelf: None,
            #[cfg(windows)]
            desk: studio::Studio::default(),
            #[cfg(windows)]
            live_scene: live::Scene::default(),
            #[cfg(windows)]
            care: None,
            #[cfg(windows)]
            restore_sure: None,
            motion: motion::Motion::default(),
            glass_program: None,
            #[cfg(windows)]
            cinema: None,
            #[cfg(windows)]
            reel: None,
            // A hidden review window never has focus. Adaptive would render Light.
            glass_quality: match std::env::var("VESPER_REVIEW_GLASS").as_deref() {
                _ if review.is_none() => optics::Quality::default(),
                Ok("Light") => optics::Quality::Light,
                _ => optics::Quality::Full,
            },
            workspace: if review.is_some() {
                widgets::Workspace::review()
            } else {
                widgets::Workspace::default()
            },
            density: density::Density::default(),
            ui_scale,
            tab: 0,
            selected: 0,
            draft: None,
            settings: false,
            #[cfg(windows)]
            pending_limit: None,
            start: Instant::now(),
            notice: String::new(),
            favorite_only: false,
            query: String::new(),
            live_tracks: [true; TRACKS.len()],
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
            #[cfg(windows)]
            rounded: None,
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
        #[cfg(windows)]
        if self.tab == 4 && tab != 4 {
            self.live_scene.leave();
        }
        #[cfg(windows)]
        if tab != 1
            && let Some(lib) = &mut self.shelf
        {
            lib.close();
        }
        self.workspace.cancel();
        self.tab = tab;
        #[cfg(windows)]
        {
            self.recorder.open = false;
            self.recorder.mixer.open = false;
            self.recorder.framing_draft = None;
        }
        self.playing = false;
        self.settings = false;
        self.draft = None;
        self.notice.clear();
    }
    fn window_active(&self) -> bool {
        #[cfg(windows)]
        {
            self.recorder.active
        }
        #[cfg(not(windows))]
        {
            false
        }
    }
    fn save(&mut self) {
        #[cfg(windows)]
        if self.shelf.is_some() && !self.recorder.active {
            self.source();
            return;
        }
        #[cfg(windows)]
        if self.recorder.active || (self.tab == 2 && self.recorder.open && !self.settings) {
            self.recorder.command(false);
            return;
        }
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
        self.go(2);
        #[cfg(windows)]
        {
            if !self.recorder.active {
                self.recorder.open = true;
                self.recorder.refresh();
            }
        }
    }
    fn shortcut(&self) -> hotkey::Hotkey {
        #[cfg(windows)]
        {
            self.recorder.hotkey
        }
        #[cfg(not(windows))]
        {
            hotkey::Hotkey::default()
        }
    }
    fn binding(&self) -> bool {
        #[cfg(windows)]
        {
            self.recorder.editor.open
        }
        #[cfg(not(windows))]
        {
            false
        }
    }
    fn name(&self) -> String {
        #[cfg(windows)]
        {
            if self.recorder.on_desktop() {
                return "Desktop".into();
            }
            recorder::short(self.recorder.title(), 22)
        }
        #[cfg(not(windows))]
        {
            String::new()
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
        let dx = ui.max_rect().width() - 1400.;
        for pts in mark::FACETS {
            p.add(Shape::convex_polygon(
                pts.map(|(x, y)| pos2(x + 25., y + 6.)).to_vec(),
                WHITE,
                Stroke::NONE,
            ));
        }
        text(ui, 98., 38., "Vesper", 24., WHITE);
        #[cfg(windows)]
        let badge = self.live_scene.air.badge();
        #[cfg(not(windows))]
        let badge: Option<String> = None;
        let real = cfg!(windows) && self.has_library();
        let label = if let Some(badge) = &badge {
            badge.as_str()
        } else if self.window_active() {
            "WINDOW REPLAY"
        } else if real || self.tab < 2 {
            "LOCAL"
        } else {
            "DEMO"
        };
        let color = if badge.is_some() {
            Color32::from_rgb(255, 92, 92)
        } else {
            MUTED
        };
        text(ui, 187., 41., label, 13., color);
        if !self.settings
            && !self.workspace.editing()
            && button(ui, rect(1042. + dx, 19., 188., 42.), "Customise", false)
        {
            self.workspace.begin(self.tab);
            #[cfg(windows)]
            {
                self.recorder.hide_preview();
                if let Some(lib) = &mut self.shelf {
                    lib.player = None;
                }
            }
        }
        surface(ui, rect(376. + dx * 0.5, 12., 648., 56.), 28, Surface::Bar);
        let tab_rect = |i: f32| rect(382. + dx * 0.5 + 129. * i, 18., 120., 44.);
        let indicator = if self.review.is_some()
            || ui.style().animation_time == 0.
            || optics::Frame::get(ui.ctx()).light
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
                let stretch = self.motion.stretch(now);
                let lens = tab_rect(indicator).expand2(vec2(12. * stretch, -1.7 * stretch));
                surface(ui, lens, (lens.height() * 0.5).round() as u8, Surface::Lens);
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
                    Color32::from_white_alpha((23. * hover * (1. - selected)) as u8),
                )
            };
            ui.painter().rect(
                r,
                22,
                Color32::from_white_alpha((5. * hover) as u8),
                border,
                StrokeKind::Inside,
            );
            let color = Color32::from_gray((191. + 63. * hover.max(selected)) as u8);
            let p = ui.painter();
            let label = p.layout_no_wrap(label.to_string(), FontId::proportional(17.), color);
            let origin = r.center() - vec2((label.size().x + 26.) / 2., 0.);
            icons::tab(p, i, origin + vec2(9., 0.), color);
            p.galley(origin + vec2(26., -label.size().y / 2.), label, color);
            if res.clicked() {
                self.go(i);
            }
        }
        if button(
            ui,
            rect(1250. + dx, 19., 123., 42.),
            "Settings",
            self.settings,
        ) {
            self.workspace.cancel();
            self.settings = !self.settings;
            self.playing = false;
        }
    }
    fn footer(&mut self, ui: &mut Ui) {
        let dx = ui.max_rect().width() - 1400.;
        let dy = ui.max_rect().height() - 860.;
        #[cfg(windows)]
        if self.recorder.active || (self.tab == 2 && self.shelf.is_some() && !self.settings) {
            text(
                ui,
                30.,
                833. + dy,
                format!(
                    "{}    /    {}",
                    if self.recorder.paused && self.recorder.replay_off {
                        "File paused · Replay off"
                    } else if self.recorder.paused {
                        "File paused · Replay on"
                    } else if self.recorder.recording && self.recorder.replay_off {
                        "● Recording · Replay off"
                    } else if self.recorder.recording {
                        "● Recording"
                    } else {
                        "Window replay"
                    },
                    self.recorder.audio_label()
                ),
                17.,
                WHITE,
            );
            text(
                ui,
                530. + dx * 0.5,
                833. + dy,
                self.recorder.message(),
                17.,
                MUTED,
            );
            if self.recorder.active
                && button(
                    ui,
                    rect(1160. + dx, 812. + dy, 210., 40.),
                    "Capture controls",
                    false,
                )
            {
                if self.tab == 2 && !self.settings {
                    self.recorder.controls = true;
                } else {
                    self.go(2);
                }
            }
            return;
        }
        #[cfg(windows)]
        if let Some(shelf) = &self.shelf {
            text(
                ui,
                30.,
                833. + dy,
                format!("Local library    /    {} clips", shelf.count()),
                17.,
                WHITE,
            );
            text(
                ui,
                530. + dx * 0.5,
                833. + dy,
                if self.tab == 3 && self.desk.movie.is_some() && !self.settings {
                    "S  Split   ·   Del  Remove   ·   I O  Start, end   ·   M  Mark   ·   Ctrl Z  Undo"
                } else if shelf.player.is_some() {
                    "Space  Play   ·   ← →  5 s   ·   , .  Frame   ·   [ ]  Speed   ·   F  Full"
                } else {
                    if self.recorder.ready() {
                        "Capture off    ·    Start replay on Home or Capture"
                    } else {
                        "Capture off    ·    Select a game to start replay"
                    }
                },
                17.,
                MUTED,
            );
            if button(
                ui,
                rect(1160. + dx, 812. + dy, 210., 40.),
                "Select game",
                false,
            ) {
                self.source();
            }
            return;
        }
        let seconds = self.demo.available(self.start.elapsed()).as_secs();
        let state = if !self.demo.enabled {
            "Replay off"
        } else if self.demo.source != Source::Siege {
            "Waiting for game"
        } else if seconds < u64::from(self.demo.profile.seconds) {
            "Warming up"
        } else {
            "Replay ready"
        };
        ui.painter().line_segment(
            [pos2(24., 802. + dy), pos2(1376. + dx, 802. + dy)],
            Stroke::new(1_f32, LINE),
        );
        text(
            ui,
            30.,
            833. + dy,
            format!(
                "{state}    /    1080p    /    {} fps    /    {seconds} s    /    RAM",
                RATES[self.fps]
            ),
            17.,
            WHITE,
        );
        text(
            ui,
            530. + dx * 0.5,
            833. + dy,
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
            rect(1160. + dx, 812. + dy, 210., 40.),
            format!("{}   Save demo", self.shortcut().label()),
            false,
        ) {
            self.save()
        }
    }
    fn home(&mut self, ui: &mut Ui) {
        let (dx, dy) = extra(ui);
        let growth = dy - (dy * 0.35).min(90.);
        #[cfg(windows)]
        if let Some(lib) = &mut self.shelf {
            if lib.recent(ui, growth) {
                self.go(1);
                return;
            }
            {
                let mut zone = widgets::section(ui, 1);
                let ui = &mut zone;
                panel(ui, rect(916. + dx, 86., 460., 460. + growth));
                text(ui, 944. + dx, 128., "Instant replay", 28., WHITE);
                right(
                    ui,
                    1346. + dx,
                    128.,
                    if self.recorder.recording && self.recorder.replay_off {
                        "Off · Recording"
                    } else if self.recorder.buffering() {
                        "Buffering"
                    } else if self.recorder.active {
                        "Starting"
                    } else {
                        "Off"
                    },
                    18.,
                    MUTED,
                );
                if row(ui, 944. + dx, 171. + growth * 0.15, "Game", self.name()) {
                    self.source();
                }
                let sound = self.recorder.audio_label();
                for (i, (label, value)) in [
                    (
                        "Quality",
                        format!("1080p    ·    {} fps", self.recorder.profile.fps).as_str(),
                    ),
                    (
                        "History",
                        format!("{} seconds", self.recorder.profile.seconds).as_str(),
                    ),
                    ("Audio", sound.as_str()),
                ]
                .into_iter()
                .enumerate()
                {
                    let y = 245. + i as f32 * 54. + growth * (0.35 + 0.2 * i as f32);
                    text(ui, 944. + dx, y, label, 18., MUTED);
                    right(ui, 1346. + dx, y, value, 19., WHITE);
                }
                let primary = rect(944. + dx, 396. + growth, 404., 57.);
                if self.recorder.active && self.recorder.replay_off {
                    if button(ui, primary, "Start replay", self.recorder.recording) {
                        self.recorder.set_replay(true);
                    }
                } else if self.recorder.armed {
                    if draw_button(
                        ui,
                        primary,
                        "Save replay".into(),
                        true,
                        Some(self.shortcut().label()),
                    ) {
                        self.save();
                    }
                } else if self.recorder.ready() {
                    if button(ui, primary, "Start replay", true) {
                        self.recorder.begin(false);
                        // Errors are shown beside the capture controls.
                        if !self.recorder.active {
                            self.go(2);
                        }
                    }
                } else if button(ui, primary, "Select a game", true) {
                    self.source();
                }
                if button(
                    ui,
                    rect(944. + dx, 472. + growth, 404., 49.),
                    if self.recorder.active {
                        "Capture controls"
                    } else {
                        "Capture settings"
                    },
                    false,
                ) {
                    self.go(2);
                }
            }
            {
                let mut zone = widgets::section(ui, 2);
                let ui = &mut zone;
                text(ui, 28., 586. + growth, "Recent clips", 27., WHITE);
                if button(
                    ui,
                    rect(1186. + dx, 566. + growth, 188., 42.),
                    "View library   →",
                    false,
                ) {
                    self.go(1);
                }
            }
            return;
        }
        let r = rect(24., 86., 872. + dx, 460. + growth);
        media_slot(ui, r);
        if let Some(latest) = self.demo.clips.first() {
            camera(ui, r, latest.scene, true);
            ui.painter().rect_filled(
                rect(45., 106., 123., 39.),
                19,
                Color32::from_black_alpha(175),
            );
            text(ui, 66., 125., "Latest clip", 18., WHITE);
            text(ui, 55., 474. + growth, &latest.title, 30., WHITE);
            text(
                ui,
                55.,
                511. + growth,
                format!("Demo clip    ·    {}", clock(latest.seconds)),
                18.,
                MUTED,
            );
            if button(
                ui,
                rect(670. + dx, 475. + growth, 198., 46.),
                "Open in Studio   ↗",
                false,
            ) {
                self.selected = 0;
                self.go(3)
            }
            if button(
                ui,
                rect(425. + dx * 0.5, 279. + growth * 0.5, 70., 64.),
                "▶",
                false,
            ) {
                self.selected = 0;
                self.go(3);
                self.playing = true
            }
        }
        panel(ui, rect(916. + dx, 86., 460., 460. + growth));
        text(ui, 944. + dx, 128., "Instant replay", 28., WHITE);
        if replay_switch(ui, rect(1260. + dx, 108., 86., 40.), self.demo.enabled) {
            self.toggle()
        }
        if row(ui, 944. + dx, 171. + growth * 0.15, "Game", self.name()) {
            self.source()
        }
        if row(
            ui,
            944. + dx,
            225. + growth * 0.35,
            "Quality",
            format!("1080p    ·    {} fps", RATES[self.fps]),
        ) {
            self.go(2)
        }
        if row(
            ui,
            944. + dx,
            279. + growth * 0.55,
            "Buffer",
            format!("{} s    ·    {}", self.demo.profile.seconds, self.memory()),
        ) {
            self.change_length()
        }
        if row(
            ui,
            944. + dx,
            333. + growth * 0.75,
            "Audio",
            format!("{} tracks", self.demo.tracks.iter().filter(|x| **x).count()),
        ) {
            self.go(2)
        }
        if draw_button(
            ui,
            rect(944. + dx, 396. + growth, 404., 57.),
            if self.window_active() {
                "Save window replay".into()
            } else {
                format!(
                    "Save last {:.1} s",
                    self.demo.available(self.start.elapsed()).as_secs_f32()
                )
            },
            true,
            Some(self.shortcut().label()),
        ) {
            self.save()
        }
        if button(
            ui,
            rect(944. + dx, 472. + growth, 192., 49.),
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
        if button(
            ui,
            rect(1150. + dx, 472. + growth, 198., 49.),
            "Set up stream",
            false,
        ) {
            self.go(4)
        }
        text(ui, 28., 586. + growth, "Recent clips", 27., WHITE);
        if button(
            ui,
            rect(1186. + dx, 566. + growth, 188., 42.),
            "View library   →",
            false,
        ) {
            self.go(1)
        }
        let count = ((1368. + dx) / 320.).floor() as usize;
        let step = (1368. + dx) / count as f32;
        for i in 0..count {
            self.tile(
                ui,
                i + 1,
                rect(
                    24. + i as f32 * step,
                    626. + growth,
                    step - 16.,
                    125. + dy - growth,
                ),
            );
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
        #[cfg(windows)]
        if let Some(lib) = &mut self.shelf
            && lib.player.is_some()
        {
            lib.watch(
                ui,
                self.confirm_stop || self.recorder.controls,
                self.recorder.active,
            );
            if let Some((path, title)) = lib.edit.take() {
                let marks = lib.details.bookmarks(&path);
                self.go(3);
                self.desk.open(path, title);
                self.desk.bookmarks = marks;
            }
            return;
        }
        let mut grid = widgets::section(ui, 1);
        let mut tools = widgets::section(ui, 0);
        let ui = &mut tools;
        let previous = self.favorite_only;
        let (dx, dy) = extra(ui);
        text(ui, 26., 116., "Library", 31., WHITE);
        let search = rect(215., 96., 340., 43.);
        surface(ui, search, 21, Surface::Well);
        let stroke = Stroke::new(1.6_f32, MUTED);
        ui.painter().circle_stroke(pos2(236., 116.), 6.4, stroke);
        ui.painter()
            .line_segment([pos2(240.5, 120.5), pos2(245., 125.)], stroke);
        let field = ui.put(
            search,
            TextEdit::singleline(&mut self.query)
                .frame(false)
                .margin(Margin {
                    left: 42,
                    right: 16,
                    top: 9,
                    bottom: 8,
                })
                .hint_text(RichText::new("Find clip by title").color(MUTED))
                .font(FontId::proportional(18.)),
        );
        if field.has_focus() {
            ui.painter()
                .rect_stroke(search, 21, Stroke::new(1_f32, MUTED), StrokeKind::Inside);
        }
        if field.changed() {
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
        #[cfg(windows)]
        if let Some(lib) = &mut self.shelf {
            lib.grid(
                ui,
                &mut grid,
                &mut self.recorder,
                &mut self.query,
                self.favorite_only,
                field.changed() || previous != self.favorite_only,
            );
            return;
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
                "No clips match. Clear filters or save a clip.",
                22.,
                MUTED,
            );
        }
        let columns = ((1368. + dx) / 400.).floor() as usize;
        let rows = ((616. + dy) / 230.).floor() as usize;
        let capacity = columns * rows;
        let step = (1368. + dx) / columns as f32;
        let height = (616. + dy) / rows as f32;
        self.page = self.page.min(ids.len().saturating_sub(1) / capacity);
        if self.page > 0 && button(ui, rect(1080. + dx, 97., 130., 42.), "Previous", false) {
            self.page -= 1;
        }
        if (self.page + 1) * capacity < ids.len()
            && button(ui, rect(1220. + dx, 97., 150., 42.), "Next", false)
        {
            self.page += 1;
        }
        for j in 0..capacity {
            let slot = rect(
                25. + (j % columns) as f32 * step,
                171. + (j / columns) as f32 * height,
                step - 18.,
                height - 66.,
            );
            if let Some(&i) = ids.get(self.page * capacity + j) {
                self.tile(ui, i, slot);
            } else if !self.favorite_only && self.query.is_empty() {
                media_slot(ui, slot);
            }
        }
    }
    fn preview(&mut self, ui: &mut Ui, output: Output) {
        let (dx, dy) = extra(ui);
        {
            let mut zone = widgets::section(ui, 0);
            let ui = &mut zone;
            panel(ui, rect(24., 86., 872. + dx, 495. + dy));
            text(ui, 50., 123., format!("{output:?} preview"), 25., WHITE);
            right(ui, 868. + dx, 123., self.name(), 20., WHITE);
            let r = rect(38., 157., 844. + dx, 409. + dy);
            media_slot(ui, r);
            if self.demo.source == Source::Siege {
                camera(ui, r, self.demo.scene(output), self.demo.camera_connected);
            } else {
                text(
                    ui,
                    305. + dx * 0.5,
                    320. + dy * 0.5,
                    "Waiting for game · desktop excluded",
                    21.,
                    MUTED,
                );
            }
            if button(
                ui,
                rect(668. + dx, 495. + dy, 189., 48.),
                "Edit overlays   ↗",
                false,
            ) || ui
                .interact(
                    rect(50., 166., 800. + dx, 310. + dy),
                    ui.id().with("preview"),
                    Sense::click(),
                )
                .clicked()
            {
                self.draft = Some(self.demo.edit(output));
            }
        }
        {
            let mut zone = widgets::section(ui, 1);
            let ui = &mut zone;
            panel(ui, rect(24., 599. + dy, 872. + dx, 181.));
            text(
                ui,
                48.,
                631. + dy,
                if output == Output::Capture {
                    "Audio tracks"
                } else {
                    "Live mix · demo"
                },
                23.,
                WHITE,
            );
            #[cfg(windows)]
            if self.shelf.is_some() && output == Output::Capture {
                self.recorder
                    .audio_panel(ui, rect(48., 665. + dy, 813. + dx, 60.));
                text(
                    ui,
                    48.,
                    740. + dy,
                    "Game uses the selected application. Choose your microphone in Mixer. Set before recording.",
                    17.,
                    MUTED,
                );
                return;
            }
            for (i, name) in TRACKS.iter().enumerate() {
                let track = 180. + dx / 4.;
                let x = 48. + i as f32 * (track + 29.);
                let on = if output == Output::Capture {
                    &mut self.demo.tracks[i]
                } else {
                    &mut self.live_tracks[i]
                };
                if button(
                    ui,
                    rect(x, 665. + dy, track, 45.),
                    format!("{name}   ·   {}", if *on { "On" } else { "Muted" }),
                    *on,
                ) {
                    *on = !*on;
                }
                for k in 0..25 {
                    ui.painter().rect_filled(
                        rect(x + track / 25. * k as f32, 731. + dy, track / 25. - 4., 15.),
                        2,
                        if *on && k < [18, 8, 13, 5][i] {
                            MUTED
                        } else {
                            LINE
                        },
                    );
                }
            }
        }
    }
    fn capture(&mut self, ui: &mut Ui) {
        let (dx, dy) = extra(ui);
        #[cfg(windows)]
        if let Some(lib) = &mut self.shelf {
            self.recorder.show(ui, lib, self.confirm_stop);
            return;
        }
        if !self.collapsed {
            self.preview(ui, Output::Capture);
        } else {
            panel(ui, rect(24., 86., 872. + dx, 694. + dy));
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
        panel(ui, rect(916. + dx, 86., 460., 307. + dy * 0.5));
        text(ui, 944. + dx, 123., "Recording", 25., WHITE);
        if button(
            ui,
            rect(1165. + dx, 104., 181., 39.),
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
            let y = [172., 218., 356.][i] + [0.08, 0.18, 0.48][i] * dy;
            text(ui, 944. + dx, y, *label, 18., MUTED);
            right(ui, 1345. + dx, y, *value, 18., WHITE);
        }
        if row(
            ui,
            944. + dx,
            244. + dy * 0.28,
            "Frame rate",
            format!("{} fps     ›", RATES[self.fps]),
        ) {
            self.fps = (self.fps + 1) % RATES.len()
        }
        if row(
            ui,
            944. + dx,
            291. + dy * 0.38,
            "Bitrate",
            format!("{} Mbps     ›", self.demo.profile.video_kbps / 1000),
        ) {
            self.demo.profile.video_kbps = match self.demo.profile.video_kbps {
                25000 => 40000,
                40000 => 60000,
                _ => 25000,
            };
        }
        panel(ui, rect(916. + dx, 410. + dy * 0.5, 460., 218. + dy * 0.32));
        text(ui, 944. + dx, 447. + dy * 0.5, "Instant replay", 25., WHITE);
        if replay_switch(
            ui,
            rect(1260. + dx, 428. + dy * 0.5, 86., 40.),
            self.demo.enabled,
        ) {
            self.toggle()
        }
        if row(
            ui,
            944. + dx,
            482. + dy * 0.62,
            "Length",
            format!("{} seconds     ›", self.demo.profile.seconds),
        ) {
            self.change_length()
        }
        text(ui, 944. + dx, 554. + dy * 0.72, "RAM payload", 18., MUTED);
        right(ui, 1345. + dx, 554. + dy * 0.72, self.memory(), 20., WHITE);
        text(
            ui,
            944. + dx,
            594. + dy * 0.78,
            if self.demo.profile.payload_bytes() > 512_000_000 {
                "Exceeds proposed 512 MB cap".to_owned()
            } else {
                format!("{}     Save available history", self.shortcut().label())
            },
            18.,
            MUTED,
        );
        panel(
            ui,
            rect(916. + dx, 646. + dy * 0.82, 460., 134. + dy * 0.18),
        );
        text(ui, 944. + dx, 683. + dy * 0.86, "Storage", 24., WHITE);
        if button(
            ui,
            rect(1110. + dx, 663. + dy * 0.86, 236., 39.),
            "View library",
            false,
        ) {
            self.go(1);
        }
        if row(
            ui,
            944. + dx,
            718. + dy * 0.93,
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
        #[cfg(windows)]
        if let Some(lib) = &self.shelf {
            self.live_scene.show(
                ui,
                lib.owner,
                self.confirm_stop || self.recorder.controls,
                &self.recorder,
            );
            return;
        }
        let (dx, dy) = extra(ui);
        self.preview(ui, Output::Live);
        let mut setup = widgets::section(ui, 2);
        let ui = &mut setup;
        panel(ui, rect(916. + dx, 86., 460., 694. + dy));
        text(ui, 945. + dx, 130., "Live setup", 28., WHITE);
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
            let y = 210. + i as f32 * (65. + dy / 5.);
            text(ui, 945. + dx, y, a, 19., MUTED);
            right(ui, 1344. + dx, y, b, 19., WHITE);
        }
        text(
            ui,
            945. + dx,
            587. + dy,
            "No account or network connection.",
            19.,
            MUTED,
        );
        if button(
            ui,
            rect(945. + dx, 674. + dy, 400., 55.),
            "Test scene locally",
            true,
        ) {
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
        #[cfg(windows)]
        if let Some(lib) = &self.shelf {
            let blocked = self.confirm_stop || self.recorder.controls;
            self.desk.owner = lib.owner;
            if self.desk.show(ui, &lib.root, blocked) {
                self.go(1);
            }
            return;
        }
        let (dx, dy) = extra(ui);
        let i = self.selected;
        let viewer = widgets::section(ui, 0);
        let mut timeline = widgets::section(ui, 1);
        let mut tools = widgets::section(ui, 2);
        let ui = &mut tools;
        let r = rect(24., 86., 872. + dx, 489. + dy);
        media_slot(&viewer, r);
        panel(&timeline, rect(24., 594. + dy, 872. + dx, 186.));
        panel(ui, rect(916. + dx, 86., 460., 694. + dy));
        text(ui, 944. + dx, 130., "Studio", 28., WHITE);
        let Some(c) = self.demo.clips.get_mut(i) else {
            text(
                ui,
                944. + dx,
                199.,
                "Save a clip to start editing.",
                19.,
                MUTED,
            );
            if button(ui, rect(944. + dx, 235., 403., 48.), "Open Library", false) {
                self.go(1)
            }
            return;
        };
        camera(&viewer, r, c.scene, true);
        {
            let ui = &mut timeline;
            text(ui, 50., 634. + dy, &c.title, 25., WHITE);
            right(
                ui,
                865. + dx,
                634. + dy,
                format!("{:.2}  /  {:.2} s", c.cursor, c.seconds),
                18.,
                MUTED,
            );
            if button(
                ui,
                rect(52., 685. + dy, 127., 48.),
                if self.playing { "Pause" } else { "Play" },
                false,
            ) {
                if c.cursor >= c.seconds {
                    c.cursor = 0.;
                }
                self.playing = !self.playing;
            }
            ui.spacing_mut().slider_width = 646. + dx;
            ui.put(
                rect(203., 681. + dy, 650. + dx, 52.),
                Slider::new(&mut c.cursor, 0.0..=c.seconds).show_value(false),
            );
        }
        if button(
            ui,
            rect(1160. + dx, 110., 188., 43.),
            if c.favorite {
                "Favourited"
            } else {
                "Favourite"
            },
            c.favorite,
        ) {
            c.favorite = !c.favorite;
        }
        text(ui, 944. + dx, 199., "Audio mix", 22., WHITE);
        for (j, name) in TRACKS.iter().enumerate() {
            if row(
                ui,
                944. + dx,
                236. + j as f32 * 51.,
                name,
                if c.tracks[j] { "On" } else { "Muted" },
            ) {
                c.tracks[j] = !c.tracks[j];
            }
        }
        text(ui, 944. + dx, 452. + dy * 0.4, "Sample export", 22., WHITE);
        text(
            ui,
            944. + dx,
            496. + dy * 0.4,
            "From playhead · limited to clip length",
            18.,
            MUTED,
        );
        if button(
            ui,
            rect(944. + dx, 543. + dy * 0.4, 403., 53.),
            "Queue 3 s sample",
            true,
        ) && let Some(s) = self.demo.queue(i)
        {
            self.notice = format!("{s:.2} s sample queued · demo only");
        }
        text(
            ui,
            944. + dx,
            648. + dy,
            format!("{} queued", self.demo.jobs.len()),
            20.,
            WHITE,
        );
        if !self.demo.jobs.is_empty()
            && button(
                ui,
                rect(944. + dx, 693. + dy, 403., 47.),
                "Cancel last sample",
                false,
            )
        {
            self.demo.jobs.pop();
            self.notice = "Sample cancelled".into();
        }
    }
    fn preferences(&mut self, ui: &mut Ui) {
        let (dx, dy) = extra(ui);
        panel(ui, rect(24., 86., 1352. + dx, 694. + dy));
        text(ui, 62., 141., "Settings", 29., WHITE);
        #[cfg(windows)]
        let real = self.shelf.is_some();
        #[cfg(not(windows))]
        let real = false;
        #[cfg(windows)]
        if real {
            self.real_settings(ui);
        }
        if !real {
            self.demo_settings(ui);
        }
        text(
            ui,
            62.,
            186.,
            if real {
                "Everything here is saved on this PC. Nothing leaves it unless you go live."
            } else {
                "Shortcut, scale, glass and background are saved on this PC. Device controls are simulated."
            },
            20.,
            MUTED,
        );
        text(ui, 63., 508., "UI scale", 18., MUTED);
        let segment = 62.;
        let width = segment * density::Scale::OPTIONS.len() as f32;
        surface(ui, rect(211., 484., width + 10., 48.), 24, Surface::Well);
        for (index, (choice, label)) in density::Scale::OPTIONS.into_iter().enumerate() {
            let bounds = rect(216. + index as f32 * segment, 489., segment, 38.);
            let hit = interaction(ui, bounds, label);
            let selected = self.ui_scale == choice;
            if selected {
                surface(ui, bounds, 19, Surface::Lens);
            } else if hit.hovered() {
                ui.painter()
                    .rect_filled(bounds, 19, Color32::from_white_alpha(3));
            }
            if hit.has_focus() {
                ui.painter()
                    .rect_stroke(bounds, 19, Stroke::new(1_f32, WHITE), StrokeKind::Inside);
            }
            ui.painter().text(
                bounds.center(),
                Align2::CENTER_CENTER,
                label,
                FontId::proportional(17.),
                if selected || hit.hovered() {
                    WHITE
                } else {
                    MUTED
                },
            );
            if hit.clicked() && !selected {
                self.ui_scale = choice;
                #[cfg(windows)]
                if !cfg!(test)
                    && self.review.is_none()
                    && self.draws.is_none()
                    && choice.store().is_err()
                {
                    self.notice = "Scale changed for this session only".into();
                }
                ui.ctx().request_repaint();
            }
        }
        text(
            ui,
            63.,
            554.,
            "Auto uses 90% on large maximised and fullscreen windows.",
            16.,
            MUTED,
        );
        text(ui, 63., 602. + dy, "Liquid Glass", 19., WHITE);
        use optics::Quality;
        for (i, (mode, name)) in [
            (Quality::Adaptive, "Adaptive"),
            (Quality::Full, "Full"),
            (Quality::Light, "Light"),
        ]
        .into_iter()
        .enumerate()
        {
            if button(
                ui,
                rect(211. + i as f32 * 128., 582. + dy, 120., 40.),
                name,
                self.glass_quality == mode,
            ) {
                self.glass_quality = mode;
                #[cfg(windows)]
                if self.shelf.is_some()
                    && library::store(&library::settings().join("glass.json"), &mode).is_err()
                {
                    self.notice = "Glass selection applies to this session only".into();
                }
                ui.ctx().request_repaint();
            }
        }
        let engine = if self.glass_program.is_some() {
            "GPU glass"
        } else {
            "Classic glass"
        };
        let hint = match self.glass_quality {
            Quality::Adaptive => format!("{engine} in focus · Light when in background"),
            Quality::Full => format!("{engine} while the window is visible"),
            Quality::Light => "Simplified reflections and reduced motion".into(),
        };
        text(ui, 617., 602. + dy, hint, 17., MUTED);
        text(ui, 63., 654. + dy, "Background", 19., WHITE);
        #[cfg(windows)]
        let (owner, save) = self
            .shelf
            .as_ref()
            .map_or((0, false), |lib| (lib.owner, true));
        #[cfg(not(windows))]
        let (owner, save) = (0, false);
        if let Some(error) = self.workspace.background_row(ui, 634. + dy, owner, save) {
            self.notice = error.into();
        }
        let status = self.workspace.picture_hint(ui.ctx());
        text(
            ui,
            307.,
            716. + dy,
            if status.is_empty() {
                "Used on every tab. Pictures can be PNG or JPEG and stay out of clips."
            } else {
                status
            },
            17.,
            if status.is_empty() { MUTED } else { WHITE },
        );
        if button(ui, rect(63., 691. + dy, 220., 49.), "Return", true) {
            self.settings = false;
        }
        if button(
            ui,
            rect(1080. + dx, 691. + dy, 248., 49.),
            if self.window_active() {
                "Stop capture and quit"
            } else if self.recording {
                "Stop demo and quit"
            } else if real {
                "Quit Vesper"
            } else {
                "Quit demo"
            },
            false,
        ) {
            if self.recording || self.window_active() {
                self.confirm_stop = true;
            } else {
                self.quit_demo(ui.ctx());
            }
        }
    }
    /// The simulated controls of the design demo.
    fn demo_settings(&mut self, ui: &mut Ui) {
        let (dx, _) = extra(ui);
        if row(
            ui,
            63.,
            244.,
            "Demo camera",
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
        text(ui, 63., 437., "Replay", 18., MUTED);
        if replay_switch(ui, rect(380., 417., 86., 40.), self.demo.enabled) {
            self.toggle()
        }
        for (j, (key, action)) in [
            ("Ctrl + 1–5", "Change tab"),
            ("", "Save clip"),
            ("Esc", "Discard draft or close settings"),
            ("Tab", "Move keyboard focus"),
            ("Space", "Activate focused button"),
            ("F11", "Toggle fullscreen"),
        ]
        .iter()
        .enumerate()
        {
            let x = 680. + dx * 0.5;
            let y = 265. + j as f32 * 54.;
            #[cfg(windows)]
            if j == 1 {
                if self.recorder.active {
                    text(
                        ui,
                        x,
                        y,
                        format!(
                            "{}    ·    Stop recording to change clip shortcut",
                            self.shortcut().label()
                        ),
                        17.,
                        MUTED,
                    );
                } else if button(
                    ui,
                    rect(x, y - 21., 430., 42.),
                    format!(
                        "Clip shortcut     {}     ·     Change",
                        self.shortcut().label()
                    ),
                    false,
                ) {
                    self.recorder.editor.begin()
                }
                continue;
            }
            let keycap = rect(x, y - 16., 98., 32.);
            ui.painter().rect(
                keycap,
                9,
                Color32::from_black_alpha(49),
                Stroke::new(1_f32, LINE),
                StrokeKind::Inside,
            );
            ui.painter().text(
                keycap.center(),
                Align2::CENTER_CENTER,
                *key,
                FontId::proportional(16.),
                WHITE,
            );
            text(ui, x + 118., y, *action, 18., MUTED);
        }
    }
    /// Library, clip and shortcut settings that really apply.
    #[cfg(windows)]
    fn real_settings(&mut self, ui: &mut Ui) {
        let (dx, _) = extra(ui);
        let Some(lib) = &mut self.shelf else {
            return;
        };
        let on = |v: bool| if v { "On" } else { "Off" };
        let smart = lib.details.smart;
        if row(ui, 63., 220., "Smart Titles", on(smart)) && !lib.details.set_smart(!smart) {
            self.notice = "Smart Titles changed for this session only".into();
        }
        let status = lib.details.status();
        let hint = if status.is_empty() {
            "Names clips on this PC".into()
        } else {
            status
        };
        text(ui, 480., 239., hint, 15., MUTED);
        const LIMITS: [Option<u32>; 6] =
            [None, Some(500), Some(250), Some(100), Some(50), Some(25)];
        let limit = self.pending_limit.unwrap_or(lib.limit);
        let label = limit.map_or("No limit".into(), |gb| format!("{gb} GB"));
        let used = lib.used();
        if row(ui, 63., 268., "Clip storage", label) {
            let at = LIMITS.iter().position(|l| *l == limit).unwrap_or(0);
            let next = LIMITS[(at + 1) % LIMITS.len()];
            // A limit that would move clips right now waits for a second yes.
            if next.is_some_and(|gb| f64::from(gb) < used) {
                self.pending_limit = Some(next);
            } else {
                self.pending_limit = None;
                lib.set_limit(ui.ctx(), next);
            }
        }
        if let Some(Some(gb)) = self.pending_limit {
            let over = used - f64::from(gb);
            if button(
                ui,
                rect(478., 268., 186., 38.),
                format!("Recycle {over:.1} GB"),
                true,
            ) {
                self.pending_limit = None;
                lib.set_limit(ui.ctx(), Some(gb));
            }
        } else {
            let hint = if limit.is_some() {
                format!("{used:.1} GB · Oldest are recycled")
            } else {
                format!("{used:.1} GB used")
            };
            text(ui, 480., 287., hint, 15., MUTED);
        }
        let extras = &mut self.recorder.extras;
        let before = extras.clone();
        if row(ui, 63., 316., "Clip sounds", on(extras.chime)) {
            extras.chime = !extras.chime;
        }
        text(ui, 480., 335., "Heard on save and record", 15., MUTED);
        let length = format!("{} seconds", extras.short);
        if row(ui, 63., 364., "Short clip", length) {
            extras.longer();
        }
        text(ui, 480., 383., "Saved by its own shortcut", 15., MUTED);
        if *extras != before && !extras.save() {
            self.notice = "Clip settings apply to this session only".into();
        }
        let active = self.recorder.active;
        let folder = lib.root.clone();
        let care = self.care.as_ref().map(|(task, job)| (*task, job.report()));
        text(ui, 63., 431., "This PC", 18., MUTED);
        for (i, (label, task)) in [
            ("Check", "check"),
            ("Report", "report"),
            ("Back up", "backup"),
            ("Restore", "restore"),
        ]
        .into_iter()
        .enumerate()
        {
            let sure =
                task == "restore" && self.restore_sure.is_some_and(|t| t.elapsed().as_secs() < 5);
            let label = if sure { "Sure?" } else { label };
            let r = rect(216. + i as f32 * 113., 412., 107., 38.);
            if button(ui, r, label, sure)
                && care.as_ref().is_none_or(|(_, (_, code))| code.is_some())
            {
                if task == "restore" && !sure {
                    self.restore_sure = Some(Instant::now());
                    continue;
                }
                self.restore_sure = None;
                let args = vec![task.into(), folder.clone().into()];
                let message = "Working…".into();
                let job =
                    join::Job::launch(ui.ctx(), "lab/care.py", args, vec![], message, |code| {
                        match code {
                            0 => "",
                            2 => "No backup found",
                            4 => "Could not write to the clip folder",
                            _ => "Did not finish",
                        }
                    });
                self.care = Some((task, job));
            }
        }
        let x = 710. + dx * 0.5;
        text(ui, x, 239., "Shortcuts", 19., WHITE);
        let hint = if active {
            "Stop capture to change"
        } else {
            "Work in every game"
        };
        right(ui, x + 560., 239., hint, 15., MUTED);
        for slot in 0..6 {
            let y = 260. + slot as f32 * 43.;
            let (name, key) = if slot == 0 {
                ("Save clip", Some(self.recorder.hotkey))
            } else {
                (
                    extras::ACTIONS[slot - 1].0,
                    self.recorder.extras.keys[slot - 1],
                )
            };
            text(ui, x, y + 20., name, 17., MUTED);
            let label = key.map_or("Not set".into(), |k| k.label());
            let hit = ui
                .add_enabled_ui(!active, |ui| {
                    button(ui, rect(x + 330., y, 230., 38.), label, false)
                })
                .inner;
            if hit {
                self.recorder.editor.begin_for(slot);
            }
        }
        let line = match care {
            Some((task, (_, Some(0)))) => match task {
                "check" => "This PC is ready to capture".into(),
                "report" => "Report saved in “Vesper backups” in your clip folder".into(),
                "backup" => "Settings saved in “Vesper backups” in your clip folder".into(),
                _ => "Settings restored. Quit and open Vesper again.".into(),
            },
            Some(("check", (_, Some(5)))) => {
                "Something needs attention. Report has the details.".into()
            }
            Some((_, (message, _))) => message,
            None if active => "Clip sounds and length change with the next capture.".into(),
            None => "Ctrl 1–5  Tabs   ·   Esc  Close   ·   F11  Fullscreen   ·   Tab  Focus".into(),
        };
        text(ui, x, 534., line, 15., MUTED);
    }
    /// The real Library and Studio, instead of the demo.
    fn has_library(&self) -> bool {
        #[cfg(windows)]
        return self.shelf.is_some();
        #[cfg(not(windows))]
        false
    }
    fn quit_demo(&mut self, ctx: &Context) {
        #[cfg(windows)]
        self.recorder.command(true);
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
                let warning = if self.window_active() {
                    "Quitting stops window capture and any live stream, and discards unsaved history. Saved MP4 files stay on disk."
                } else {
                    "Quitting stops the simulated recording and clears all demo clips, edits and queued samples."
                };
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
        let dx = ui.max_rect().width() - 1400.;
        let dy = ui.max_rect().height() - 860.;
        text(
            ui,
            32.,
            43.,
            format!("{:?}   /   Overlay editor", d.output),
            26.,
            WHITE,
        );
        if button(ui, rect(1032. + dx, 20., 148., 46.), "Cancel", false) {
            self.draft = None;
            self.notice.clear();
            return;
        }
        if button(ui, rect(1195. + dx, 20., 175., 46.), "Apply", true) {
            match self.demo.apply(d) {
                Ok(()) => {
                    self.draft = None;
                    self.notice = "Demo layout applied".into();
                    return;
                }
                Err(e) => self.notice = e.into(),
            }
        }
        let space = rect(25., 89., 1024. + dx, 576. + dy);
        let width = space.width().min(space.height() * 16. / 9.);
        let r = Rect::from_center_size(space.center(), vec2(width, width * 9. / 16.));
        media_slot(ui, r);
        ui.painter().rect_stroke(
            r.shrink(27.),
            3,
            Stroke::new(1_f32, Color32::from_white_alpha(110)),
            StrokeKind::Inside,
        );
        let cam = camera(ui, r, d.scene, self.demo.camera_connected);
        panel(ui, rect(1070. + dx, 89., 305., 576. + dy));
        text(ui, 1094. + dx, 135., "Layers", 25., WHITE);
        text(ui, 1094. + dx, 193., "Game   ·   Locked", 18., MUTED);
        let s = &mut d.scene;
        if button(
            ui,
            rect(1094. + dx, 238., 256., 45.),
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
            text(ui, 1094. + dx, 337., "Size", 18., MUTED);
            ui.spacing_mut().slider_width = 244.;
            ui.put(
                rect(1094. + dx, 359., 247., 40.),
                Slider::new(&mut s.size, 0.12..=0.45).show_value(false),
            );
            s.x = s.x.clamp(0., 1. - s.size);
            s.y = s.y.clamp(0., 1. - s.size);
            text(
                ui,
                1094. + dx,
                449.,
                format!("X  {:.0}%      Y  {:.0}%", s.x * 100., s.y * 100.),
                18.,
                WHITE,
            );
            if !self.demo.camera_connected {
                text(
                    ui,
                    1094. + dx,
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
            718. + dy,
            "Drag the camera or use arrow keys. Escape discards changes.",
            20.,
            MUTED,
        );
        text(ui, 32., 771. + dy, &self.notice, 20., WHITE);
        text(ui, 32., 824. + dy, "DEMO    /    Private draft", 18., MUTED);
        self.draft = Some(d);
    }
    fn screenshots(&mut self, ctx: &Context) {
        #[cfg(windows)]
        if self.reel.is_some() {
            return;
        }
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
        } else if ctx.cumulative_pass_nr() > 2 && glass::picture_status(ctx) != glass::LOADING {
            ctx.send_viewport_cmd(ViewportCommand::Screenshot(Default::default()));
            self.pending = true;
        }
        ctx.request_repaint();
    }
}
impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        #[cfg(windows)]
        if let Some(lib) = &mut self.shelf {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(handle) = _frame.window_handle()
                && let RawWindowHandle::Win32(win) = handle.as_raw()
            {
                lib.owner = win.hwnd.get() as usize;
            }
        }
        if self.quit || ctx.input(|i| i.viewport().minimized.unwrap_or(false)) {
            #[cfg(windows)]
            self.recorder.hide_preview();
            #[cfg(windows)]
            self.live_scene.stop();
            #[cfg(windows)]
            {
                if let Some(lib) = &mut self.shelf {
                    lib.sleep();
                    self.desk.close();
                    // Exports go on while the window is minimised.
                    let busy = self.recorder.playing();
                    self.desk.queue.tick(ctx, busy);
                    lib.study(ctx, busy);
                }
                if let Some(screen) = &mut self.cinema {
                    screen.release();
                }
                self.measure_switches(ctx);
            }
            self.last = Instant::now();
            return;
        }
        #[cfg(windows)]
        if let Some(lib) = &mut self.shelf {
            lib.wake();
        }
        #[cfg(windows)]
        if let Some(count) = &mut self.draws {
            *count += 1;
            tray::report_draws(_frame, *count);
        }
        let full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        #[cfg(windows)]
        let watching =
            self.recorder.preview_full || self.shelf.as_ref().is_some_and(|s| s.player.is_some());
        #[cfg(not(windows))]
        let watching = false;
        #[cfg(windows)]
        {
            let rounded = !full && !ctx.input(|i| i.viewport().maximized.unwrap_or(false));
            if self.rounded != Some(rounded) {
                chrome::corners(_frame, rounded);
                self.rounded = Some(rounded);
            }
        }
        if self.review.is_none()
            && !watching
            && !self.binding()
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
            if self.density.fit(ctx, self.ui_scale.factor(ctx)) {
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
        optics::Frame::begin(ctx, self.glass_program, self.glass_quality);
        #[cfg(windows)]
        self.project(_frame);
        #[cfg(windows)]
        if self.reel.is_some() {
            self.render_clip(ctx);
            return;
        }
        self.draw(ctx);
    }

    #[cfg(windows)]
    fn raw_input_hook(&mut self, _ctx: &Context, input: &mut RawInput) {
        if let Some(reel) = &mut self.reel {
            reel.point(input);
        }
    }

    #[cfg(windows)]
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Some(lib) = &mut self.shelf {
            lib.player = None;
        }
        #[cfg(windows)]
        if let (Some(gl), Some(program)) = (_gl, self.glass_program.take()) {
            program.destroy(gl);
        }
        self.desk.close();
        self.live_scene.stop();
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
    /// Bring the open clip's newest frame into the app's textures.
    #[cfg(windows)]
    fn project(&mut self, frame: &mut eframe::Frame) {
        let Some(lib) = &mut self.shelf else {
            return;
        };
        let editing = self.tab == 3;
        let movie = if editing {
            &mut self.desk.movie
        } else {
            &mut lib.player
        };
        let Some(movie) = movie else {
            if let Some(screen) = &mut self.cinema {
                screen.release();
            }
            return;
        };
        if self.cinema.is_none() {
            self.cinema = cinema::Screen::new(frame);
        }
        if let Some(screen) = &mut self.cinema {
            screen.editing = editing;
            if editing {
                screen.grade(&self.desk.shown);
            }
        }
        movie.advance(self.cinema.as_mut());
        if movie.failed() && editing {
            self.desk.fail();
        } else if movie.failed() {
            lib.player = None;
            lib.error = library::UNPLAYABLE.into();
        }
    }
    fn draw(&mut self, ctx: &Context) {
        #[cfg(windows)]
        self.recorder.tick(
            ctx,
            self.tab == 2 && !self.settings && !self.confirm_stop && !self.recorder.controls,
            self.shelf.as_ref().map_or(0, |lib| lib.owner),
        );
        #[cfg(windows)]
        if self.shelf.is_some() {
            if let Some(path) = self.recorder.play.take() {
                self.go(1);
                self.shelf.as_mut().unwrap().open(path);
            }
            if let Some(path) = self.recorder.latest_path()
                && let Some(lib) = &mut self.shelf
                && lib.latest.as_ref() != Some(&path)
            {
                lib.saved(ctx, path);
                self.query.clear();
                self.favorite_only = false;
            }
        }
        #[cfg(windows)]
        {
            let real = self.shelf.is_some();
            self.workspace.desk = real;
            let visible = real
                && self.tab == 3
                && !self.settings
                && self.draft.is_none()
                && !self.workspace.editing();
            self.desk.tick(ctx, visible);
            if let Some(lib) = &mut self.shelf {
                if self.review.is_none() {
                    self.live_scene.air.tick(ctx, self.recorder.session());
                }
                let busy = self.recorder.playing();
                self.desk.queue.tick(ctx, busy);
                lib.study(ctx, busy);
            }
        }
        #[cfg(windows)]
        if self.recorder.preview_full {
            let owner = self.shelf.as_ref().map_or(0, |lib| lib.owner);
            self.recorder.immersive(ctx, owner);
            return;
        }
        #[cfg(windows)]
        if let Some(movie) = self.shelf.as_mut().and_then(|s| s.player.as_mut())
            && movie.fullscreen
        {
            movie.immersive(ctx);
            return;
        }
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
        if !self.binding() && !self.confirm_stop && ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.workspace.cancel();
            #[cfg(windows)]
            if self.tab == 4 {
                self.live_scene.leave();
            }
            self.draft = None;
            self.settings = false;
            #[cfg(windows)]
            {
                self.recorder.open = false;
                self.recorder.mixer.open = false;
                self.recorder.framing_draft = None;
            }
            self.notice.clear();
        }
        if !self.binding()
            && !self.confirm_stop
            && !self.window_active()
            && ctx.input(|i| {
                i.events.iter().any(|e| {
                    matches!(e, Event::Key { key, modifiers, pressed: true, repeat: false, .. }
                        if hotkey::Hotkey::parse(*key, *modifiers) == Some(self.shortcut()))
                })
            })
        {
            self.save()
        }
        if !self.binding() && self.draft.is_none() && !self.confirm_stop {
            for (j, key) in [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5]
                .into_iter()
                .enumerate()
            {
                if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, key)) {
                    self.go(j);
                }
            }
        }
        #[cfg(windows)]
        let demo_visible = self.shelf.is_none();
        #[cfg(not(windows))]
        let demo_visible = true;
        if demo_visible
            && self.demo.enabled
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
                self.workspace.paper(ui);
                let screen = ctx.input(chrome::content);
                let (size, scale) = density::canvas(screen.size(), self.ui_scale.factor(ctx));
                let offset = screen.center().to_vec2() - 0.5 * size * scale;
                let layer = LayerId::new(Order::Middle, Id::new("shell"));
                ctx.set_transform_layer(layer, emath::TSTransform::new(offset, scale));
                let design = Rect::from_min_size(Pos2::ZERO, size);
                let mut shell = ui.new_child(UiBuilder::new().layer_id(layer).max_rect(design));
                shell.set_clip_rect(design);
                let time = ctx.input(|i| i.time);
                #[cfg(windows)]
                let moving = self.reel.as_ref().is_some_and(|r| r.is_switching());
                #[cfg(not(windows))]
                let moving = false;
                let animated = (self.review.is_none() || moving)
                    && shell.style().animation_time > 0.
                    && !optics::Frame::get(ctx).light;
                let editing = self.draft.is_some();
                if !editing {
                    accessible_layer(ctx, layer, "header", || self.header(&mut shell, time));
                }
                #[cfg(windows)]
                if self.tab != 4
                    || self.settings
                    || editing
                    || self.workspace.editing()
                    || self.confirm_stop
                {
                    self.live_scene.stop();
                }
                #[cfg(windows)]
                let watching =
                    self.tab == 1 && self.shelf.as_ref().is_some_and(|lib| lib.player.is_some());
                #[cfg(not(windows))]
                let watching = false;
                let page = if self.workspace.editing() {
                    motion::Page::Customise(self.tab)
                } else if watching && !self.settings {
                    motion::Page::Player
                } else if editing {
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
                    Rect::from_x_y_ranges(design.x_range(), 80.0..=size.y - 58.)
                };
                let mut content = shell.new_child(
                    UiBuilder::new()
                        .id_salt(("body", self.tab, self.settings, editing))
                        .layer_id(body)
                        .max_rect(page_rect),
                );
                content.set_clip_rect(page_rect);
                #[cfg(windows)]
                let picker = self.tab == 2
                    && (self.recorder.open
                        || self.recorder.mixer.open
                        || self.recorder.framing_draft.is_some());
                #[cfg(not(windows))]
                let picker = false;
                self.workspace.prepare(
                    &content,
                    self.tab,
                    !editing && !picker && !self.settings && !self.workspace.editing(),
                );
                self.motion
                    .begin(&mut content, page, self.tab, time, animated);
                accessible_layer(ctx, body, "content", || {
                    let ui = &mut content;
                    if let Some(d) = self.draft {
                        self.editor(ui, d);
                    } else if self.workspace.editing() {
                        self.workspace.editor(ui, self.tab);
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
                chrome::show(ui, screen);
            });
        #[cfg(windows)]
        if let Some(lib) = &mut self.shelf
            && (self.tab != 1
                || self.settings
                || self.draft.is_some()
                || self.confirm_stop
                || self.recorder.controls)
        {
            lib.player = None;
        }
        #[cfg(windows)]
        if self.tab != 2
            || self.settings
            || self.draft.is_some()
            || self.recorder.controls
            || self.recorder.editor.open
            || self.confirm_stop
        {
            self.recorder.hide_preview();
        }
        // Wait for the page transition, which still paints the old thumbnails.
        #[cfg(windows)]
        if self.tab > 1
            && self.motion.settled(ctx.input(|i| i.time))
            && let Some(lib) = &mut self.shelf
        {
            lib.unload_images();
        }
        glass::tidy(ctx);
        if self.confirm_stop {
            self.stop_dialog(ctx);
        }
        #[cfg(windows)]
        if self.recorder.editor.open && !self.confirm_stop {
            self.recorder
                .editor
                .show(ctx, &mut self.recorder.hotkey, &mut self.recorder.extras);
        }
        #[cfg(windows)]
        if self.recorder.controls && !self.confirm_stop {
            self.recorder.dialog(ctx);
        }
    }
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(windows)]
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--watch-games")) {
        let number = |i| std::env::args().nth(i).and_then(|v| v.parse::<u32>().ok());
        if let Some(parent) = number(2) {
            let lighter = match std::env::var("VESPER_PRIORITY").as_deref() {
                Ok("game") => Some(true),
                Ok("standard") => Some(false),
                _ => None,
            };
            detect::watch(parent, lighter);
        }
        return Ok(());
    }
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
            .with_decorations(false)
            .with_inner_size(if std::env::var_os("VESPER_REVIEW_CLIP").is_some() {
                [1600., 900.]
            } else {
                [1400., 860. + chrome::HEIGHT]
            })
            .with_min_inner_size([960., 590. + chrome::HEIGHT]),
        ..Default::default()
    };
    eframe::run_native(
        "Vesper",
        options,
        Box::new(move |cc| {
            let mut app = App::new(&cc.egui_ctx);
            app.glass_program = cc.gl.as_deref().and_then(|gl| {
                optics::Program::create(gl)
                    .inspect_err(|err| eprintln!("Glass shader: {err}"))
                    .ok()
            });
            #[cfg(windows)]
            if app.review.is_some()
                && let Some(clip) = std::env::var_os("VESPER_REVIEW_CLIP")
            {
                let mut library = library::Library::load();
                library.player = player::Player::open(clip.into());
                app.shelf = Some(library);
                app.go(1);
                app.reel = Some(reel::Reel::default());
            }
            #[cfg(windows)]
            if app.review.is_some() && std::env::var_os("VESPER_REVIEW_CYCLE").is_some() {
                app.shelf = Some(library::Library::load());
                app.go(0);
                app.reel = Some(reel::Reel::switching());
                cc.egui_ctx.style_mut(|s| s.animation_time = 0.155);
            }
            #[cfg(windows)]
            let program = app.glass_program;
            #[cfg(windows)]
            if let Some(session) = session {
                let mut app = app.restore(&session.data, session.started.elapsed())?;
                app.glass_program = program;
                let safe = tray::safe_mode();
                if safe {
                    app.glass_quality = optics::Quality::Light;
                    app.notice = "Safe mode · Most saved settings are not used".into();
                }
                if session.data.is_empty() && !session.measure && !safe {
                    app.glass_quality =
                        library::read(&library::settings().join("glass.json")).unwrap_or_default();
                    app.ui_scale = density::Scale::load();
                    app.recorder.hotkey = hotkey::Hotkey::load();
                    app.recorder.extras = extras::Extras::load();
                    app.recorder.profile = recorder::Profile::load();
                    app.recorder.priority = recorder::Priority::load();
                    app.recorder.automation = detect::Automation::load();
                    app.recorder.load_sounds();
                    app.recorder.mix = mixer::Mix::load();
                    app.recorder.layouts = framing::Layouts::load();
                }
                app.draws = session.measure.then_some(0);
                if !session.measure {
                    if !safe {
                        app.workspace = widgets::Workspace::load();
                        app.live_scene = live::Scene::load();
                    }
                    let mut library = library::Library::load();
                    app.recorder.destination = Some(library.root.clone());
                    library.latest = app.recorder.latest_path();
                    app.shelf = Some(library);
                    app.desk = studio::Studio::load(library::settings().join("studio"));
                }
                return Ok(Box::new(app));
            }
            Ok(Box::new(app))
        }),
    )?;
    Ok(())
}
