//! A walk through the pages for someone who opens Vesper for the first time.
//! It exists only while it runs: the window holds nothing of it afterwards,
//! and a small file says that it was seen.
use super::*;

/// What a step points at.
#[derive(Clone, Copy)]
enum Spot {
    Tabs,
    /// The Settings button.
    Cog,
    /// A section of the open page.
    Part(usize),
    /// Everything below the header.
    Page,
    /// The settings of the open section.
    Rows,
}
/// Small moving pictures of what cannot be shown without a clip.
#[derive(Clone, Copy, PartialEq)]
enum Sketch {
    None,
    Cut,
    Trim,
    Layers,
    Colour,
    Shapes,
}
struct Step {
    /// The page, or the section of Settings from ten.
    at: usize,
    spot: Spot,
    title: &'static str,
    /// `{key}` is the shortcut that saves a clip.
    text: &'static str,
    sketch: Sketch,
    /// Also part of the brief tour.
    brief: bool,
}
const fn step(at: usize, spot: Spot, brief: bool, title: &'static str, text: &'static str) -> Step {
    Step {
        at,
        spot,
        title,
        text,
        sketch: Sketch::None,
        brief,
    }
}
const fn drawn(step: Step, sketch: Sketch) -> Step {
    Step { sketch, ..step }
}
const STEPS: [Step; 19] = [
    step(
        0,
        Spot::Tabs,
        true,
        "Five pages",
        "Home, Library, Capture, Studio and Live. Ctrl and 1 to 5 switch between them too.",
    ),
    step(
        0,
        Spot::Part(1),
        true,
        "Save what just happened",
        "Start replay, then play. Press {key} and the last minute becomes a clip. Nothing is saved before that.",
    ),
    step(
        0,
        Spot::Part(0),
        false,
        "Your latest clip",
        "The newest clip waits here, with the ones before it below. Select one to watch it.",
    ),
    step(
        1,
        Spot::Page,
        true,
        "All your clips",
        "The Library sorts them by game. Search, star the best and rename them. They are ordinary videos in your Videos folder, and you can drag them into other apps.",
    ),
    step(
        2,
        Spot::Part(0),
        true,
        "Choose what to capture",
        "Pick your game here, or record the desktop. Vesper can also find games and switch to them by itself.",
    ),
    step(
        2,
        Spot::Part(1),
        false,
        "Recording",
        "For a whole match, record to disk instead. Frame rate and quality are here too. Higher numbers make larger files.",
    ),
    step(
        2,
        Spot::Part(4),
        false,
        "Separate sounds",
        "Game, microphone, Discord and media each get their own track. So you can turn a voice down later without touching the game.",
    ),
    step(
        3,
        Spot::Page,
        true,
        "Studio",
        "Open a clip with Edit in Studio, or choose several here. Your recording is never changed, and every edit is saved as you go.",
    ),
    drawn(
        step(
            3,
            Spot::Page,
            true,
            "Cut out the boring part",
            "Press S to split at the playhead. Select a piece and press Delete, and the rest closes up. Ctrl and Z takes anything back.",
        ),
        Sketch::Cut,
    ),
    drawn(
        step(
            3,
            Spot::Page,
            false,
            "Trim and fade",
            "Drag the ends of a piece to shorten it. The small dots on a sound track fade it in and out.",
        ),
        Sketch::Trim,
    ),
    drawn(
        step(
            3,
            Spot::Page,
            false,
            "Add more",
            "Put more clips behind the first with + Clip. The Layers page has songs, sounds, words and pictures. You can also drop files on Studio.",
        ),
        Sketch::Layers,
    ),
    drawn(
        step(
            3,
            Spot::Page,
            false,
            "Colour and motion",
            "Choose a look or turn the colour wheels. Motion has slow motion, zoom, motion blur and upscaling.",
        ),
        Sketch::Colour,
    ),
    drawn(
        step(
            3,
            Spot::Page,
            true,
            "Export",
            "Format has shapes for phones and a size limit for chats. The finished video goes to your Library. Open it in Studio again and all its edits can still be changed.",
        ),
        Sketch::Shapes,
    ),
    step(
        4,
        Spot::Page,
        false,
        "Live",
        "Stream to Twitch, YouTube, Kick or your own server, with a camera if you like. Nothing goes out until you press Go live.",
    ),
    step(
        10,
        Spot::Cog,
        true,
        "Settings",
        "Changes apply at once. Every setting says below its name what it does.",
    ),
    step(
        10,
        Spot::Rows,
        true,
        "Ready before you are",
        "Start with Windows and Start replay by itself together mean that clips are always ready, without opening anything.",
    ),
    step(
        14,
        Spot::Rows,
        false,
        "Shortcuts",
        "Give keys to a short clip, recording, bookmarks, your microphone and screenshots. They work in every game.",
    ),
    step(
        16,
        Spot::Rows,
        false,
        "Make it yours",
        "Twelve backgrounds or your own picture, and how much the glass bends them.",
    ),
    step(
        17,
        Spot::Rows,
        false,
        "If something is wrong",
        "Check this PC finds what would stop a recording. Updates are here as well. Vesper only asks for them when you do.",
    ),
];

