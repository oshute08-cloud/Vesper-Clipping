//! The installer's window, in Vesper's own glass. See engine.rs for what it does.
mod engine;

use super::*;
use engine::{Package, Wish};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

const SIZE: Vec2 = vec2(900., 600.);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Page {
    Welcome,
    Options,
    Working,
    Done,
    Failed,
    Leave,
    Gone,
}
#[derive(Default)]
struct Work {
    part: f32,
    step: &'static str,
    result: Option<Result<(), String>>,
}
struct Setup {
    page: Page,
    before: Page,
    /// When this page came.
    since: f64,
    package: Option<Arc<Package>>,
    wish: Wish,
    /// The version that is there already.
    old: Option<String>,
    /// Where to remove Vesper from, and whether its settings go too.
    leaving: Option<PathBuf>,
    settings: bool,
    work: Arc<Mutex<Work>>,
    shown: f32,
    error: String,
    glass: Option<optics::Program>,
    owner: usize,
    rounded: bool,
    /// Started by Vesper itself: begins at once and opens it again.
    update: bool,
    /// Pictures of every page go here, for review.
    review: Option<(PathBuf, usize, bool)>,
}

/// Start as an installer or uninstaller when that is what was asked for.
/// Gives the exit code, or nothing for the normal app.
pub fn main(args: &[std::ffi::OsString]) -> Option<i32> {
    let has = |name: &str| args.iter().any(|a| a == name);
    let after = |name: &str| {
        let at = args.iter().position(|a| a == name)?;
        args.get(at + 1).map(PathBuf::from)
    };
    let say = |result: std::io::Result<()>| match result {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("{error}");
            1
        }
    };
    if args.first().is_some_and(|a| a == "--pack") {
        let (Some(from), Some(to)) = (args.get(1), args.get(2)) else {
            return Some(2);
        };
        return Some(say(engine::pack(from.as_ref(), to.as_ref())));
    }
    let package = Package::own();
    let review = after("--setup-review");
    let quiet = has("--quiet");
    if has("--uninstall") && review.is_none() && !quiet {
        return Some(say(engine::step_aside()));
    }
    let leaving = after("--uninstall-from").or_else(|| {
        let own = std::env::current_exe().ok()?;
        (has("--uninstall") && quiet).then(|| own.parent().map(PathBuf::from))?
    });
    if package.is_none() && leaving.is_none() && review.is_none() {
        return None;
    }
    let known = !has("--no-shortcuts");
    let update = after("--update");
    if quiet {
        // For scripts and checks: no window, no questions.
        return Some(say(match (&leaving, &package) {
            (Some(folder), _) => engine::uninstall(folder, false, known, &|_, _| {}),
            (None, Some(package)) => {
                let mut wish = Wish {
                    known,
                    ..Wish::default()
                };
                wish.folder = after("--folder").unwrap_or(wish.folder);
                engine::install(package, &wish, &|_, _| {})
            }
            _ => Ok(()),
        }));
    }
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_icon(IconData {
                rgba: include_bytes!(concat!(env!("OUT_DIR"), "/vesper.rgba")).to_vec(),
                width: 128,
                height: 128,
            })
            .with_title("Vesper Setup")
            .with_decorations(false)
            .with_resizable(false)
            .with_inner_size(SIZE),
        centered: true,
        ..Default::default()
    };
    let updating = update.is_some();
    let made = eframe::run_native(
        "Vesper Setup",
        options,
        Box::new(move |cc| {
            // The same letters and colours as the app.
            let _ = App::new(&cc.egui_ctx);
            let wish = match update {
                Some(folder) => Wish::again(folder),
                None => Wish {
                    known,
                    ..Wish::default()
                },
            };
            let page = if leaving.is_some() {
                Page::Leave
            } else {
                Page::Welcome
            };
            Ok(Box::new(Setup {
                page,
                before: page,
                since: 0.,
                package: package.map(Arc::new),
                old: engine::version(&wish.folder),
                wish,
                leaving,
                settings: false,
                work: Arc::default(),
                shown: 0.,
                error: String::new(),
                glass: (cc.gl.as_deref()).and_then(|gl| optics::Program::create(gl).ok()),
                owner: 0,
                rounded: false,
                update: updating,
                review: review.map(|to| (to, 0, false)),
            }))
        }),
    );
    Some(i32::from(made.is_err()))
}
fn megabytes(bytes: u64) -> String {
    if bytes >= 10_000_000_000 {
        format!("{:.0} GB", bytes as f64 / 1e9)
    } else {
        format!("{:.0} MB", bytes as f64 / 1e6)
    }
}
/// The two halves of Vesper's sign around a point, `apart` when they arrive.
fn sign(ui: &Ui, middle: Pos2, scale: f32, apart: f32, clear: f32) {
    let shift = [vec2(-1., -0.5), vec2(1., -0.5)];
    for (points, side) in mark::FACETS.into_iter().zip(shift) {
        let place =
            |(x, y): (f32, f32)| middle + (vec2(x - 32.5, y - 33.) + side * 46. * apart) * scale;
        ui.painter().add(Shape::convex_polygon(
            points.map(place).to_vec(),
            WHITE.gamma_multiply(clear),
            Stroke::NONE,
        ));
    }
}
fn middle(ui: &Ui, y: f32, words: &str, size: f32, color: Color32) {
    let font = FontId::proportional(size);
    let at = pos2(SIZE.x / 2., y);
    ui.painter()
        .text(at, Align2::CENTER_CENTER, words, font, color);
}
/// A path that is too long loses its middle.
fn fitted(path: &str, most: usize) -> String {
    let letters: Vec<char> = path.chars().collect();
    if letters.len() <= most {
        return path.into();
    }
    let half = most / 2 - 1;
    let part = |p: &[char]| p.iter().collect::<String>();
    format!(
        "{} … {}",
        part(&letters[..half]),
        part(&letters[letters.len() - half..])
    )
}

