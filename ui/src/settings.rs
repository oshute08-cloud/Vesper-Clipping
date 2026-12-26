//! Settings in sections. Everything here applies at once and is saved.
use super::*;

const SECTIONS: [&str; 8] = [
    "General",
    "Recording",
    "Extras",
    "Sound",
    "Shortcuts",
    "Storage",
    "Appearance",
    "This PC",
];
const ABOUT: [&str; 8] = [
    "How Vesper starts and what it tells you.",
    "What is captured, and how much of this PC it may use.",
    "Kept beside each clip, never in it. Studio shows them or leaves them out.",
    "The tracks in your clips and how your voice sounds.",
    "Keys that work in every game.",
    "Where clips are kept and how much room they get.",
    "The glass, the background and the size of everything.",
    "Check this PC, make a report or keep a copy of your settings.",
];
const STEP: f32 = 58.;

/// The webcams of this PC, and the search for them.
pub struct Webcams {
    names: Vec<String>,
    asked: Option<std::sync::mpsc::Receiver<Vec<String>>>,
}
/// Lays out one setting under another: name, a short explanation, control.
struct Rows<'a> {
    ui: &'a mut Ui,
    x: f32,
    w: f32,
    y: f32,
    /// Why these settings cannot change now.
    locked: Option<&'static str>,
    /// From one row to the next.
    step: f32,
}
impl Rows<'_> {
    /// Returns the place for a control of this width.
    fn line(&mut self, name: &str, hint: &str, width: f32) -> Rect {
        let (x, y, w) = (self.x, self.y, self.w);
        let ui = &self.ui;
        text(ui, x, y + 18., name, 18., WHITE);
        let hint = self.locked.unwrap_or(hint);
        text(ui, x, y + 39., hint, 14.5, MUTED);
        ui.painter().line_segment(
            [pos2(x, y + self.step - 3.), pos2(x + w, y + self.step - 3.)],
            Stroke::new(1_f32, Color32::from_white_alpha(16)),
        );
        self.y += self.step;
        rect(x + w - width, y + 7., width, 40.)
    }
    fn switch(&mut self, name: &str, hint: &str, on: bool) -> bool {
        let r = self.line(name, hint, 86.);
        let free = self.locked.is_none();
        self.ui
            .add_enabled_ui(free, |ui| replay_switch(ui, r, on))
            .inner
    }
    fn button(&mut self, name: &str, hint: &str, label: &str, lit: bool) -> bool {
        let r = self.line(name, hint, 230.);
        button(self.ui, r, label, lit)
    }
    fn choice<T: Copy + PartialEq>(
        &mut self,
        name: &str,
        hint: &str,
        now: T,
        options: &[(T, &str)],
    ) -> Option<T> {
        let r = self.line(name, hint, 230.);
        let label = options
            .iter()
            .find(|(v, _)| *v == now)
            .map_or("Custom", |(_, l)| *l);
        let list: Vec<_> = options
            .iter()
            .map(|(v, l)| bloom::Choice::new(*l, "", *v == now))
            .collect();
        let free = self.locked.is_none();
        self.ui
            .add_enabled_ui(free, |ui| bloom::picker(ui, r, label, false, 230., &list))
            .inner
            .map(|i| options[i].0)
    }
}