pub struct Tour {
    /// Which steps are shown, or none while the question is.
    steps: Vec<usize>,
    at: usize,
    since: f64,
    /// The frame and the card, where they were before this step.
    from: [Rect; 2],
    now: [Rect; 2],
    /// Where it was started from Settings, it ends there.
    back: bool,
}
enum Act {
    Stay,
    Go(usize),
    End,
}
fn mark() -> std::path::PathBuf {
    library::settings().join("tour.txt")
}

impl Tour {
    /// The question, for someone who has not seen it.
    pub fn first() -> Option<Box<Self>> {
        (!mark().is_file()).then(|| Self::ask(false))
    }
    pub fn ask(back: bool) -> Box<Self> {
        Box::new(Self {
            steps: vec![],
            at: 0,
            since: 0.,
            from: [Rect::NOTHING; 2],
            now: [Rect::NOTHING; 2],
            back,
        })
    }
    /// One step, or the question, for review renders.
    pub fn posed(step: Option<usize>) -> Box<Self> {
        let mut own = Self::ask(false);
        own.steps
            .extend(step.map(|_| 0..STEPS.len()).into_iter().flatten());
        own.at = step.unwrap_or(0);
        own
    }
    fn choose(&mut self, brief: bool) {
        self.steps = (0..STEPS.len())
            .filter(|i| !brief || STEPS[*i].brief)
            .collect();
        self.at = 0;
    }
}
/// The page that a step is about.
fn show(app: &mut App, step: &Step) {
    if let Some(section) = step.at.checked_sub(10) {
        if !app.settings {
            app.settings = true;
        }
        app.section = section;
    } else if app.tab != step.at || app.settings {
        app.go(step.at);
    }
}
/// Open the page of a step for review renders.
pub fn pose(app: &mut App, step: Option<usize>) {
    match step {
        Some(step) => show(app, &STEPS[step]),
        None if app.tab != 0 || app.settings => app.go(0),
        None => {}
    }
}
/// Where a step points, in the coordinates of the page.
fn target(ctx: &Context, spot: Spot, size: Vec2) -> Rect {
    let (dx, dy) = (size.x - 1400., size.y - 860.);
    let page = rect(24., 86., 1352. + dx, 694. + dy);
    match spot {
        Spot::Tabs => rect(376. + dx * 0.5, 12., 648., 56.),
        Spot::Cog => rect(1250. + dx, 19., 123., 42.),
        Spot::Page => page,
        Spot::Rows => rect(296., 98., page.right() - 310., page.height() - 24.),
        Spot::Part(i) => widgets::place(ctx, i, dx, dy).unwrap_or(page),
    }
}
/// The card beside what it explains, where there is most room.
fn beside(frame: Rect, card: Vec2, size: Vec2) -> Rect {
    const GAP: f32 = 22.;
    let whole = Rect::from_min_size(Pos2::ZERO, size).shrink(24.);
    let c = frame.center();
    let places = [
        pos2(frame.right() + GAP, c.y - card.y * 0.5),
        pos2(frame.left() - GAP - card.x, c.y - card.y * 0.5),
        pos2(c.x - card.x * 0.5, frame.bottom() + GAP),
        pos2(c.x - card.x * 0.5, frame.top() - GAP - card.y),
    ];
    let free = places.into_iter().find_map(|p| {
        let r = Rect::from_min_size(p, card);
        // It may slide along the frame, but not over it.
        let min = r.min.clamp(whole.min, whole.max - card);
        let r = Rect::from_min_size(min, card);
        (!r.expand(GAP * 0.5).intersects(frame)).then_some(r)
    });
    // Over a whole page, low in the middle.
    free.unwrap_or_else(|| {
        let at = pos2(c.x - card.x * 0.5, frame.bottom() - card.y - 36.);
        Rect::from_min_size(at.clamp(whole.min, whole.max - card), card)
    })
}
fn between(a: Rect, b: Rect, t: f32) -> Rect {
    Rect::from_min_max(a.min.lerp(b.min, t), a.max.lerp(b.max, t))
}

