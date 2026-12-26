//! What this PC can do, and settings which keep games smooth on it. Nothing
//! is changed until someone agrees.
use super::*;
use advanced::Advanced;
use recorder::{Priority, Profile};
use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc::Receiver,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Maker {
    Nvidia,
    Amd,
    Intel,
    #[default]
    Other,
}
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Hardware {
    pub processor: String,
    pub threads: u32,
    pub memory_gb: u32,
    pub card: String,
    pub maker: Maker,
    /// Memory of the card itself. Next to none for one inside the processor.
    pub card_gb: f32,
    pub width: u32,
    pub height: u32,
    pub hertz: u32,
    pub hdr: bool,
    pub laptop: bool,
    /// Tried with a few pictures each.
    pub h264: bool,
    pub hevc: bool,
    pub av1: bool,
    pub ten_bits: bool,
    /// Who encodes a recording, found by trying.
    pub records: String,
    /// It is AMD's own library, which has all of Vesper's settings.
    pub own_amd: bool,
    /// Free space where clips go.
    pub free_gb: u32,
}
/// Settings that this is about.
#[derive(Clone, Copy, PartialEq)]
pub struct Choice {
    pub profile: Profile,
    pub advanced: Advanced,
    pub priority: Priority,
    pub glass: optics::Quality,
    pub limit: Option<u32>,
    /// Gigabytes of clips there are.
    pub used: u32,
}
/// How much a game leaves for recording it.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
pub enum Class {
    Low,
    Middle,
    High,
}
/// One row: what it is, the setting now, the one that fits, and why.
pub struct Row {
    pub name: &'static str,
    pub now: String,
    pub then: String,
    pub why: String,
    set: fn(&mut Choice, &Choice),
    pub on: bool,
}