impl App {
    pub(super) fn preferences(&mut self, ui: &mut Ui) {
        let (dx, dy) = extra(ui);
        let area = rect(24., 86., 1352. + dx, 694. + dy);
        let cog = rect(1250. + dx, 19., 123., 42.);
        let still =
            ui.style().animation_time == 0. || self.posed() || optics::Frame::get(ui.ctx()).light;
        if still {
            panel(ui, area);
        } else {
            self.motion.unfold(ui, area, cog);
        }
        text(ui, 54., 128., "Settings", 27., WHITE);
        self.sections(ui, area);
    }
    fn sections(&mut self, ui: &mut Ui, area: Rect) {
        self.section = self.section.min(SECTIONS.len() - 1);
        let still = ui.style().animation_time == 0. || optics::Frame::get(ui.ctx()).light;
        // One lens glides down the list to the open section.
        let place = |i: f32| rect(44., 162. + i * 50., 212., 44.);
        let slide = if still { 0. } else { 0.2 };
        let at = ui.ctx().animate_value_with_time(
            ui.id().with("section-lens"),
            self.section as f32,
            slide,
        );
        surface(ui, place(at), 22, Surface::Lens);
        for (i, name) in SECTIONS.iter().enumerate() {
            let r = place(i as f32);
            let hit = interaction(ui, r, name);
            let lit = tween(ui, hit.id.with("hover"), hit.hovered() || self.section == i);
            if hit.has_focus() {
                ui.painter()
                    .rect_stroke(r, 22, Stroke::new(1.5_f32, WHITE), StrokeKind::Inside);
            }
            let ink = Color32::from_gray((186. + 60. * lit) as u8);
            icons::section(ui.painter(), i, r.left_center() + vec2(25., 0.), ink);
            text(ui, r.left() + 46., r.center().y, *name, 17., ink);
            if hit.clicked() && self.section != i {
                self.section = i;
                self.section_since = ui.input(|i| i.time);
            }
        }
        ui.painter().line_segment(
            [
                pos2(276., area.top() + 24.),
                pos2(276., area.bottom() - 24.),
            ],
            Stroke::new(1_f32, Color32::from_white_alpha(20)),
        );
        if button(ui, rect(44., area.bottom() - 112., 212., 42.), "Done", true) {
            self.settings = false;
        }
        let quit = if self.window_active() {
            "Stop and quit"
        } else {
            "Quit Vesper"
        };
        if button(ui, rect(44., area.bottom() - 62., 212., 42.), quit, false) {
            if self.window_active() {
                self.confirm_stop = true;
            } else {
                self.quit_demo(ui.ctx());
            }
        }
        // The rows of a new section rise into place.
        let age = (ui.input(|i| i.time) - self.section_since) as f32 / 0.24;
        let p = if still || age >= 1. {
            1.
        } else {
            ui.ctx().request_repaint();
            1. - (1. - age.max(0.)).powi(3)
        };
        let (x, w) = (310., area.right() - 34. - 310.);
        let mut child = ui.new_child(
            UiBuilder::new()
                .id_salt(("settings", self.section))
                .max_rect(ui.max_rect()),
        );
        child.multiply_opacity(p);
        let lift = 14. * (1. - p);
        text(&child, x, 128. + lift, SECTIONS[self.section], 24., WHITE);
        text(&child, x, 156. + lift, ABOUT[self.section], 16., MUTED);
        let mut rows = Rows {
            ui: &mut child,
            x,
            w,
            y: 182. + lift,
            // This section has one row more than fits otherwise.
            step: if self.section == 1 { 54. } else { STEP },
            locked: None,
        };
        match self.section {
            0 => self.general(&mut rows),
            1 => self.recording(&mut rows),
            2 => self.beside(&mut rows),
            3 => self.sound(&mut rows),
            4 => self.shortcuts(&mut rows),
            5 => self.storage(&mut rows),
            6 => self.appearance(&mut rows),
            _ => self.this_pc(&mut rows),
        }
    }
    /// Tests, renders and measurements never touch the user's settings.
    pub(super) fn saves(&self) -> bool {
        !cfg!(test) && self.review.is_none() && self.draws.is_none()
    }
    fn keep(&mut self, saved: bool) {
        if !saved {
            self.notice = "This change applies to this session only".into();
        }
    }
    fn general(&mut self, rows: &mut Rows) {
        // The registry is read once a second at most.
        let now = rows.ui.input(|i| i.time);
        let starts = match self.starts {
            Some((on, at)) if now - at < 1. => on,
            _ => {
                let on = advanced::startup::enabled();
                self.starts = Some((on, now));
                on
            }
        };
        if rows.switch(
            "Start with Windows",
            "Waits quietly beside the clock, without a window.",
            starts,
        ) {
            if !advanced::startup::set(!starts) {
                self.notice = "Windows did not allow this change".into();
            }
            self.starts = None;
        }
        let mut next = self.recorder.advanced;
        if rows.switch(
            "Start replay by itself",
            "Clips are ready as soon as Vesper starts. Records the desktop until you play.",
            next.begin,
        ) {
            next.begin = !next.begin;
            // No game is open yet at that time, so the desktop stands in.
            if next.begin && !self.recorder.automation.follow {
                let mut auto = self.recorder.automation;
                auto.follow = true;
                self.recorder.automate(auto);
            }
        }
        self.advance(next);
        let Some(lib) = &mut self.shelf else {
            return;
        };
        let smart = lib.details.smart;
        let status = lib.details.status();
        let hint = if status.is_empty() {
            "Names clips on this PC while you are not playing."
        } else {
            &status
        };
        let changed = rows
            .switch("Smart Titles", hint, smart)
            .then(|| lib.details.set_smart(!smart));
        let extras = &mut self.recorder.extras;
        let before = extras.clone();
        if rows.switch(
            "Clip sounds",
            "A soft sound when a clip is saved or a recording starts.",
            extras.chime,
        ) {
            extras.chime = !extras.chime;
        }
        if rows.switch(
            "Notes on screen",
            "“Clip saved” in the corner. Never part of a clip. Not over exclusive fullscreen.",
            extras.notice,
        ) {
            extras.notice = !extras.notice;
        }
        if rows.switch(
            "Clips without overlap",
            "A clip begins where the last one ended, if you save twice in a row.",
            extras.fresh,
        ) {
            extras.fresh = !extras.fresh;
        }
        if rows.switch(
            "Keep what came before a recording",
            "Saves the replay as a clip when you start a recording.",
            extras.lead,
        ) {
            extras.lead = !extras.lead;
        }
        if rows.switch(
            "Frame number on the timeline",
            "Shows where the playhead is, with buttons to move one frame at a time.",
            extras.frames,
        ) {
            extras.frames = !extras.frames;
        }
        const LENGTHS: [(u32, &str); 4] = [
            (10, "10 seconds"),
            (15, "15 seconds"),
            (20, "20 seconds"),
            (30, "30 seconds"),
        ];
        if let Some(short) = rows.choice(
            "Short clip",
            "Saved by its own shortcut, whatever the replay length is.",
            extras.short,
            &LENGTHS,
        ) {
            extras.short = short;
        }
        if rows.button(
            "Tour",
            "Shows the pages, Settings and how to edit in Studio.",
            "Take the tour",
            false,
        ) {
            self.tour = Some(tour::Tour::ask(true));
        }
        let saved = *extras == before || extras.save();
        self.keep(saved && changed != Some(false));
    }
    fn advance(&mut self, next: advanced::Advanced) {
        if next != self.recorder.advanced {
            self.recorder.advanced = next;
            let saved = !self.saves() || next.store();
            self.keep(saved);
        }
    }
    fn beside(&mut self, rows: &mut Rows) {
        rows.locked = (self.recorder.active).then_some("Stop capture to change this.");
        let extras = &mut self.recorder.extras;
        let before = extras.clone();
        if rows.switch(
            "Input overlay",
            "Remembers the game keys and buttons you press. Chat inside a game counts too.",
            extras.inputs,
        ) {
            extras.inputs = !extras.inputs;
        }
        // Looked for once, when this page is first seen.
        let found = self.webcams.get_or_insert_with(|| {
            let (tx, rx) = std::sync::mpsc::channel();
            let ctx = rows.ui.ctx().clone();
            std::thread::spawn(move || {
                let _ = tx.send(live::cameras());
                ctx.request_repaint();
            });
            Webcams {
                names: vec![],
                asked: Some(rx),
            }
        });
        if let Some(Ok(names)) = found.asked.as_ref().map(|rx| rx.try_recv()) {
            (found.names, found.asked) = (names, None);
        }
        let mut names = found.names.clone();
        // One that is not plugged in stays chosen.
        if !extras.webcam.is_empty() && !names.contains(&extras.webcam) {
            names.push(extras.webcam.clone());
        }
        let short: Vec<_> = names.iter().map(|n| recorder::short(n, 22)).collect();
        let mut options = vec![(0, "Off")];
        options.extend(short.iter().enumerate().map(|(i, n)| (i + 1, n.as_str())));
        let now = names
            .iter()
            .position(|n| *n == extras.webcam)
            .map_or(0, |i| i + 1);
        let hint = if found.asked.is_none() && names.is_empty() {
            "No webcam found."
        } else {
            "The camera is on only while capture runs."
        };
        if let Some(i) = rows.choice("Webcam", hint, now, &options) {
            extras.webcam = i.checked_sub(1).map_or(String::new(), |i| names[i].clone());
        }
        if rows.switch(
            "Real light for HDR",
            "Remembers how bright a game in HDR is. HDR exports then need no guess. Costs a little speed.",
            extras.light,
        ) {
            extras.light = !extras.light;
        }
        let saved = *extras == before || extras.save();
        self.keep(saved);
    }
    fn recording(&mut self, rows: &mut Rows) {
        let active = self.recorder.active;
        rows.locked = active.then_some("Stop capture to change this.");
        let mut p = self.recorder.profile;
        let rates = RATES.map(|r| (r, format!("{r} fps")));
        let rates: Vec<_> = (rates.iter())
            .filter(|(r, _)| p.lines < 2160 || *r <= 120)
            .map(|(r, l)| (*r, l.as_str()))
            .collect();
        if let Some(v) = rows.choice("Frame rate", "More frames look smoother.", p.fps, &rates) {
            p.fps = v;
        }
        const LINES: [(u16, &str); 4] = [
            (720, "720p"),
            (1080, "1080p"),
            (1440, "1440p"),
            (2160, "4K"),
        ];
        if let Some(v) = rows.choice(
            "Resolution",
            "Never more than your screen has. Finer clips need more space and a stronger card.",
            p.lines,
            &LINES,
        ) {
            // Each size has a bitrate that suits it. It can be changed after.
            (p.lines, p.mbps) = (v, recorder::suited(v));
            p = p.fitted();
        }
        const BITRATES: [(u16, &str); 5] = [
            (25, "25 Mbps"),
            (40, "40 Mbps"),
            (60, "60 Mbps"),
            (90, "90 Mbps"),
            (120, "120 Mbps"),
        ];
        if let Some(v) = rows.choice(
            "Bitrate",
            "The most a busy scene may use. Calm scenes need less.",
            p.mbps,
            &BITRATES,
        ) {
            p.mbps = v;
            p = p.fitted();
        }
        const LENGTHS: [(u16, &str); 4] = [
            (15, "15 seconds"),
            (30, "30 seconds"),
            (60, "60 seconds"),
            (120, "120 seconds"),
        ];
        let most = if p.mbps > 60 { 3 } else { 4 };
        let hint = format!(
            "Kept in memory, which takes up to {} MB with these settings.{}",
            p.memory(),
            if most == 3 {
                " 120 seconds needs 60 Mbps or less."
            } else {
                ""
            }
        );
        if let Some(v) = rows.choice("Replay length", &hint, p.seconds, &LENGTHS[..most]) {
            p.seconds = v;
        }
        self.recorder.adopt(p);
        let mut next = self.recorder.advanced;
        if let Some(v) = rows.choice(
            "Encoder effort",
            "Quality looks slightly better in fast scenes and works the encoder four times as hard.",
            next.effort,
            &advanced::EFFORTS,
        ) {
            next.effort = v;
        }
        if let Some(v) = rows.choice(
            "Picture quality",
            "How good a calm scene must look before bits are saved.",
            next.quality,
            &advanced::QUALITIES,
        ) {
            next.quality = v;
        }
        if rows.switch(
            "Favour dark areas",
            "Moves bits to shadows and smooth surfaces (adaptive quantisation).",
            next.adaptive,
        ) {
            next.adaptive = !next.adaptive;
        }
        if rows.switch(
            "Show the pointer",
            "In recordings of the desktop. Games draw their own.",
            next.cursor,
        ) {
            next.cursor = !next.cursor;
        }
        self.advance(next);
        const PRIORITIES: [(u8, &str); 3] = [(0, "Automatic"), (1, "Game first"), (2, "Standard")];
        if let Some(v) = rows.choice(
            "Priority",
            "Game first gives way when the GPU is full.",
            self.recorder.priority as u8,
            &PRIORITIES,
        ) {
            self.recorder.prefer(
                [
                    recorder::Priority::Auto,
                    recorder::Priority::Game,
                    recorder::Priority::Standard,
                ][v as usize],
            );
        }
        let old = self.recorder.automation;
        let mut auto = old;
        if rows.switch(
            "Find games",
            "Selects the game you are playing without being asked.",
            auto.detect,
        ) {
            auto.detect = !auto.detect;
        }
        const DESKTOP: &str = "Record the desktop too";
        let hint = "Switches to the desktop whenever no game is in front.";
        let screens = detect::screens();
        if screens.len() < 2 {
            if rows.switch(DESKTOP, hint, auto.follow) {
                auto.follow = !auto.follow;
            }
        } else {
            // Automatic is the screen with the game, or else the main one.
            let mut names = vec![(None, "Off".to_string()), (Some(0), "Automatic".into())];
            names.extend((screens.iter()).map(|(n, w, h)| {
                let kind = if h > w { "Portrait" } else { "Screen" };
                (Some(*n), format!("{kind} {n}  ·  {w} × {h}"))
            }));
            let options: Vec<_> = names.iter().map(|(n, s)| (*n, s.as_str())).collect();
            // One that was unplugged counts as automatic, but stays chosen.
            let there = screens.iter().any(|s| s.0 == auto.screen);
            let now = auto.follow.then_some(if there { auto.screen } else { 0 });
            if let Some(v) = rows.choice(DESKTOP, hint, now, &options) {
                auto.follow = v.is_some();
                auto.screen = v.unwrap_or(auto.screen);
            }
        }
        if auto != old {
            self.recorder.automate(auto);
        }
    }
    fn sound(&mut self, rows: &mut Rows) {
        let active = self.recorder.active;
        rows.locked = active.then_some("Stop capture to change this.");
        const HINTS: [&str; TRACKS.len()] = [
            "The game, or the whole PC while no game is open.",
            "Your voice.",
            "Your friends. Discord gets its own track.",
            "Music and browsers: Spotify, YouTube and others.",
        ];
        for (i, name) in TRACKS.iter().enumerate() {
            let on = self.recorder.route(i);
            if rows.switch(name, HINTS[i], on) {
                self.recorder.set_route(i, !on);
            }
        }
        let mut next = self.recorder.advanced;
        if let Some(v) = rows.choice(
            "Clean up my voice",
            "Removes hum and room noise from clips and streams, not long recordings.",
            next.clean,
            &advanced::CLEANS,
        ) {
            next.clean = v;
        }
        if let Some(v) = rows.choice(
            "Sound quality",
            "For each track. 192 kbps is hard to tell from the original.",
            next.sound,
            &advanced::SOUNDS,
        ) {
            next.sound = v;
        }
        self.advance(next);
        rows.locked = None;
        if rows.button(
            "Microphone and levels",
            "Choose the microphone and balance the tracks in the mix.",
            "Open mixer",
            false,
        ) {
            self.go(2);
            self.recorder.mixer.refresh();
        }
    }
    fn shortcuts(&mut self, rows: &mut Rows) {
        const HINTS: [&str; 6] = [
            "Saves the replay.",
            "Saves only the last few seconds.",
            "Starts or stops a recording to disk.",
            "Marks this moment. It shows on the timeline of the clip.",
            "Turns your microphone off or on in the capture.",
            "Saves a picture of the game.",
        ];
        rows.locked = self
            .recorder
            .active
            .then_some("Stop capture to change this.");
        for (slot, hint) in HINTS.iter().enumerate() {
            let (name, key) = if slot == 0 {
                ("Save clip", Some(self.recorder.hotkey))
            } else {
                (
                    extras::ACTIONS[slot - 1].0,
                    self.recorder.extras.keys[slot - 1],
                )
            };
            let r = rows.line(name, hint, 230.);
            let label = key.map_or("Not set".into(), |k| k.label());
            let hit = rows
                .ui
                .add_enabled_ui(rows.locked.is_none(), |ui| button(ui, r, label, false))
                .inner;
            if hit {
                self.recorder.editor.begin_for(slot);
            }
        }
        if let Some(pad) = rows.choice(
            "Save clip with a controller",
            "Press both together. The game gets them too.",
            self.recorder.extras.pad,
            &extras::PADS,
        ) {
            self.recorder.extras.pad = pad;
            self.recorder.extras.save();
        }
        let y = rows.y + 26.;
        text(rows.ui, rows.x, y, "In this window", 18., WHITE);
        for (i, (key, what)) in [
            ("Ctrl 1–5", "Change tab"),
            ("Esc", "Close"),
            ("F11", "Fullscreen"),
            ("Tab", "Next control"),
            ("Space", "Press it"),
        ]
        .into_iter()
        .enumerate()
        {
            let x = rows.x + i as f32 * 196.;
            let cap = rect(x, y + 24., 84., 32.);
            surface(rows.ui, cap, 9, Surface::Well);
            rows.ui.painter().text(
                cap.center(),
                Align2::CENTER_CENTER,
                key,
                FontId::proportional(15.),
                WHITE,
            );
            text(rows.ui, cap.right() + 11., cap.center().y, what, 15., MUTED);
        }
    }
    fn storage(&mut self, rows: &mut Rows) {
        let Some(lib) = &mut self.shelf else {
            return;
        };
        let folder = lib.root.display().to_string();
        if rows.button(
            "Clip folder",
            &recorder::short(&folder, 84),
            "Choose folder",
            false,
        ) {
            lib.choose(rows.ui.ctx(), &mut self.recorder);
        }
        const LIMITS: [(Option<u32>, &str); 6] = [
            (None, "No limit"),
            (Some(500), "500 GB"),
            (Some(250), "250 GB"),
            (Some(100), "100 GB"),
            (Some(50), "50 GB"),
            (Some(25), "25 GB"),
        ];
        let limit = self.pending_limit.unwrap_or(lib.limit);
        let used = lib.used();
        if let Some(next) = rows.choice(
            "Limit",
            "The oldest clips go to the Recycle Bin. Starred and named ones stay.",
            limit,
            &LIMITS,
        ) {
            // A limit that would move clips right now waits for a second yes.
            if next.is_some_and(|gb| f64::from(gb) < used) {
                self.pending_limit = Some(next);
            } else {
                self.pending_limit = None;
                lib.set_limit(rows.ui.ctx(), next);
            }
        }
        if let Some(Some(gb)) = self.pending_limit {
            let over = used - f64::from(gb);
            if rows.button(
                "This limit is below what you use now",
                "Nothing moves until you confirm.",
                &format!("Recycle {over:.1} GB"),
                true,
            ) {
                self.pending_limit = None;
                lib.set_limit(rows.ui.ctx(), Some(gb));
            }
        }
        let (x, y, w) = (rows.x, rows.y + 24., rows.w);
        let count = lib.count();
        text(
            rows.ui,
            x,
            y,
            format!("{used:.1} GB in {count} clips"),
            18.,
            WHITE,
        );
        if let Some(gb) = lib.limit {
            let part = (used / f64::from(gb)) as f32;
            right(
                rows.ui,
                x + w,
                y,
                format!("{:.0}%", part * 100.),
                17.,
                MUTED,
            );
            glass::meter(rows.ui, rect(x, y + 22., w, 16.), part);
        }
        // The games that take the most room.
        let games = lib.weights();
        let most = games.first().map_or(1., |g| g.1).max(0.01);
        let top = y + if lib.limit.is_some() { 72. } else { 44. };
        for (i, (game, gb)) in games.iter().take(6).enumerate() {
            let y = top + i as f32 * 34.;
            let name = if game.is_empty() { "No game" } else { game };
            text(rows.ui, x, y, recorder::short(name, 26), 16., MUTED);
            let bar = rect(x + 240., y - 5., (w - 360.) * (gb / most) as f32, 10.);
            rows.ui
                .painter()
                .rect_filled(bar, 5, Color32::from_white_alpha(120));
            right(rows.ui, x + w, y, format!("{gb:.1} GB"), 16., WHITE);
        }
    }
    fn appearance(&mut self, rows: &mut Rows) {
        let owner = self.shelf.as_ref().map_or(0, |lib| lib.owner);
        let save = self.saves();
        let (x, y, w) = (rows.x, rows.y + 4., rows.w);
        let (error, bottom) = self
            .workspace
            .papers(rows.ui, rect(x, y, w, 0.), owner, save);
        if let Some(error) = error {
            self.notice = error.into();
        }
        rows.y = bottom + 14.;
        const DIMS: [(u8, &str); 4] = [(0, "Bright"), (1, "Softer"), (2, "Dim"), (3, "Dark")];
        let status = self.workspace.picture_hint(rows.ui.ctx());
        let hint = if status.is_empty() {
            "How much light it gives. Pictures stay out of your clips."
        } else {
            status
        };
        let now = self.workspace.dim();
        if let Some(v) = rows.choice("Brightness", hint, now, &DIMS)
            && let Some(error) = self.workspace.set_dim(rows.ui.ctx(), v, save)
        {
            self.notice = error.into();
        }
        use optics::Quality;
        if let Some(mode) = rows.choice(
            "Liquid Glass",
            "Automatic rests while another window is in front.",
            self.glass_quality as u8,
            &[
                (Quality::Adaptive as u8, "Automatic"),
                (Quality::Full as u8, "Always on"),
                (Quality::Light as u8, "Simple"),
            ],
        ) {
            self.glass_quality = [Quality::Adaptive, Quality::Full, Quality::Light][mode as usize];
            let file = library::settings().join("glass.json");
            let saved = !self.saves() || library::store(&file, &self.glass_quality).is_ok();
            self.keep(saved);
        }
        if let Some(scale) = rows.choice(
            "Size",
            "Automatic uses 90% in large maximised windows.",
            self.ui_scale,
            &density::Scale::OPTIONS,
        ) {
            self.ui_scale = scale;
            let saved = !self.saves() || scale.store().is_ok();
            self.keep(saved);
            rows.ui.ctx().request_repaint();
        }
    }
    fn this_pc(&mut self, rows: &mut Rows) {
        let Some(lib) = &self.shelf else {
            return;
        };
        let folder = lib.root.clone();
        // Vesper only goes online for this when it is asked.
        use update::State;
        let state = self.updates.state();
        let version = env!("CARGO_PKG_VERSION");
        let (hint, label) = match &state {
            State::Idle => (
                format!("This is version {version}. Asks GitHub once."),
                "Check for updates",
            ),
            State::Checking => ("Asking GitHub…".into(), "Checking…"),
            State::Newest => (format!("Version {version} is the newest."), "Check again"),
            State::Found(r) => (format!("Version {} is there.", r.version), "Download"),
            State::Loading(part) => (format!("Downloading {:.0}%", part * 100.), "Downloading…"),
            State::Ready(_) if self.recorder.active => (
                "Stop capture first. Vesper has to close for a moment.".into(),
                "Update",
            ),
            State::Ready(_) => (
                "Vesper closes for a moment and opens again.".into(),
                "Update",
            ),
            State::Failed(why) => (why.clone(), "Try again"),
        };
        let lit = matches!(state, State::Found(_) | State::Ready(_));
        if rows.button("Updates", &hint, label, lit) {
            let ctx = rows.ui.ctx().clone();
            let wake = move || ctx.request_repaint();
            match state {
                State::Checking | State::Loading(_) => {}
                State::Found(release) => self.updates.load(release, wake),
                State::Ready(setup) => {
                    if !self.recorder.active && self.updates.apply(&setup).is_err() {
                        self.notice = "The setup did not start".into();
                    }
                }
                _ => self.updates.check(wake),
            }
        }
        let looking = self.hardware.is_some();
        if rows.button(
            "Settings for this PC",
            "Looks at the graphics card, memory and screen, and suggests what fits.",
            if looking {
                "Looking…"
            } else {
                "Re-detect hardware"
            },
            false,
        ) && !looking
        {
            self.look_at_pc(rows.ui.ctx(), true);
        }
        let care = self.care.as_ref().map(|(task, job)| (*task, job.report()));
        for (name, hint, label, task) in [
            (
                "Check this PC",
                "Looks for anything that would stop Vesper from recording.",
                "Check",
                "check",
            ),
            (
                "Report",
                "Everything someone needs to help you, without names or clips.",
                "Make report",
                "report",
            ),
            (
                "Back up settings",
                "A copy in “Vesper backups” in your clip folder.",
                "Back up",
                "backup",
            ),
            (
                "Restore settings",
                "Goes back to the newest copy.",
                "Restore",
                "restore",
            ),
        ] {
            let sure =
                task == "restore" && self.restore_sure.is_some_and(|t| t.elapsed().as_secs() < 5);
            let label = if sure { "Restore now?" } else { label };
            let hint = match &care {
                Some((of, (message, code))) if *of == task => answer(task, message, *code),
                _ => hint.to_owned(),
            };
            if rows.button(name, &hint, label, sure)
                && care.as_ref().is_none_or(|(_, (_, code))| code.is_some())
            {
                if task == "restore" && !sure {
                    self.restore_sure = Some(Instant::now());
                    continue;
                }
                self.restore_sure = None;
                let args = vec![task.into(), folder.clone().into()];
                let message = "Working…".into();
                let job = join::Job::launch(rows.ui.ctx(), "care", args, vec![], message, |code| {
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
        // Renders for review keep the same numbers every time.
        if self.saves() {
            let now = rows.ui.input(|i| i.time);
            self.cost.look(now, self.recorder.process());
            rows.ui.ctx().request_repaint_after(Duration::from_secs(1));
        }
        let y = rows.y + 26.;
        text(rows.ui, rows.x, y, "Vesper uses right now", 18., WHITE);
        let known = self.cost.known;
        for (i, (name, part)) in [
            ("Recording", self.cost.recorder),
            ("This window", self.cost.window),
        ]
        .into_iter()
        .enumerate()
        {
            let y = y + 32. + i as f32 * 28.;
            text(rows.ui, rows.x, y, name, 16., MUTED);
            let value = if part.megabytes == 0. {
                "Nothing. Capture is off.".into()
            } else if known {
                format!(
                    "{:.1}% of the processor   ·   {:.0} MB",
                    part.cpu, part.megabytes
                )
            } else {
                format!("{:.0} MB", part.megabytes)
            };
            text(rows.ui, rows.x + 170., y, value, 16., WHITE);
        }
        let y = y + 112.;
        text(
            rows.ui,
            rows.x,
            y,
            format!("Vesper {}", env!("CARGO_PKG_VERSION")),
            18.,
            WHITE,
        );
        text(
            rows.ui,
            rows.x,
            y + 26.,
            "Everything stays on this PC. Nothing leaves it unless you go live.",
            15.,
            MUTED,
        );
    }
}
fn answer(task: &str, message: &str, code: Option<i32>) -> String {
    match (task, code) {
        ("check", Some(0)) => "This PC is ready to capture.",
        ("check", Some(5)) => "Something needs attention. The report has the details.",
        ("report", Some(0)) => "Saved in “Vesper backups” in your clip folder.",
        ("backup", Some(0)) => "Saved in “Vesper backups” in your clip folder.",
        ("restore", Some(0)) => "Restored. Quit and open Vesper again.",
        _ => message,
    }
    .into()
}