/// Draw the tour over the page. `map` places the page on the screen.
pub fn draw(app: &mut App, ctx: &Context, map: emath::TSTransform, size: Vec2) {
    let Some(mut tour) = app.tour.take() else {
        return;
    };
    let still = app.posed() || ctx.style().animation_time == 0.;
    let id = Id::new("tour");
    let layer = LayerId::new(Order::Foreground, id);
    ctx.set_transform_layer(layer, map);
    let area = Area::new(id).order(Order::Foreground).fixed_pos(Pos2::ZERO);
    let shown = Modal::new(id)
        .area(area)
        .frame(Frame::NONE)
        .backdrop_color(Color32::TRANSPARENT)
        .show(ctx, |ui| {
            let design = Rect::from_min_size(Pos2::ZERO, size);
            // Nothing below may be pressed by accident.
            ui.allocate_rect(design, Sense::click());
            let mut ui = ui.new_child(UiBuilder::new().max_rect(design));
            ui.set_clip_rect((map.inverse() * ctx.screen_rect()).expand(2.));
            if tour.steps.is_empty() {
                question(&mut ui, &mut tour, size)
            } else {
                explain(&mut ui, &mut tour, app.shortcut().label(), size, still)
            }
        });
    match shown.inner {
        Act::Stay => {}
        Act::Go(at) if at < tour.steps.len() => {
            tour.at = at;
            tour.since = ctx.input(|i| i.time);
            tour.from = tour.now;
            show(app, &STEPS[tour.steps[at]]);
            ctx.request_repaint();
        }
        _ => {
            if app.saves() {
                // Only decides whether it is offered again.
                let _ = std::fs::write(mark(), "Seen. Settings, General, shows it again.\n");
            }
            if tour.back {
                app.settings = true;
                app.section = 0;
            } else {
                app.go(0);
            }
            ctx.request_repaint();
            return;
        }
    }
    app.tour = Some(tour);
}
/// Full, brief or not at all.
fn question(ui: &mut Ui, tour: &mut Tour, size: Vec2) -> Act {
    let dim = ui.clip_rect();
    ui.painter()
        .rect_filled(dim, 0, Color32::from_black_alpha(150));
    let card = Rect::from_center_size((size * 0.5).to_pos2(), vec2(620., 400.));
    glassy(ui, card);
    let c = card.center().x;
    for points in mark::FACETS {
        let place =
            |(x, y): (f32, f32)| pos2(c + (x - 32.5) * 1.15, card.top() + 74. + (y - 33.) * 1.15);
        let points = points.map(place).to_vec();
        ui.painter()
            .add(Shape::convex_polygon(points, WHITE, Stroke::NONE));
    }
    let line = |y: f32, words: &str, n: f32, color: Color32| {
        let font = FontId::proportional(n);
        let at = pos2(c, card.top() + y);
        ui.painter()
            .text(at, Align2::CENTER_CENTER, words, font, color);
    };
    line(150., "Welcome to Vesper", 32., WHITE);
    line(188., "Want a look around first?", 18., MUTED);
    line(
        366.,
        "You can start it again in Settings, under General.",
        14.5,
        MUTED,
    );
    let mut act = Act::Stay;
    for (i, (name, about)) in [
        ("Full tour", "Every page"),
        ("Brief", "The essentials"),
        ("Skip", "I'll find my way"),
    ]
    .into_iter()
    .enumerate()
    {
        let r = rect(
            card.left() + 34. + i as f32 * 188.,
            card.top() + 232.,
            176.,
            52.,
        );
        if button(ui, r, name, i == 0) {
            if i == 2 {
                act = Act::End;
            } else {
                tour.choose(i == 1);
                act = Act::Go(0);
            }
        }
        let font = FontId::proportional(15.);
        let at = pos2(r.center().x, r.bottom() + 20.);
        ui.painter()
            .text(at, Align2::CENTER_CENTER, about, font, MUTED);
    }
    if ui.input(|i| i.key_pressed(Key::Escape)) {
        act = Act::End;
    }
    act
}
/// Dark everywhere but in a frame with round corners.
fn darken(ui: &Ui, frame: Rect) {
    const ROUND: f32 = 26.;
    const PARTS: u32 = 10;
    let (all, dark) = (ui.clip_rect(), Color32::from_black_alpha(160));
    let mut mesh = Mesh::default();
    for r in [
        Rect::from_min_max(all.min, pos2(all.right(), frame.top())),
        Rect::from_min_max(pos2(all.left(), frame.bottom()), all.max),
        Rect::from_min_max(pos2(all.left(), frame.top()), frame.left_bottom()),
        Rect::from_min_max(frame.right_top(), pos2(all.right(), frame.bottom())),
    ] {
        if r.is_positive() {
            mesh.add_colored_rect(r, dark);
        }
    }
    // What lies between each corner and its arc.
    for (corner, x, y) in [
        (frame.left_top(), 1., 1.),
        (frame.right_top(), -1., 1.),
        (frame.left_bottom(), 1., -1.),
        (frame.right_bottom(), -1., -1.),
    ] {
        let first = mesh.vertices.len() as u32;
        mesh.colored_vertex(corner, dark);
        for k in 0..=PARTS {
            let turn = k as f32 / PARTS as f32 * std::f32::consts::FRAC_PI_2;
            let from = vec2(1. - turn.cos(), 1. - turn.sin()) * ROUND;
            mesh.colored_vertex(corner + vec2(from.x * x, from.y * y), dark);
            if k > 0 {
                mesh.add_triangle(first, first + k, first + k + 1);
            }
        }
    }
    ui.painter().add(mesh);
}
pub fn glassy(ui: &Ui, r: Rect) {
    surface(ui, r, 24, Surface::Panel);
    ui.painter()
        .rect_filled(r, 24, Color32::from_black_alpha(110));
}
fn explain(ui: &mut Ui, tour: &mut Tour, key: String, size: Vec2, still: bool) -> Act {
    let step = &STEPS[tour.steps[tour.at]];
    let words = step.text.replace("{key}", &key);
    let words = ui.painter().layout(
        words,
        FontId::proportional(17.5),
        Color32::from_gray(214),
        404.,
    );
    let sketch = if step.sketch == Sketch::None {
        0.
    } else {
        142.
    };
    let card = vec2(460., 156. + words.size().y + sketch);
    let frame = target(ui.ctx(), step.spot, size).expand(7.);
    let goal = [frame, beside(frame, card, size)];
    let age = (ui.input(|i| i.time) - tour.since) as f32;
    let t = if still || !tour.from[0].is_positive() {
        1.
    } else {
        1. - (1. - (age / 0.38).clamp(0., 1.)).powi(3)
    };
    if t < 1. {
        ui.ctx().request_repaint();
    }
    tour.now = std::array::from_fn(|i| match tour.from[i].is_positive() {
        true => between(tour.from[i], goal[i], t),
        false => goal[i],
    });
    let [frame, card] = tour.now;
    darken(ui, frame);
    let p = ui.painter();
    p.rect_stroke(
        frame,
        26,
        Stroke::new(1.6_f32, Color32::from_white_alpha(190)),
        StrokeKind::Inside,
    );
    glassy(ui, card);
    let clear = if still {
        1.
    } else {
        ((age - 0.1) / 0.2).clamp(0., 1.)
    };
    let (x, count) = (card.left() + 28., tour.steps.len());
    let ink = |c: Color32| c.gamma_multiply(clear);
    text(ui, x, card.top() + 38., step.title, 25., ink(WHITE));
    let place = format!("{} of {count}", tour.at + 1);
    right(ui, card.right() - 28., card.top() + 38., place, 15., MUTED);
    let mut y = card.top() + 64.;
    if step.sketch != Sketch::None {
        let r = rect(x, y, card.width() - 56., 126.);
        surface(ui, r, 16, Surface::Well);
        let time = if still { 1.9 } else { age };
        sketch_of(ui, r.shrink2(vec2(20., 16.)), step.sketch, time);
        if !still {
            ui.ctx().request_repaint_after(Duration::from_millis(16));
        }
        y += 142.;
    }
    ui.painter()
        .galley_with_override_text_color(pos2(x, y), words, ink(Color32::from_gray(214)));
    // How far it is.
    let low = card.bottom() - 74.;
    let line = rect(x, low, card.width() - 56., 3.);
    ui.painter()
        .rect_filled(line, 2, Color32::from_white_alpha(28));
    let part = (tour.at as f32 + t) / count as f32;
    let done = Rect::from_min_size(line.min, vec2(line.width() * part, 3.));
    ui.painter().rect_filled(done, 2, WHITE);
    let y = card.bottom() - 56.;
    let last = tour.at + 1 == count;
    let mut act = Act::Stay;
    if !last && button(ui, rect(x, y, 112., 38.), "End tour", false) {
        act = Act::End;
    }
    if tour.at > 0 && button(ui, rect(card.right() - 258., y, 104., 38.), "Back", false) {
        act = Act::Go(tour.at - 1);
    }
    let next = if last { "Done" } else { "Next" };
    if button(ui, rect(card.right() - 146., y, 118., 38.), next, true) {
        act = Act::Go(tour.at + 1);
    }
    let pressed = |keys: &[Key]| ui.input(|i| keys.iter().any(|k| i.key_pressed(*k)));
    if pressed(&[Key::Escape]) {
        act = Act::End;
    } else if pressed(&[Key::ArrowRight]) {
        act = Act::Go(tour.at + 1);
    } else if pressed(&[Key::ArrowLeft]) && tour.at > 0 {
        act = Act::Go(tour.at - 1);
    }
    act
}