unsafe extern "C" {
    fn vesper_card(name: *mut u16, count: usize, vendor: *mut u32, bytes: *mut u64) -> i32;
}
fn text_of(words: &[u16]) -> String {
    let end = words.iter().position(|c| *c == 0).unwrap_or(words.len());
    String::from_utf16_lossy(&words[..end]).trim().into()
}
/// The card that games and recordings use: name, maker and memory.
fn main_card() -> Option<(String, Maker, u64)> {
    let (mut name, mut vendor, mut bytes) = ([0; 128], 0, 0);
    if unsafe { vesper_card(name.as_mut_ptr(), 128, &mut vendor, &mut bytes) } == 0 {
        return None;
    }
    let maker = match vendor {
        0x10de => Maker::Nvidia,
        0x1002 => Maker::Amd,
        0x8086 => Maker::Intel,
        _ => Maker::Other,
    };
    Some((text_of(&name), maker, bytes))
}
pub fn maker() -> Maker {
    main_card().map_or(Maker::Other, |c| c.1)
}
impl Hardware {
    /// Look at everything. Trying the encoders takes a second or two.
    pub fn look(clips: &Path) -> Self {
        use windows_sys::Win32::{
            Graphics::Gdi::*,
            System::{
                Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS},
                SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
            },
        };
        let mut own = Self {
            threads: std::thread::available_parallelism().map_or(1, |n| n.get() as u32),
            processor: processor(),
            hdr: work::hdr(),
            ..Default::default()
        };
        unsafe {
            let mut memory: MEMORYSTATUSEX = std::mem::zeroed();
            memory.dwLength = size_of_val(&memory) as u32;
            if GlobalMemoryStatusEx(&mut memory) != 0 {
                // A little of it is kept from Windows.
                own.memory_gb = (memory.ullTotalPhys as f64 / f64::from(1 << 30)).ceil() as u32;
            }
            let mut mode: DEVMODEW = std::mem::zeroed();
            mode.dmSize = size_of_val(&mode) as u16;
            if EnumDisplaySettingsW(std::ptr::null(), ENUM_CURRENT_SETTINGS, &mut mode) != 0 {
                (own.width, own.height) = (mode.dmPelsWidth, mode.dmPelsHeight);
                own.hertz = mode.dmDisplayFrequency;
            }
            let mut power: SYSTEM_POWER_STATUS = std::mem::zeroed();
            // 128 means that there is no battery, 255 that nobody knows.
            own.laptop = GetSystemPowerStatus(&mut power) != 0 && power.BatteryFlag < 128;
        }
        if let Some((card, maker, bytes)) = main_card() {
            (own.card, own.maker) = (card, maker);
            own.card_gb = (bytes as f64 / f64::from(1 << 30)) as f32;
        }
        let recorder = work::who_records();
        own.records = recorder.name().into();
        own.own_amd = matches!(recorder, work::Records::Amd(_));
        let [h264, hevc, av1] = work::encoders();
        (own.h264, own.hevc, own.av1) = (h264, hevc, av1);
        own.ten_bits = work::tall();
        own.free_gb = (work::space(clips).unwrap_or(0) / 1_000_000_000) as u32;
        own
    }
    pub fn class(&self) -> Class {
        // The card decides, then the processor and memory can hold it back.
        let card = match self.card_gb {
            gb if gb >= 9.5 => Class::High,
            gb if gb >= 5.5 => Class::Middle,
            _ => Class::Low,
        };
        let rest = match (self.threads, self.memory_gb) {
            (12.., 15..) => Class::High,
            (6.., 12..) => Class::Middle,
            _ => Class::Low,
        };
        if card < rest { card } else { rest }
    }
    /// The settings that fit. `now` keeps whatever this is not about.
    pub fn fit(&self, now: &Choice) -> Choice {
        let (class, nvidia) = (self.class(), self.maker == Maker::Nvidia);
        let mut best = *now;
        // NVIDIA's encoder is a part of its own. The others share more with
        // the game, and most screens show no more than this anyway.
        best.profile.fps = match class {
            _ if !self.h264 => 30,
            // Someone who chose more than that has a reason.
            Class::High if nvidia && now.profile.fps > 120 => now.profile.fps,
            Class::High if self.hertz >= 100 && nvidia => 120,
            // AMD's encoder is a part of its own as well. Nobody measured what
            // it costs a game, so it is not suggested, and not taken away.
            Class::High if self.own_amd => now.profile.fps.clamp(60, 120),
            Class::Low if self.threads < 6 => 30,
            _ => 60,
        };
        // Finer pictures are up to the user, except where they cost the game.
        if class == Class::Low {
            best.profile.lines = now.profile.lines.min(1080);
        }
        best.profile.mbps = match class {
            Class::Low => 25,
            _ => now.profile.mbps.max(40),
        };
        // The past seconds are held in memory.
        best.profile.seconds = match self.memory_gb {
            0..=9 => 30,
            _ => 60,
        };
        best.advanced.effort = if nvidia && class == Class::High {
            now.advanced.effort.max(3)
        } else {
            1
        };
        best.priority = match class {
            Class::Low => Priority::Game,
            _ => Priority::Auto,
        };
        best.glass = match class {
            Class::Low => optics::Quality::Light,
            _ => optics::Quality::Adaptive,
        };
        // Someone with a limit has thought about it. A new one never lets go
        // of clips that are there already.
        if now.limit.is_none() && self.free_gb < 60 {
            let room = now.used + self.free_gb / 2;
            best.limit = (LIMITS.into_iter()).rfind(|gb| *gb <= room && *gb > now.used + 5);
        }
        best
    }
    /// What would change, and why.
    pub fn rows(&self, now: &Choice) -> Vec<Row> {
        let best = self.fit(now);
        let mut rows = vec![];
        let mut add = |name, a: String, b: String, why: &str, set: fn(&mut Choice, &Choice)| {
            if a != b {
                rows.push(Row {
                    name,
                    now: a,
                    then: b,
                    why: why.into(),
                    set,
                    on: true,
                });
            }
        };
        let class = self.class();
        let why = match best.profile.fps {
            120 => format!(
                "Your screen shows {} a second, and this card has room for it",
                self.hertz
            ),
            30 if !self.h264 => "No encoder in this PC was found, so as little as possible".into(),
            30 => "Leaves as much as possible to the game".into(),
            _ if now.profile.fps > 60 => "Smooth in any player, and leaves more to the game".into(),
            _ => "Twice as smooth, at hardly any cost here".into(),
        };
        let fps = |p: &Profile| format!("{} fps", p.fps);
        add(
            "Frame rate",
            fps(&now.profile),
            fps(&best.profile),
            &why,
            |c, b| c.profile.fps = b.profile.fps,
        );
        add(
            "Resolution",
            now.profile.name(),
            best.profile.name(),
            "Larger pictures take a lot from the game on this card",
            |c, b| c.profile.lines = b.profile.lines,
        );
        let why = if best.profile.mbps < now.profile.mbps {
            "Less work for the disk and the encoder"
        } else {
            "Sharp in fast scenes too"
        };
        let mbps = |p: &Profile| format!("{} Mbps", p.mbps);
        add(
            "Bitrate",
            mbps(&now.profile),
            mbps(&best.profile),
            why,
            |c, b| c.profile.mbps = b.profile.mbps,
        );
        let size = |p: &Profile| u32::from(p.mbps) * u32::from(p.seconds) / 8;
        let why = format!(
            "The past is kept in memory. This takes {} MB of your {} GB",
            size(&best.profile),
            self.memory_gb
        );
        let long = |p: &Profile| format!("{} s", p.seconds);
        // Someone with memory to spare may keep more than this.
        if best.profile.seconds < now.profile.seconds && self.memory_gb < 12
            || best.profile.seconds > now.profile.seconds
        {
            add(
                "Replay length",
                long(&now.profile),
                long(&best.profile),
                &why,
                |c, b| c.profile.seconds = b.profile.seconds,
            );
        }
        let effort = |a: &Advanced| {
            let found = advanced::EFFORTS.iter().find(|v| v.0 == a.effort);
            found.map_or(String::new(), |v| v.1.into())
        };
        let why = if best.advanced.effort > now.advanced.effort {
            "The encoder of this card has time to look twice"
        } else {
            "The least work for the card while you play"
        };
        add(
            "Encoder effort",
            effort(&now.advanced),
            effort(&best.advanced),
            why,
            |c, b| c.advanced.effort = b.advanced.effort,
        );
        if class == Class::Low {
            add(
                "Priority",
                now.priority.label().into(),
                best.priority.label().into(),
                "When both want the card, the game gets it",
                |c, b| c.priority = b.priority,
            );
            add(
                "Glass of the window",
                format!("{:?}", now.glass),
                format!("{:?}", best.glass),
                "Vesper's own look costs less",
                |c, b| c.glass = b.glass,
            );
        }
        let limit = |l: Option<u32>| l.map_or("None".into(), |gb| format!("{gb} GB"));
        let why = format!(
            "Only {} GB are free. Beyond this, the oldest clips go to the Recycle Bin",
            self.free_gb
        );
        add(
            "Storage limit",
            limit(now.limit),
            limit(best.limit),
            &why,
            |c, b| {
                c.limit = b.limit;
            },
        );
        rows
    }
    /// What to say about recording on this PC, if anything stands in its way.
    pub fn warning(&self) -> Option<&'static str> {
        if !self.h264 {
            return Some("No video encoder answered. Update the graphics driver, then try again.");
        }
        if self.free_gb < 10 {
            return Some("There is very little space where your clips go.");
        }
        None
    }
    fn lines(&self) -> Vec<(&'static str, String)> {
        let card = if self.card_gb >= 1. {
            format!("{}  ·  {:.0} GB", self.card, self.card_gb)
        } else {
            self.card.clone()
        };
        let mut can: Vec<&str> = vec![];
        for (name, has) in [("H.264", self.h264), ("HEVC", self.hevc), ("AV1", self.av1)] {
            can.extend(has.then_some(name));
        }
        can.extend(self.ten_bits.then_some("HDR"));
        let mut lines = vec![
            ("Graphics", card),
            (
                "Processor",
                format!(
                    "{}  ·  {} threads  ·  {} GB",
                    self.processor, self.threads, self.memory_gb
                ),
            ),
            (
                "Screen",
                format!(
                    "{} × {}  ·  {} Hz{}",
                    self.width,
                    self.height,
                    self.hertz,
                    if self.hdr { "  ·  HDR on" } else { "" }
                ),
            ),
            (
                "Can make",
                if can.is_empty() {
                    "nothing yet".into()
                } else {
                    can.join("  ·  ")
                },
            ),
        ];
        if !self.records.is_empty() {
            lines.insert(1, ("Records with", self.records.clone()));
        }
        lines
    }
}
/// Gigabytes that the storage page offers.
const LIMITS: [u32; 4] = [25, 50, 100, 250];