impl Setup {
    fn go(&mut self, ui: &Ui, page: Page) {
        self.before = self.page;
        self.page = page;
        self.since = ui.input(|i| i.time);
        ui.ctx().request_repaint();
    }
    fn begin(&mut self, ui: &Ui) {
        *self.work.lock().unwrap() = Work::default();
        self.shown = 0.;
        let (work, ctx) = (self.work.clone(), ui.ctx().clone());
        let (package, wish) = (self.package.clone(), self.wish.clone());
        let (leaving, settings) = (self.leaving.clone(), self.settings);
        self.go(ui, Page::Working);
        std::thread::spawn(move || {
            let told = |part: f32, step: &'static str| {
                let mut work = work.lock().unwrap();
                (work.part, work.step) = (part, step);
                ctx.request_repaint();
            };
            let result = match (&leaving, &package) {
                (Some(folder), _) => engine::uninstall(folder, settings, wish.known, &told),
                (None, Some(package)) => engine::install(package, &wish, &told),
                _ => Ok(()),
            };
            work.lock().unwrap().result = Some(result.map_err(|e| e.to_string()));
            ctx.request_repaint();
        });
    }
    /// Drag the window anywhere at the top, and the two buttons there.
    fn top(&mut self, ui: &mut Ui) {
        let bar = rect(0., 0., SIZE.x - 92., 44.);
        let drag = ui.interact(bar, ui.id().with("caption"), Sense::drag());
        if drag.drag_started() {
            ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
        }
        for (i, label) in ["Minimise", "Close"].into_iter().enumerate() {
            let r = rect(SIZE.x - 90. + i as f32 * 42., 6., 40., 32.);
            let hit = interaction(ui, r, label);
            let lit = tween(ui, hit.id.with("lit"), hit.hovered());
            let fill = if i == 1 {
                Color32::from_rgb(194, 43, 54)
            } else {
                Color32::from_white_alpha(30)
            };
            let p = ui.painter();
            p.rect_filled(r, 8, fill.gamma_multiply(lit));
            let line = Stroke::new(1.4_f32, if lit > 0.5 { WHITE } else { MUTED });
            let c = r.center();
            if i == 0 {
                p.line_segment([c - vec2(5., 0.), c + vec2(5., 0.)], line);
            } else {
                p.line_segment([c - Vec2::splat(5.), c + Vec2::splat(5.)], line);
                p.line_segment([c + vec2(-5., 5.), c + vec2(5., -5.)], line);
            }
            if hit.clicked() {
                let command = if i == 0 {
                    ViewportCommand::Minimized(true)
                } else if self.page == Page::Working {
                    // Half an installation helps nobody. It takes seconds.
                    continue;
                } else {
                    ViewportCommand::Close
                };
                ui.ctx().send_viewport_cmd(command);
            }
        }
    }
    fn row(ui: &mut Ui, y: f32, name: &str, hint: &str, on: bool) -> bool {
        text(ui, 150., y + 17., name, 18., WHITE);
        text(ui, 150., y + 38., hint, 14.5, MUTED);
        let line = Stroke::new(1_f32, Color32::from_white_alpha(16));
        ui.painter()
            .line_segment([pos2(150., y + 56.), pos2(750., y + 56.)], line);
        replay_switch(ui, rect(664., y + 6., 86., 40.), on)
    }
    fn welcome(&mut self, ui: &mut Ui, age: f32) {
        // The halves meet, then the words follow.
        let meet = |from: f32, long: f32| 1. - (1. - ((age - from) / long).clamp(0., 1.)).powi(3);
        let arrived = meet(0., 0.7);
        sign(ui, pos2(450., 178.), 2.3, 1. - arrived, arrived);
        let words = meet(0.35, 0.5);
        let ink = |c: Color32| c.gamma_multiply(words);
        let drop = 10. * (1. - words);
        middle(ui, 292. + drop, "Vesper", 44., ink(WHITE));
        let line = match &self.old {
            Some(old) if old == env!("CARGO_PKG_VERSION") => {
                "Vesper is here already. This puts in a fresh copy.".to_owned()
            }
            Some(old) => format!(
                "Version {old} is here. This brings {}.",
                env!("CARGO_PKG_VERSION")
            ),
            None => "Clips, Studio and streaming. All of it stays on this PC.".into(),
        };
        middle(ui, 336. + drop, &line, 17., ink(MUTED));
        ui.multiply_opacity(meet(0.55, 0.5));
        let name = if self.old.is_some() {
            "Update"
        } else {
            "Install"
        };
        if button(ui, rect(330., 396., 240., 54.), name, true) {
            self.try_begin(ui);
        }
        if button(ui, rect(372., 464., 156., 42.), "Options", false) {
            self.go(ui, Page::Options);
        }
        let size = self.package.as_ref().map_or(0, |p| p.size());
        let folder = fitted(&self.wish.folder.display().to_string(), 58);
        middle(
            ui,
            548.,
            &format!("{folder}   ·   {}", megabytes(size)),
            14.5,
            MUTED,
        );
    }
    /// Begin, unless the folder cannot be used. The options say why.
    fn try_begin(&mut self, ui: &Ui) {
        if engine::fits(&self.wish.folder).is_ok() {
            self.begin(ui);
        } else {
            self.go(ui, Page::Options);
        }
    }
    fn options(&mut self, ui: &mut Ui) {
        surface(ui, rect(110., 62., 680., 440.), 26, Surface::Panel);
        text(ui, 150., 100., "Options", 26., WHITE);
        text(ui, 150., 143., "Folder", 18., WHITE);
        let field = rect(150., 160., 466., 42.);
        surface(ui, field, 21, Surface::Well);
        let folder = self.wish.folder.display().to_string();
        text(ui, 170., 181., fitted(&folder, 52), 15.5, WHITE);
        if button(ui, rect(628., 160., 122., 42.), "Change", false)
            && let Ok(Some(picked)) = player::pick(self.owner, 8)
        {
            self.wish.folder = engine::inside(picked);
            self.old = engine::version(&self.wish.folder);
        }
        let size = self.package.as_ref().map_or(0, |p| p.size());
        let fits = engine::fits(&self.wish.folder);
        let (hint, color) = match (&fits, engine::free(&self.wish.folder)) {
            (Err(why), _) => ((*why).to_owned(), Color32::from_rgb(255, 176, 64)),
            (_, Some(free)) => (
                format!("Needs {}. {} free here.", megabytes(size), megabytes(free)),
                MUTED,
            ),
            _ => (format!("Needs {}.", megabytes(size)), MUTED),
        };
        text(ui, 150., 219., hint, 14.5, color);
        let w = &mut self.wish;
        for (i, (name, hint, on)) in [
            (
                "Desktop icon",
                "Opens Vesper with a double-click.",
                &mut w.desktop,
            ),
            (
                "Start menu",
                "Find it by typing Vesper after the Windows key.",
                &mut w.menu,
            ),
            (
                "Start with Windows",
                "Waits quietly beside the clock.",
                &mut w.starts,
            ),
            (
                "Open it when done",
                "Your settings and clips are there as before.",
                &mut w.open,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            if Self::row(ui, 240. + i as f32 * 62., name, hint, *on) {
                *on = !*on;
            }
        }
        if button(ui, rect(110., 522., 150., 46.), "Back", false) {
            self.go(ui, Page::Welcome);
        }
        let name = if self.old.is_some() {
            "Update"
        } else {
            "Install"
        };
        let go = ui.add_enabled_ui(fits.is_ok(), |ui| {
            button(ui, rect(580., 522., 210., 46.), name, true)
        });
        if go.inner {
            self.begin(ui);
        }
    }
    fn working(&mut self, ui: &mut Ui, age: f32) {
        let (part, step, result) = {
            let mut work = self.work.lock().unwrap();
            (work.part, work.step, work.result.take())
        };
        // Glides there, whatever the blocks are like.
        let dt = ui.input(|i| i.stable_dt).min(0.05);
        self.shown += (part - self.shown) * (1. - (-9. * dt).exp());
        let c = pos2(450., 236.);
        let p = ui.painter();
        let around = |from: f32, to: f32, stroke: Stroke| {
            let turn = |t: f32| c + Vec2::angled((t - 0.25) * std::f32::consts::TAU) * 104.;
            let steps = ((to - from) * 128.).ceil().max(1.) as usize;
            let points = (0..=steps).map(|i| turn(from + (to - from) * i as f32 / steps as f32));
            p.add(Shape::line(points.collect(), stroke));
        };
        around(0., 1., Stroke::new(3_f32, Color32::from_white_alpha(26)));
        around(0., self.shown.max(0.002), Stroke::new(4_f32, WHITE));
        // A light travels along what is done.
        let at = (age * 0.55).fract() * self.shown;
        let spot = c + Vec2::angled((at - 0.25) * std::f32::consts::TAU) * 104.;
        for (size, clear) in [(13., 14), (8., 34), (4., 130)] {
            p.circle_filled(spot, size, Color32::from_white_alpha(clear));
        }
        let breath = 1. + 0.02 * (age * 2.6).sin();
        sign(ui, c + vec2(0., 2.), 1.5 * breath, 0., 1.);
        middle(ui, 392., &format!("{:.0}%", self.shown * 100.), 30., WHITE);
        middle(ui, 428., step, 17., MUTED);
        ui.ctx().request_repaint();
        match result {
            Some(Ok(())) if self.leaving.is_some() => self.go(ui, Page::Gone),
            Some(Ok(())) if self.update => {
                self.open();
                ui.ctx().send_viewport_cmd(ViewportCommand::Close);
            }
            Some(Ok(())) => self.go(ui, Page::Done),
            Some(Err(why)) => {
                self.error = why;
                self.go(ui, Page::Failed);
            }
            None => {}
        }
    }
    /// A ring that closes, with a tick or a cross in it.
    fn seal(ui: &Ui, age: f32, good: bool) {
        let c = pos2(450., 206.);
        let grow = |from: f32, long: f32| 1. - (1. - ((age - from) / long).clamp(0., 1.)).powi(3);
        let size = 74. * (0.8 + 0.2 * grow(0., 0.4));
        let p = ui.painter();
        p.circle_filled(
            c,
            size,
            Color32::from_black_alpha((90. * grow(0., 0.4)) as u8),
        );
        p.circle_stroke(
            c,
            size,
            Stroke::new(3_f32, WHITE.gamma_multiply(grow(0., 0.4))),
        );
        let points = if good {
            vec![c + vec2(-27., 2.), c + vec2(-8., 21.), c + vec2(29., -19.)]
        } else {
            vec![c + vec2(0., -30.), c + vec2(0., 10.), c + vec2(0., 12.)]
        };
        // Drawn like with a pen.
        let long: f32 = points.windows(2).map(|w| w[0].distance(w[1])).sum();
        let mut left = long * grow(0.18, 0.45);
        for pair in points.windows(2) {
            let own = pair[0].distance(pair[1]);
            let part = (left / own).clamp(0., 1.);
            if part > 0. {
                let end = pair[0] + (pair[1] - pair[0]) * part;
                p.line_segment([pair[0], end], Stroke::new(6_f32, WHITE));
                p.circle_filled(pair[0], 3., WHITE);
                p.circle_filled(end, 3., WHITE);
            }
            left -= own;
        }
        if !good && age > 0.5 {
            p.circle_filled(c + vec2(0., 28.), 4., WHITE);
        }
        if age < 1. {
            ui.ctx().request_repaint();
        }
    }
    fn open(&self) {
        let exe = self.wish.folder.join("Vesper.exe");
        let _ = std::process::Command::new(exe)
            .current_dir(&self.wish.folder)
            .spawn();
    }
    fn done(&mut self, ui: &mut Ui, age: f32) {
        Self::seal(ui, age, true);
        middle(ui, 334., "Vesper is ready", 34., WHITE);
        let line = match (self.wish.menu, self.wish.desktop) {
            (true, _) => "Press the Windows key and type Vesper to find it.",
            (_, true) => "Its icon is on your desktop.",
            _ => "It is in the folder you chose.",
        };
        middle(ui, 374., line, 17., MUTED);
        let name = if self.wish.open {
            "Open Vesper"
        } else {
            "Finish"
        };
        if button(ui, rect(330., 428., 240., 54.), name, true) {
            if self.wish.open {
                self.open();
            }
            ui.ctx().send_viewport_cmd(ViewportCommand::Close);
        }
        if self.wish.open && button(ui, rect(372., 496., 156., 42.), "Not now", false) {
            ui.ctx().send_viewport_cmd(ViewportCommand::Close);
        }
    }
    fn failed(&mut self, ui: &mut Ui, age: f32) {
        Self::seal(ui, age, false);
        middle(ui, 334., "That did not work", 34., WHITE);
        middle(ui, 374., &self.error, 17., MUTED);
        if button(ui, rect(330., 428., 240., 54.), "Try again", true) {
            self.begin(ui);
        }
        if self.leaving.is_none() && button(ui, rect(372., 496., 156., 42.), "Options", false) {
            self.go(ui, Page::Options);
        }
    }
    fn leave(&mut self, ui: &mut Ui) {
        sign(ui, pos2(450., 150.), 1.7, 0., 1.);
        middle(ui, 244., "Remove Vesper?", 34., WHITE);
        middle(ui, 284., "Your clips stay where they are.", 17., MUTED);
        surface(ui, rect(110., 322., 680., 76.), 24, Surface::Panel);
        let hint = "Edits, input overlays and webcam videos of clips go with them.";
        if Self::row(ui, 332., "Remove my settings too", hint, self.settings) {
            self.settings = !self.settings;
        }
        if button(ui, rect(212., 446., 230., 54.), "Keep Vesper", true) {
            ui.ctx().send_viewport_cmd(ViewportCommand::Close);
        }
        if button(ui, rect(458., 446., 230., 54.), "Remove", false) {
            self.begin(ui);
        }
    }
    fn gone(&mut self, ui: &mut Ui, age: f32) {
        Self::seal(ui, age, true);
        middle(ui, 334., "Vesper is removed", 34., WHITE);
        middle(
            ui,
            374.,
            "Your clips are still in your Videos folder.",
            17.,
            MUTED,
        );
        if button(ui, rect(330., 428., 240., 54.), "Close", true) {
            ui.ctx().send_viewport_cmd(ViewportCommand::Close);
        }
    }
    /// Go through all pages and keep a picture of each. Installs nothing.
    fn look(&mut self, ctx: &Context) {
        const PAGES: [Page; 7] = [
            Page::Welcome,
            Page::Options,
            Page::Working,
            Page::Done,
            Page::Failed,
            Page::Leave,
            Page::Gone,
        ];
        let Some((folder, at, asked)) = &mut self.review else {
            return;
        };
        let time = ctx.input(|i| i.time);
        let shot = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if let Some(image) = shot {
            let data: Vec<u8> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
            let file = folder.join(format!("setup-{at}.png"));
            let (w, h) = (image.width() as u32, image.height() as u32);
            let _ = image::save_buffer(file, &data, w, h, image::ColorType::Rgba8);
            (*at, *asked, self.since) = (*at + 1, false, time);
        } else if !*asked && time - self.since > 1.4 {
            *asked = true;
            ctx.send_viewport_cmd(ViewportCommand::Screenshot(UserData::default()));
        }
        match PAGES.get(*at) {
            Some(page) => self.page = *page,
            None => ctx.send_viewport_cmd(ViewportCommand::Close),
        }
        if self.page == Page::Working {
            let mut work = self.work.lock().unwrap();
            (work.part, work.step) = (0.64, "Unpacking");
        }
        self.error = "There is not enough room on this drive.".into();
        ctx.request_repaint();
    }
}
impl eframe::App for Setup {
    fn update(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if let Ok(handle) = frame.window_handle()
            && let RawWindowHandle::Win32(win) = handle.as_raw()
        {
            self.owner = win.hwnd.get() as usize;
        }
        if !std::mem::replace(&mut self.rounded, true) {
            chrome::corners(frame, true);
        }
        self.look(ctx);
        // It is the only thing to look at, so the glass never rests.
        optics::Frame::begin(ctx, self.glass, optics::Quality::Full);
        CentralPanel::default()
            .frame(Frame::NONE.fill(Color32::from_gray(8)))
            .show(ctx, |ui| {
                glass::background(ui, 0, None, 0);
                let area = ui.max_rect();
                let scale = (area.width() / SIZE.x).min(area.height() / SIZE.y);
                let layer = LayerId::new(Order::Middle, Id::new("setup"));
                let offset = area.center().to_vec2() - SIZE * 0.5 * scale;
                ctx.set_transform_layer(layer, emath::TSTransform::new(offset, scale));
                let design = Rect::from_min_size(Pos2::ZERO, SIZE);
                let shell = UiBuilder::new().layer_id(layer).max_rect(design);
                let mut ui = ui.new_child(shell);
                ui.set_clip_rect(design);
                self.top(&mut ui);
                let age = (ui.input(|i| i.time) - self.since) as f32;
                // Pages glide in from the side they lie on.
                let come = 1. - (1. - (age / 0.32).clamp(0., 1.)).powi(3);
                if come < 1. {
                    ctx.request_repaint();
                }
                let back = self.page == Page::Welcome && self.before == Page::Options;
                let slide = if self.page == self.before {
                    0.
                } else {
                    34. * (1. - come) * if back { -1. } else { 1. }
                };
                let body = LayerId::new(Order::Middle, Id::new("setup-page"));
                let shifted = offset + vec2(slide * scale, 0.);
                ctx.set_transform_layer(body, emath::TSTransform::new(shifted, scale));
                let builder = UiBuilder::new()
                    .id_salt(("page", self.page as u8))
                    .layer_id(body)
                    .max_rect(design);
                let mut ui = ui.new_child(builder);
                ui.set_clip_rect(design.expand(40.));
                if self.page != self.before {
                    ui.multiply_opacity(come);
                }
                let ui = &mut ui;
                if self.update && self.page == Page::Welcome {
                    self.begin(ui);
                }
                match self.page {
                    Page::Welcome => {
                        if age < 1.2 {
                            ctx.request_repaint();
                        }
                        // Only the first time. Coming back is quick.
                        let age = if self.before == Page::Options {
                            9.
                        } else {
                            age
                        };
                        self.welcome(ui, age);
                    }
                    Page::Options => self.options(ui),
                    Page::Working => self.working(ui, age),
                    Page::Done => self.done(ui, age),
                    Page::Failed => self.failed(ui, age),
                    Page::Leave => self.leave(ui),
                    Page::Gone => self.gone(ui, age),
                }
            });
    }
}
