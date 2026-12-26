#![windows_subsystem = "windows"]
#[cfg(windows)]
mod advanced;
#[cfg(windows)]
mod air;
mod bloom;
mod chrome;
#[cfg(windows)]
mod cinema;
#[cfg(windows)]
mod clip_image;
#[cfg(windows)]
mod cost;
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
#[cfg(windows)]
mod hardware;
mod hotkey;
#[cfg(test)]
mod hover_tests;
mod icons;
mod inputs;
#[cfg(windows)]
mod join;
#[cfg(test)]
mod keyboard_tests;
#[cfg(windows)]
mod layers;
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
#[cfg(windows)]
mod news;
mod optics;
#[cfg(windows)]
mod overlay;
mod paper;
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
mod settings;
#[cfg(windows)]
mod setup;
mod sfx;
#[cfg(windows)]
mod strip;
#[cfg(windows)]
mod studio;
#[cfg(test)]
mod tests;
#[cfg(windows)]
mod tour;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
mod tune;
#[cfg(windows)]
mod update;
#[cfg(test)]
mod walkthrough_tests;
#[cfg(windows)]
mod webcam;
mod widgets;
#[cfg(windows)]
mod work;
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
    if response.clicked() {
        bloom::pressed(ui, r);
    }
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
        // The cog turns as Settings comes out of it.
        let turn = 2.36 * active + 0.3 * hover;
        icons::gear(p, r.left_center() + vec2(23., 0.), WHITE, turn);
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
    /// The same for a clip that is watched before it is added in Studio, so
    /// the picture of the open one stays.
    #[cfg(windows)]
    #[serde(skip)]
    aside: Option<cinema::Screen>,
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
    /// The open section of Settings, and when it was opened.
    #[serde(default)]
    section: usize,
    #[serde(skip)]
    section_since: f64,
    #[cfg(windows)]
    #[serde(skip)]
    webcams: Option<settings::Webcams>,
    #[cfg(windows)]
    #[serde(skip)]
    updates: update::Updates,
    /// Only while it runs.
    #[cfg(windows)]
    #[serde(skip)]
    tour: Option<Box<tour::Tour>>,
    /// The suggested settings, while they are shown or on their way.
    #[cfg(windows)]
    #[serde(skip)]
    hardware: Option<hardware::Setup>,
    /// Nobody was asked about them yet.
    #[cfg(windows)]
    #[serde(skip)]
    fresh_pc: bool,
    /// Whether Vesper starts with Windows, and when that was read.
    #[serde(skip)]
    starts: Option<(bool, f64)>,
    #[cfg(windows)]
    #[serde(skip)]
    cost: cost::Cost,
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
    #[serde(skip, default = "Instant::now")]
    drawn: Instant,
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
    /// The saved choices of a new session.
    #[cfg(windows)]
    fn load_saved(&mut self) {
        self.glass_quality =
            library::read(&library::settings().join("glass.json")).unwrap_or_default();
        self.ui_scale = density::Scale::load();
        let recorder = &mut self.recorder;
        recorder.hotkey = hotkey::Hotkey::load();
        recorder.extras = extras::Extras::load();
        recorder.profile = recorder::Profile::load();
        recorder.priority = recorder::Priority::load();
        recorder.automation = detect::Automation::load();
        recorder.load_sounds();
        recorder.mix = mixer::Mix::load();
        recorder.advanced = advanced::Advanced::load();
        recorder.layouts = framing::Layouts::load();
    }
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
            aside: None,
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
            section: 0,
            #[cfg(windows)]
            webcams: None,
            #[cfg(windows)]
            updates: Default::default(),
            #[cfg(windows)]
            tour: None,
            #[cfg(windows)]
            hardware: None,
            #[cfg(windows)]
            fresh_pc: false,
            section_since: 0.,
            starts: None,
            #[cfg(windows)]
            cost: cost::Cost::default(),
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
            drawn: Instant::now(),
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
        #[cfg(windows)]
        let showing = self.recorder.showing();
        #[cfg(not(windows))]
        let showing = String::new();
        let label = if let Some(badge) = &badge {
            badge.as_str()
        } else if self.window_active() {
            showing.as_str()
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
        let indicator = if self.posed()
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
                if self.tab == 3
                    && self.desk.movie.is_some()
                    && shelf.player.is_none()
                    && !self.settings
                {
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
            let parts = widgets::home(dx, dy);
            if lib.recent(ui, parts) {
                self.go(1);
                return;
            }
            let [_, side, below] = parts;
            // Wider than high: three columns instead of one.
            let wide = side.width() > side.height() * 2.;
            {
                let mut zone = widgets::section(ui, 1);
                let ui = &mut zone;
                panel(ui, side);
                let column = |i: f32| side.left() + 28. + i * (side.width() - 460.) * 0.5;
                text(
                    ui,
                    column(0.),
                    side.top() + 42.,
                    "Instant replay",
                    28.,
                    WHITE,
                );
                right(
                    ui,
                    column(0.) + 402.,
                    side.top() + 42.,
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
                let name = self.name().to_owned();
                let name = if name.is_empty() { "None yet" } else { &name };
                let game = if wide {
                    side.top() + 100.
                } else {
                    171. + growth * 0.15
                };
                if row(ui, column(0.), game, "Game", name) {
                    self.source();
                }
                let sound = self.recorder.audio_label();
                for (i, (label, value)) in [
                    (
                        "Quality",
                        format!(
                            "{}    ·    {} fps",
                            self.recorder.profile.name(),
                            self.recorder.profile.fps
                        )
                        .as_str(),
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
                    let (x, y) = if wide {
                        (column(1.), side.top() + 42. + i as f32 * 40.)
                    } else {
                        let y = 245. + i as f32 * 54.;
                        (column(0.), y + growth * (0.35 + 0.2 * i as f32))
                    };
                    text(ui, x, y, label, 18., MUTED);
                    right(ui, x + 402., y, value, 19., WHITE);
                }
                let (last, bottom) = if wide {
                    (column(2.), side.bottom() - 3.)
                } else {
                    (column(0.), side.bottom())
                };
                let primary = rect(last, bottom - 150., 404., 57.);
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
                    rect(last, bottom - 74., 404., 49.),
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
                text(ui, 28., below.top() + 24., "Recent clips", 27., WHITE);
                if button(
                    ui,
                    rect(below.right() - 190., below.top() + 4., 188., 42.),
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
        if let Some(lib) = &mut self.shelf {
            if let Some((path, title)) = lib.small_copy.take() {
                let game = lib.game_of(&path);
                self.desk.root.clone_from(&lib.root);
                self.desk.small_copy(ui.ctx(), path, title, game);
            }
            lib.small_state = self.desk.sending(ui.ctx()).into();
        }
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
                self.desk.saves_inputs = self.recorder.extras.inputs;
            }
            return;
        }
        #[cfg(windows)]
        if let Some(files) = self.shelf.as_mut().and_then(|l| l.together.take()) {
            self.go(3);
            self.desk.start_with(ui.ctx(), files);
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
        if let Some(lib) = &mut self.shelf {
            let asking = self.desk.sure.is_some() || self.desk.naming.is_some();
            let blocked = self.confirm_stop || self.recorder.controls || asking;
            self.desk.owner = lib.owner;
            self.desk.root.clone_from(&lib.root);
            let dropped: Vec<_> = ui.input(|i| {
                let files = i.raw.dropped_files.iter();
                files.filter_map(|f| f.path.clone()).collect()
            });
            if !dropped.is_empty() && !blocked {
                self.desk.choosing = None;
                lib.player = None;
                self.desk.receive_files(ui.ctx(), dropped);
            }
            if let Some(chooser) = &mut self.desk.choosing {
                match lib.choose_clips(ui, chooser, blocked) {
                    library::Verdict::Waiting => {}
                    library::Verdict::Cancelled => self.desk.choosing = None,
                    library::Verdict::Chosen(files) => {
                        self.desk.choosing = None;
                        self.desk.gather(ui.ctx(), files);
                    }
                }
                return;
            }
            if let Some(movie) = &self.desk.movie {
                self.desk.game = lib.game_of(&strip::first(&movie.path));
            }
            let away = self.desk.show(ui, &lib.root, blocked);
            if let Some(save) = self.desk.asked.take() {
                // An export takes much of the graphics card.
                match lib.details.game_open() {
                    Some(game) => self.desk.sure = Some((save, game)),
                    None => self.desk.export(&lib.root, save, false),
                }
            }
            // Files held over the window.
            if !blocked && ui.input(|i| !i.raw.hovered_files.is_empty()) {
                let area = ui.max_rect().shrink2(vec2(24., 86.));
                let p = ui.painter();
                p.rect_filled(area, 24, Color32::from_black_alpha(190));
                let edge = Stroke::new(2_f32, Color32::from_white_alpha(150));
                p.rect_stroke(area.shrink(10.), 18, edge, StrokeKind::Inside);
                for (y, size, line) in [
                    (-16., 26., "Drop to add"),
                    (
                        20.,
                        17.,
                        "Videos go to the end. Sounds and pictures go over it.",
                    ),
                ] {
                    let at = area.center() + vec2(0., y);
                    p.text(
                        at,
                        Align2::CENTER_CENTER,
                        line,
                        FontId::proportional(size),
                        WHITE,
                    );
                }
            }
            if away {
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
        let away = bloom::dialog(ctx, "confirm-stop", |ui| {
            ui.set_width(385.);
            ui.label(
                RichText::new("Stop recording and quit?")
                    .size(23.)
                    .color(WHITE),
            );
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
                let cancel = ui.add_sized([175., 42.], keep);
                if ui.memory(|m| m.focused().is_none()) {
                    cancel.request_focus();
                }
                if cancel.clicked() {
                    self.confirm_stop = false;
                }
                let stop = Button::new(RichText::new("Stop and quit").size(17.))
                    .fill(Color32::from_gray(64))
                    .corner_radius(14);
                if ui.add_sized([198., 42.], stop).clicked() {
                    self.quit_demo(ctx);
                }
            });
        });
        if away {
            self.confirm_stop = false;
        }
    }
    /// Asks before an export while a game is open.
    #[cfg(windows)]
    fn export_dialog(&mut self, ctx: &Context) {
        let Some((save, game)) = self.desk.sure.clone() else {
            return;
        };
        let game = match recorder::short(&game, 30) {
            name if name.trim().is_empty() => "A game".into(),
            name => name,
        };
        // None while nothing is chosen, then whether to wait for the game.
        let mut chosen = None;
        let away = bloom::dialog(ctx, "confirm-export", |ui| {
            ui.set_width(430.);
            ui.label(
                RichText::new(format!("{game} is still open"))
                    .size(23.)
                    .color(WHITE),
            );
            ui.add_space(10.);
            let what = if save { "Saving" } else { "Exporting" };
            let words = format!(
                "{what} works your graphics card hard, so the game may stutter until it is done. \
                 Go ahead now, or let it start when you close the game?"
            );
            ui.label(RichText::new(words).size(16.).color(MUTED));
            ui.add_space(22.);
            ui.horizontal(|ui| {
                let now = if save { "Save now" } else { "Export now" };
                let now = Button::new(RichText::new(now).size(17.))
                    .fill(Color32::from_gray(64))
                    .corner_radius(14);
                let now = ui.add_sized([140., 42.], now);
                if ui.memory(|m| m.focused().is_none()) {
                    now.request_focus();
                }
                let later =
                    Button::new(RichText::new("After the game").size(17.)).corner_radius(14);
                let later = ui.add_sized([160., 42.], later);
                let no = Button::new(RichText::new("Cancel").size(17.)).corner_radius(14);
                let no = ui.add_sized([104., 42.], no);
                if now.clicked() {
                    chosen = Some(Some(false));
                } else if later.clicked() {
                    chosen = Some(Some(true));
                } else if no.clicked() {
                    chosen = Some(None);
                }
            });
        });
        if away || chosen.is_some() {
            self.desk.sure = None;
        }
        if let (Some(Some(later)), Some(lib)) = (chosen, &self.shelf) {
            self.desk.export(&lib.root, save, later);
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
#[cfg(windows)]
impl App {
    /// See what this PC can do, in the background.
    pub fn look_at_pc(&mut self, ctx: &Context, asked: bool) {
        let clips = self.shelf.as_ref().map(|lib| lib.root.clone());
        let clips = clips.unwrap_or_else(library::root);
        self.hardware = Some(hardware::Setup::start(ctx, clips, asked));
    }
    pub fn choice(&self) -> hardware::Choice {
        hardware::Choice {
            profile: self.recorder.profile,
            advanced: self.recorder.advanced,
            priority: self.recorder.priority,
            glass: self.glass_quality,
            limit: self.shelf.as_ref().and_then(|lib| lib.limit),
            used: self
                .shelf
                .as_ref()
                .map_or(0, |lib| lib.used().ceil() as u32),
        }
    }
    /// Only called with what someone agreed to.
    pub fn choose(&mut self, ctx: &Context, new: hardware::Choice) {
        let old = self.choice();
        let saves = self.saves();
        self.recorder.adopt(new.profile);
        if new.advanced != old.advanced {
            self.recorder.advanced = new.advanced;
            if saves && !new.advanced.store() {
                self.notice = "Some settings could not be saved".into();
            }
        }
        if new.priority != old.priority {
            self.recorder.prefer(new.priority);
        }
        if new.glass != old.glass {
            self.glass_quality = new.glass;
            if saves {
                let _ = library::store(&library::settings().join("glass.json"), &new.glass);
            }
        }
        if new.limit != old.limit
            && let Some(lib) = &mut self.shelf
        {
            lib.set_limit(ctx, new.limit);
        }
        self.notice = if self.recorder.active {
            "Set. They count from the next start of capture".into()
        } else {
            "Set for this PC".into()
        };
    }
}
/// Draw again after this long. Egui wakes the length of a frame early, which
/// would be too soon for whatever waits, and would then ask again and again.
fn draw_after(ctx: &Context, wait: Duration) {
    let early = Duration::from_secs_f32(ctx.input(|i| i.predicted_dt));
    ctx.request_repaint_after(wait + early);
}
/// Windows does not hold up a covered window, which then draws an animation
/// as fast as it can.
const QUICKEST: Duration = Duration::from_millis(3);

impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        if let Some(rest) = QUICKEST.checked_sub(self.drawn.elapsed())
            && self.review.is_none()
        {
            std::thread::sleep(rest);
        }
        self.drawn = Instant::now();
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
                    self.desk.exports(ctx, lib);
                    let busy = self.recorder.playing();
                    lib.study(ctx, busy);
                }
                for screen in [&mut self.cinema, &mut self.aside].into_iter().flatten() {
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
            tray::report_draws(_frame, *count, self.tab);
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
        let filling = std::env::var_os("VESPER_REVIEW_FULLSCREEN").is_some();
        // Renders for a pretended display density keep that density.
        let pretended = matches!(
            std::env::var("VESPER_REVIEW_SCALE").as_deref(),
            Ok("125" | "150")
        );
        if self.review.is_none() || filling || !pretended {
            if filling && self.review.is_some() && !full {
                ctx.send_viewport_cmd(ViewportCommand::Fullscreen(true));
                ctx.request_repaint();
                if self.start.elapsed() > Duration::from_secs(5) {
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
                return;
            }
            #[cfg(windows)]
            let cinema = !self.recorder.preview_full
                && (self.shelf.as_ref())
                    .and_then(|s| s.player.as_ref())
                    .is_some_and(|movie| movie.fullscreen);
            #[cfg(not(windows))]
            let cinema = false;
            let changed = if cinema {
                self.density.cinema(ctx)
            } else {
                self.density.fit(ctx, self.ui_scale.factor(ctx))
            };
            if changed {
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
        #[cfg(windows)]
        if let Some(lib) = &mut self.shelf {
            lib.hand_over(ctx);
        }
    }

    #[cfg(windows)]
    fn raw_input_hook(&mut self, _ctx: &Context, input: &mut RawInput) {
        if let Some(reel) = &mut self.reel {
            reel.point(input);
        }
        if let Some(lib) = &mut self.shelf {
            lib.let_go(input);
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
        let aside = self.tab == 3 && lib.player.is_some();
        let editing = self.tab == 3 && !aside;
        let cinema = if aside {
            &mut self.aside
        } else {
            if let Some(screen) = &mut self.aside {
                screen.release();
            }
            &mut self.cinema
        };
        let movie = if editing {
            &mut self.desk.movie
        } else {
            &mut lib.player
        };
        let Some(movie) = movie else {
            if let Some(screen) = cinema {
                screen.release();
            }
            return;
        };
        if cinema.is_none() {
            *cinema = cinema::Screen::new(frame);
        }
        if let Some(screen) = cinema {
            screen.editing = editing;
            if editing {
                screen.grade(&self.desk.shown);
            }
        }
        movie.advance(cinema.as_mut());
        let failed = movie.failed();
        if editing {
            self.desk.warm();
        }
        if failed && editing {
            self.desk.fail();
        } else if failed {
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
            let frames = self.recorder.extras.frames;
            player::FRAMES.store(frames, std::sync::atomic::Ordering::Relaxed);
            self.desk.tick(ctx, visible);
            if let Some(lib) = &mut self.shelf {
                if self.review.is_none() {
                    self.live_scene.air.tick(ctx, self.recorder.session());
                }
                self.desk.exports(ctx, lib);
                let busy = self.recorder.playing();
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
        #[cfg(windows)]
        let touring = self.tour.is_some();
        #[cfg(not(windows))]
        let touring = false;
        if !self.binding()
            && !self.confirm_stop
            && !touring
            && ctx.input(|i| i.key_pressed(Key::Escape))
        {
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
        if !self.binding() && self.draft.is_none() && !self.confirm_stop && !touring {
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
                let animated = !self.posed()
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
                // Settings comes out of a button in the header.
                content.set_clip_rect(if page == motion::Page::Settings {
                    design
                } else {
                    page_rect
                });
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
                    self.motion.fold(&shell, time);
                }
                if !editing {
                    accessible_layer(ctx, layer, "footer", || self.footer(&mut shell));
                }
                chrome::show(ui, screen);
                #[cfg(windows)]
                if self.tour.is_some() {
                    tour::draw(self, ctx, emath::TSTransform::new(offset, scale), size);
                } else if self.hardware.is_some() {
                    hardware::draw(self, ctx, emath::TSTransform::new(offset, scale), size);
                } else if self.fresh_pc && self.saves() {
                    // Once, after the tour or an update.
                    self.fresh_pc = false;
                    self.look_at_pc(ctx, false);
                }
            });
        #[cfg(windows)]
        if let Some(lib) = &mut self.shelf
            && (self.tab != 1 && (self.tab != 3 || self.desk.choosing.is_none())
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
            && (self.tab != 3 || self.desk.choosing.is_none())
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
        if self.desk.sure.is_some() && !self.confirm_stop {
            self.export_dialog(ctx);
        }
        #[cfg(windows)]
        if self.desk.naming.is_some() && !self.confirm_stop {
            self.desk.name_dialog(ctx);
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
        bloom::ghosts(ctx);
    }
    /// Renders are taken from still pages, except when motion itself is reviewed.
    fn posed(&self) -> bool {
        #[cfg(windows)]
        let moving = self.reel.as_ref().is_some_and(|r| r.is_moving());
        #[cfg(not(windows))]
        let moving = false;
        self.review.is_some() && !moving
    }
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(windows)]
    {
        let args: Vec<_> = std::env::args_os().skip(1).collect();
        if args.first().is_some_and(|a| a == "--work")
            && let Some(name) = args.get(1).and_then(|a| a.to_str())
        {
            std::process::exit(work::main(name, &args[2..]));
        }
        if let Some(code) = setup::main(&args) {
            std::process::exit(code);
        }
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
                // `VESPER_REVIEW_SIZE=1280x720` renders in another window.
                let size = std::env::var("VESPER_REVIEW_SIZE").unwrap_or_default();
                let size = size.split_once('x').map(|(w, h)| [w.parse(), h.parse()]);
                match size {
                    Some([Ok(w), Ok(h)]) => [w, h],
                    _ => [1600., 900.],
                }
            } else {
                [1400., 860. + chrome::HEIGHT]
            })
            .with_min_inner_size([960., 590. + chrome::HEIGHT]),
        ..Default::default()
    };
    let ended = eframe::run_native(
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
                    app.load_saved();
                }
                let count = std::env::var_os("VESPER_COUNT_DRAWS").is_some();
                app.draws = (session.measure || count).then_some(0);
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
                    if !safe {
                        app.tour = tour::Tour::first();
                        app.fresh_pc = hardware::new_here();
                    }
                    if session.data.is_empty() && !safe && app.recorder.advanced.begin {
                        app.recorder.begin(false);
                    }
                }
                return Ok(Box::new(app));
            }
            Ok(Box::new(app))
        }),
    );
    #[cfg(windows)]
    join::settle();
    ended?;
    Ok(())
}