fn processor() -> String {
    use windows_sys::{Win32::System::Registry::*, core::w};
    let mut name = [0_u16; 128];
    let mut bytes = size_of_val(&name) as u32;
    unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0"),
            w!("ProcessorNameString"),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            name.as_mut_ptr().cast(),
            &mut bytes,
        );
    }
    // Leave out what everyone knows.
    let text = text_of(&name);
    let text = text.split(" @").next().unwrap_or_default();
    ["(R)", "(TM)", " CPU", " 8-Core Processor", " Processor"]
        .iter()
        .fold(text.to_owned(), |t, part| t.replace(part, ""))
}

/// The card with the suggestions.
#[derive(Default)]
pub struct Setup {
    coming: Option<Receiver<Option<Hardware>>>,
    found: Option<(Hardware, Vec<Row>)>,
    pick: bool,
    /// Someone asked for it, so an empty answer is shown too.
    asked: bool,
}
#[derive(serde::Serialize, serde::Deserialize)]
struct Seen {
    version: u32,
    hardware: Option<Hardware>,
}
/// Raise it when the suggestions are worth showing once more to everyone.
const VERSION: u32 = 1;
fn file() -> PathBuf {
    library::settings().join("hardware.json")
}
fn remember(hardware: Option<Hardware>) {
    let seen = Seen {
        version: VERSION,
        hardware,
    };
    let _ = library::store(&file(), &seen);
}
/// Whether nobody was asked yet since these suggestions exist.
pub fn new_here() -> bool {
    library::read::<Seen>(&file()).is_none_or(|s| s.version < VERSION)
}
impl Setup {
    pub fn start(ctx: &Context, clips: PathBuf, asked: bool) -> Self {
        use std::os::windows::process::CommandExt;
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            // Another process, because drivers keep memory of what they tried.
            let ask = || {
                let out = Command::new(join::own_program().ok()?)
                    .creation_flags(0x0800_4000)
                    .args(["--work", "hardware"])
                    .arg(clips)
                    .stdin(std::process::Stdio::null())
                    .output()
                    .ok()?;
                serde_json::from_slice(&out.stdout).ok()
            };
            let _ = tx.send(ask());
            ctx.request_repaint();
        });
        Self {
            coming: Some(rx),
            asked,
            ..Self::default()
        }
    }
    pub fn posed(hardware: Hardware, now: &Choice, pick: bool) -> Self {
        let rows = hardware.rows(now);
        Self {
            found: Some((hardware, rows)),
            pick,
            asked: true,
            coming: None,
        }
    }
}
enum Act {
    Stay,
    Apply,
    Close,
}
/// Draw the card once the answer is there. `map` places the page.
pub fn draw(app: &mut App, ctx: &Context, map: emath::TSTransform, size: Vec2) {
    let Some(mut setup) = app.hardware.take() else {
        return;
    };
    if let Some(rx) = &setup.coming {
        match rx.try_recv() {
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                app.hardware = Some(setup);
                return;
            }
            Ok(Some(found)) => {
                let rows = found.rows(&app.choice());
                // Everything fits, and nobody asked.
                if rows.is_empty() && found.warning().is_none() && !setup.asked {
                    remember(Some(found));
                    return;
                }
                setup.found = Some((found, rows));
            }
            _ => {
                if setup.asked {
                    app.notice = "This PC could not be looked at".into();
                }
                return;
            }
        }
        setup.coming = None;
    }
    let Some((hardware, rows)) = &mut setup.found else {
        return;
    };
    let id = Id::new("hardware");
    let layer = LayerId::new(Order::Foreground, id);
    ctx.set_transform_layer(layer, map);
    let area = Area::new(id).order(Order::Foreground).fixed_pos(Pos2::ZERO);
    let pick = &mut setup.pick;
    let act = Modal::new(id)
        .area(area)
        .frame(Frame::NONE)
        .backdrop_color(Color32::TRANSPARENT)
        .show(ctx, |ui| {
            let design = Rect::from_min_size(Pos2::ZERO, size);
            ui.allocate_rect(design, Sense::click());
            let mut ui = ui.new_child(UiBuilder::new().max_rect(design));
            ui.set_clip_rect((map.inverse() * ctx.screen_rect()).expand(2.));
            card(&mut ui, hardware, rows, pick, size)
        })
        .inner;
    match act {
        Act::Stay => {
            app.hardware = Some(setup);
            return;
        }
        Act::Apply => {
            let mut choice = app.choice();
            let best = hardware.fit(&choice);
            for row in rows.iter().filter(|r| r.on) {
                (row.set)(&mut choice, &best);
            }
            app.choose(ctx, choice);
        }
        Act::Close => {}
    }
    if app.saves() {
        remember(Some(hardware.clone()));
    }
    ctx.request_repaint();
}
fn card(ui: &mut Ui, h: &Hardware, rows: &mut [Row], pick: &mut bool, size: Vec2) -> Act {
    ui.painter()
        .rect_filled(ui.clip_rect(), 0, Color32::from_black_alpha(150));
    const STEP: f32 = 50.;
    let warned = h.warning();
    let high = 210.
        + h.lines().len() as f32 * 25.
        + rows.len().max(1) as f32 * STEP
        + if warned.is_some() { 30. } else { 0. };
    let card = Rect::from_center_size((size * 0.5).to_pos2(), vec2(760., high));
    tour::glassy(ui, card);
    let (x, end) = (card.left() + 34., card.right() - 34.);
    text(ui, x, card.top() + 42., "Settings for this PC", 26., WHITE);
    let mut y = card.top() + 82.;
    for (name, value) in h.lines() {
        text(ui, x, y, name, 15., MUTED);
        text(ui, x + 96., y, recorder::short(&value, 74), 15., WHITE);
        y += 25.;
    }
    if let Some(words) = warned {
        text(ui, x, y + 6., words, 15., Color32::from_rgb(255, 176, 92));
        y += 30.;
    }
    y += 14.;
    if rows.is_empty() {
        text(
            ui,
            x,
            y + 20.,
            "Your settings already suit it. There is nothing to change.",
            17.,
            WHITE,
        );
        y += STEP;
    }
    for (i, row) in rows.iter_mut().enumerate() {
        let r = rect(x - 12., y, end - x + 24., STEP - 6.);
        surface(ui, r, 14, Surface::Well);
        if *pick {
            let hit = ui
                .interact(r, ui.id().with(("hardware-row", i)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            let label = format!("{} {}", row.name, row.then);
            let on = row.on;
            hit.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, true, on, label.clone()));
            if hit.clicked() {
                row.on = !row.on;
            }
            let dot = pos2(r.right() - 22., r.center().y);
            let stroke = Stroke::new(1.5_f32, WHITE);
            ui.painter().circle_stroke(dot, 8., stroke);
            if row.on {
                ui.painter().circle_filled(dot, 4.5, WHITE);
            }
        }
        let ink = if row.on { WHITE } else { MUTED };
        text(ui, x + 4., y + 14., row.name, 16., ink);
        text(
            ui,
            x + 4.,
            y + 32.,
            recorder::short(&row.why, 72),
            13.,
            MUTED,
        );
        let edge = if *pick {
            r.right() - 46.
        } else {
            r.right() - 18.
        };
        right(
            ui,
            edge,
            r.center().y,
            format!("{}  →  {}", row.now, row.then),
            16.,
            ink,
        );
        y += STEP;
    }
    y += 12.;
    let mut act = Act::Stay;
    let any = rows.iter().any(|r| r.on);
    if rows.is_empty() {
        if button(ui, rect(x, y, end - x, 46.), "Close", true) {
            act = Act::Close;
        }
    } else {
        let wide = (end - x - 24.) / 3.;
        let place = |i: f32| rect(x + i * (wide + 12.), y, wide, 46.);
        let apply = ui
            .add_enabled_ui(any, |ui| button(ui, place(0.), "Apply", true))
            .inner;
        if apply {
            act = Act::Apply;
        }
        if button(ui, place(1.), "Customise", *pick) {
            *pick = !*pick;
        }
        if button(ui, place(2.), "Skip", false) {
            act = Act::Close;
        }
    }
    let hint = if *pick {
        "Click a line to leave it as it is."
    } else {
        "Nothing changes until you press Apply. Settings, This PC, shows it again."
    };
    text(ui, x, y + 70., hint, 14., MUTED);
    if ui.input(|i| i.key_pressed(Key::Escape)) {
        act = Act::Close;
    }
    act
}