/// From zero to one between two moments, softly.
fn ease(t: f32, from: f32, to: f32) -> f32 {
    let p = ((t - from) / (to - from)).clamp(0., 1.);
    p * p * (3. - 2. * p)
}
fn piece(ui: &Ui, r: Rect, clear: f32) {
    if r.width() < 2. || clear <= 0. {
        return;
    }
    let p = ui.painter();
    let line = Stroke::new(1_f32, Color32::from_white_alpha((110. * clear) as u8));
    let fill = Color32::from_white_alpha((46. * clear) as u8);
    p.rect(r, 7, fill, line, StrokeKind::Inside);
}
/// A sound track with fixed bars, louder in some places.
fn wave(ui: &Ui, r: Rect, level: impl Fn(f32) -> f32, clear: f32) {
    let count = (r.width() / 5.) as usize;
    for i in 0..count {
        let x = i as f32 / count as f32;
        let own = 0.35 + 0.3 * (x * 31.).sin().abs() + 0.35 * (x * 9. + 1.).sin().abs();
        let h = r.height() * 0.5 * own * level(x);
        let at = pos2(r.left() + i as f32 * 5. + 2.5, r.center().y);
        let ink = Color32::from_white_alpha((150. * clear) as u8);
        ui.painter().line_segment(
            [at - vec2(0., h), at + vec2(0., h)],
            Stroke::new(2_f32, ink),
        );
    }
}
fn sketch_of(ui: &Ui, r: Rect, sketch: Sketch, time: f32) {
    let p = ui.painter();
    let head = |x: f32| {
        let top = pos2(x, r.top() - 4.);
        p.line_segment([top, pos2(x, r.bottom() + 4.)], Stroke::new(2_f32, WHITE));
        p.circle_filled(top, 4., WHITE);
    };
    match sketch {
        Sketch::None => {}
        Sketch::Cut => {
            // Two splits, then the middle goes and the end closes up.
            let t = time % 5.;
            let at = |f: f32| r.left() + r.width() * f;
            let (a, b) = (0.34, 0.62);
            let (one, two) = (ease(t, 0.9, 1.05), ease(t, 1.9, 2.05));
            let gone = ease(t, 2.6, 2.9);
            let shift = r.width() * (b - a) * ease(t, 2.9, 3.4);
            let row = rect(r.left(), r.top() + 14., r.width(), 34.);
            let low = row.translate(vec2(0., 44.));
            for (from, to, left, clear) in
                [(0., a, 0., 1.), (a, b, 0., 1. - gone), (b, 1., shift, 1.)]
            {
                let near = 3. * if from == a || to == a { one } else { 0. };
                let far = 3. * if from == b || to == b { two } else { 0. };
                let (l, rr) = (
                    at(from)
                        + if from == a {
                            near
                        } else if from == b {
                            far
                        } else {
                            0.
                        },
                    at(to)
                        - if to == a {
                            near
                        } else if to == b {
                            far
                        } else {
                            0.
                        },
                );
                let part = Rect::from_x_y_ranges(l - left..=rr - left, row.y_range());
                piece(ui, part, clear);
                let sound = Rect::from_x_y_ranges(l - left..=rr - left, low.y_range());
                wave(ui, sound, |_| 1., clear);
            }
            let x = 0.08 + (a - 0.08) * ease(t, 0.1, 0.9) + (b - a) * ease(t, 1.1, 1.9)
                - (b - a) * ease(t, 2.9, 3.4);
            head(at(x));
        }
        Sketch::Trim => {
            let t = time % 4.4;
            let end = 1. - 0.3 * (ease(t, 0.5, 1.5) - ease(t, 3.9, 4.3));
            let fade = 0.3 * (ease(t, 2., 3.) - ease(t, 3.9, 4.3));
            let part = rect(r.left(), r.top() + 10., r.width() * end, 34.);
            piece(ui, part, 1.);
            let low = part.translate(vec2(0., 44.));
            wave(ui, low, |x| ((1. - x) / fade.max(0.001)).min(1.), 1.);
            let grip = Stroke::new(4_f32, WHITE);
            p.line_segment([part.right_top(), part.right_bottom()], grip);
            let dot = pos2(low.right() - low.width() * fade, low.top() - 1.);
            p.line_segment([dot, low.right_bottom()], Stroke::new(1.5_f32, WHITE));
            p.circle_filled(dot, 5., WHITE);
        }
        Sketch::Layers => {
            let t = time % 5.;
            let away = 1. - ease(t, 4.5, 4.9);
            for (i, (name, from, to, at)) in [
                ("Clip", 0., 0.52, 0.),
                ("Clip", 0.53, 1., 0.5),
                ("Song", 0., 1., 1.3),
                ("Words", 0.2, 0.55, 2.1),
            ]
            .into_iter()
            .enumerate()
            {
                let come = if i == 0 {
                    1.
                } else {
                    ease(t, at, at + 0.45) * away
                };
                let y = r.top() + [0., 0., 33., 66.][i];
                let left = r.left() + r.width() * from + 40. * (1. - come);
                let part = rect(left, y, r.width() * (to - from), 27.);
                piece(ui, part, come);
                let ink = WHITE.gamma_multiply(come);
                if name == "Song" {
                    wave(ui, part.shrink2(vec2(60., 4.)), |_| 1., come);
                }
                text(ui, part.left() + 10., part.center().y, name, 14., ink);
            }
        }
        Sketch::Colour => {
            for i in 0..3 {
                let c = pos2(
                    r.left() + r.width() * (0.2 + 0.3 * i as f32),
                    r.center().y - 4.,
                );
                let mut disc = Mesh::default();
                disc.colored_vertex(c, Color32::from_gray(120));
                const SIDES: u32 = 48;
                for k in 0..=SIDES {
                    let turn = k as f32 / SIDES as f32;
                    let edge = c + 40. * Vec2::angled(turn * std::f32::consts::TAU);
                    disc.colored_vertex(edge, ecolor::Hsva::new(turn, 0.85, 0.8, 1.).into());
                    if k > 0 {
                        disc.add_triangle(0, k, k + 1);
                    }
                }
                p.add(disc);
                p.circle_stroke(c, 40., Stroke::new(1.5_f32, Color32::from_white_alpha(150)));
                let turn = time * 0.7 + 2.1 * i as f32;
                let dot = c + 22. * Vec2::angled(turn) * (0.6 + 0.4 * (time * 0.9).sin());
                p.circle_filled(dot, 6., WHITE);
            }
        }
        Sketch::Shapes => {
            // One picture in the shapes that phones and chats want.
            const SHAPES: [(f32, f32, &str); 3] = [
                (160., 90., "Wide"),
                (51., 90., "Vertical"),
                (90., 90., "Square"),
            ];
            let t = time / 1.5;
            let (i, part) = (t as usize % 3, ease(t.fract(), 0.7, 1.));
            let (a, b) = (SHAPES[i], SHAPES[(i + 1) % 3]);
            let mix = |a: f32, b: f32| a + (b - a) * part;
            let c = r.center() - vec2(60., 0.);
            let shape = Rect::from_center_size(c, vec2(mix(a.0, b.0), mix(a.1, b.1)));
            let whole = Rect::from_center_size(c, vec2(160., 90.));
            p.rect_stroke(
                whole,
                9,
                Stroke::new(1_f32, Color32::from_white_alpha(50)),
                StrokeKind::Inside,
            );
            piece(ui, shape, 1.);
            let sun = c + vec2(0., 6.);
            p.circle_filled(sun, 13., Color32::from_white_alpha(200));
            for (k, (_, _, name)) in SHAPES.into_iter().enumerate() {
                let near = if part > 0.5 { (i + 1) % 3 } else { i };
                let ink = if near == k { WHITE } else { MUTED };
                let y = r.top() + 16. + k as f32 * 31.;
                text(ui, c.x + 116., y, name, 17., ink);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cards_stay_on_the_page_and_beside_their_frame() {
        for size in [vec2(1400., 860.), vec2(1900., 900.), vec2(1400., 1100.)] {
            let ctx = Context::default();
            let whole = Rect::from_min_size(Pos2::ZERO, size);
            for step in &STEPS {
                let frame = target(&ctx, step.spot, size).expand(7.);
                let card = beside(frame, vec2(460., 330.), size);
                assert!(whole.contains_rect(card), "{} {card:?}", step.title);
                let large = matches!(step.spot, Spot::Page | Spot::Rows | Spot::Part(_));
                assert!(large || !card.intersects(frame), "{}", step.title);
            }
        }
    }
    /// Runs the window for one frame and gives what is open afterwards.
    fn press(ctx: &Context, app: &mut App, events: Vec<Event>) -> (Option<usize>, usize, bool) {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1400., 896.));
        let input = RawInput {
            screen_rect: Some(screen),
            events,
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| app.draw(ctx));
        (app.tour.as_ref().map(|t| t.at), app.tab, app.settings)
    }
    fn key(key: Key) -> Vec<Event> {
        [true, false]
            .map(|pressed| Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Modifiers::NONE,
            })
            .to_vec()
    }
    fn click(pos: Pos2) -> [Vec<Event>; 3] {
        let button = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        [
            vec![Event::PointerMoved(pos)],
            vec![button(true)],
            vec![button(false)],
        ]
    }
    #[test]
    fn keys_walk_through_every_page_and_out_again() {
        let ctx = Context::default();
        let mut app = App::new(&ctx);
        app.tour = Some(Tour::ask(false));
        press(&ctx, &mut app, vec![]);
        // Nothing under the question can be reached.
        for events in click(pos2(700., 58.)) {
            press(&ctx, &mut app, events);
        }
        assert_eq!((app.tab, app.tour.is_some()), (0, true));
        let mut tour = Tour::ask(false);
        tour.choose(false);
        app.tour = Some(tour);
        let mut seen = vec![];
        for i in 1..STEPS.len() {
            let (at, tab, settings) = press(&ctx, &mut app, key(Key::ArrowRight));
            assert_eq!(at, Some(i));
            seen.push(if settings { 10 + app.section } else { tab });
        }
        let pages: Vec<_> = STEPS[1..].iter().map(|s| s.at).collect();
        assert_eq!(seen, pages);
        press(&ctx, &mut app, key(Key::ArrowLeft));
        assert_eq!(app.tour.as_ref().unwrap().at, STEPS.len() - 2);
        // Escape ends the tour and leaves nothing of it.
        assert_eq!(press(&ctx, &mut app, key(Key::Escape)), (None, 0, false));
        press(&ctx, &mut app, vec![]);
        assert!(ctx.memory(|m| m.top_modal_layer()).is_none());
        for events in click(pos2(700., 58.)) {
            press(&ctx, &mut app, events);
        }
        assert_ne!(app.tab, 0, "the page can be used again");
    }
    #[test]
    fn from_settings_it_goes_back_there() {
        let ctx = Context::default();
        let mut app = App::new(&ctx);
        app.tour = Some(Tour::ask(true));
        press(&ctx, &mut app, vec![]);
        assert_eq!(press(&ctx, &mut app, key(Key::Escape)), (None, 0, true));
    }
    #[test]
    fn the_brief_tour_is_brief_and_goes_forward() {
        let mut tour = Tour::ask(false);
        tour.choose(true);
        assert!((5..=10).contains(&tour.steps.len()));
        assert!(tour.steps.is_sorted());
        tour.choose(false);
        assert_eq!(tour.steps.len(), STEPS.len());
        // Every page is visited, in the order of the tabs.
        let pages: Vec<_> = STEPS.iter().map(|s| s.at).collect();
        assert!(pages.is_sorted() && (0..5).all(|p| pages.contains(&p)));
    }
}