#[cfg(test)]
pub mod tests {
    use super::*;
    pub fn pc(card: &str, maker: Maker, card_gb: f32, threads: u32, memory_gb: u32) -> Hardware {
        Hardware {
            processor: "Ryzen 7 5800X3D".into(),
            threads,
            memory_gb,
            card: card.into(),
            maker,
            card_gb,
            width: 2560,
            height: 1440,
            hertz: 165,
            h264: true,
            hevc: true,
            free_gb: 400,
            ..Default::default()
        }
    }
    #[test]
    fn amd_cards_say_whose_encoder_records_and_keep_their_rate() {
        let mut card = pc("Radeon RX 7800 XT", Maker::Amd, 15.9, 16, 32);
        card.hertz = 165;
        let mut now = usual();
        now.profile.fps = 120;
        // Through Windows nobody knows, so it stays careful.
        assert_eq!(card.fit(&now).profile.fps, 60);
        (card.own_amd, card.records) = (true, "AMD's own encoder".into());
        assert_eq!(card.fit(&now).profile.fps, 120);
        now.profile.fps = 60;
        assert_eq!(card.fit(&now).profile.fps, 60);
        let lines = card.lines();
        assert!(lines.contains(&("Records with", "AMD's own encoder".into())));
    }
    fn usual() -> Choice {
        Choice {
            profile: Profile::default(),
            advanced: Advanced::default(),
            priority: Priority::Auto,
            glass: optics::Quality::Adaptive,
            limit: None,
            used: 40,
        }
    }
    #[test]
    fn every_kind_of_pc_gets_settings_it_can_hold() {
        let all = [
            (
                pc("GeForce RTX 4070 SUPER", Maker::Nvidia, 11.7, 16, 32),
                Class::High,
                120,
                40,
                60,
            ),
            (
                pc("GeForce RTX 3060 Ti", Maker::Nvidia, 7.8, 12, 16),
                Class::Middle,
                60,
                40,
                60,
            ),
            (
                pc("GeForce GTX 1050 Ti", Maker::Nvidia, 3.9, 8, 16),
                Class::Low,
                60,
                25,
                60,
            ),
            (
                pc("Radeon RX 7800 XT", Maker::Amd, 15.9, 16, 32),
                Class::High,
                60,
                40,
                60,
            ),
            (
                pc("Radeon RX 6600", Maker::Amd, 7.9, 12, 16),
                Class::Middle,
                60,
                40,
                60,
            ),
            (
                pc("Intel Arc A770", Maker::Intel, 15.8, 20, 32),
                Class::High,
                60,
                40,
                60,
            ),
            (
                pc("Intel UHD 620", Maker::Intel, 0.1, 4, 8),
                Class::Low,
                30,
                25,
                30,
            ),
            // A strong card in a PC with little else.
            (
                pc("GeForce RTX 4090", Maker::Nvidia, 23.6, 8, 8),
                Class::Low,
                60,
                25,
                30,
            ),
        ];
        for (pc, class, fps, mbps, seconds) in all {
            assert_eq!(pc.class(), class, "{}", pc.card);
            let best = pc.fit(&usual());
            let p = best.profile;
            assert_eq!(
                (p.fps, p.mbps, p.seconds),
                (fps, mbps, seconds),
                "{}",
                pc.card
            );
            assert!(p.valid() && best.advanced.valid(), "{}", pc.card);
            assert_eq!(best.priority == Priority::Game, class == Class::Low);
            assert!(pc.warning().is_none());
            // Once they are taken over, there is nothing left to suggest.
            assert!(pc.rows(&best).is_empty(), "{}", pc.card);
        }
    }
    #[test]
    fn a_pc_without_an_encoder_is_told_so() {
        let mut pc = pc("Basic Display Adapter", Maker::Other, 0., 4, 8);
        (pc.h264, pc.hevc) = (false, false);
        assert_eq!(pc.fit(&usual()).profile.fps, 30);
        assert!(pc.warning().unwrap().contains("driver"));
        assert_eq!(pc.lines()[3].1, "nothing yet");
    }
    #[test]
    fn choices_of_the_user_are_kept_and_explained() {
        let pc = pc("GeForce RTX 4070 SUPER", Maker::Nvidia, 11.7, 16, 32);
        let mut now = usual();
        now.profile.seconds = 120;
        now.profile.mbps = 25;
        now.limit = Some(250);
        now.advanced.sound = 320;
        let rows = pc.rows(&now);
        // A longer replay is a wish, and there is memory for it.
        assert!(
            rows.iter()
                .all(|r| r.name != "Replay length" && r.name != "Storage limit")
        );
        assert!(
            rows.iter()
                .all(|r| !r.why.is_empty() && r.now != r.then && r.on)
        );
        let best = pc.fit(&now);
        let mut one = now;
        (rows[0].set)(&mut one, &best);
        assert!(one != now && one.advanced.sound == 320 && one.limit == Some(250));
        // Higher settings stay on a PC that can hold them.
        (now.profile.fps, now.profile.mbps, now.advanced.effort) = (240, 60, 5);
        assert!(pc.rows(&now).is_empty());
        // Little space gets a limit, but never one that clips are over now.
        let small = Hardware { free_gb: 50, ..pc };
        assert_eq!(small.fit(&usual()).limit, Some(50));
        let many = Choice {
            used: 90,
            ..usual()
        };
        assert_eq!(small.fit(&many).limit, Some(100));
        let more = Choice {
            used: 97,
            ..usual()
        };
        assert_eq!(small.fit(&more).limit, None);
        let tiny = Hardware {
            free_gb: 6,
            ..small
        };
        assert!(tiny.warning().is_some());
    }
}
