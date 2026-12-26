//! Offline Live scene. Only geometry and the optional backdrop are persisted.
//! Camera selection, frames and activation never enter replay or tray snapshots.
use super::*;
use std::{ffi::c_void, path::PathBuf, sync::mpsc};

unsafe extern "C" {
    fn vesper_cameras(
        out: *mut c_void,
        add: extern "C" fn(*mut c_void, *const u16, *const u16),
    ) -> i32;
    fn vesper_camera_start(id: *const u16) -> *mut c_void;
    fn vesper_camera_stop(handle: *mut c_void);
    fn vesper_camera_frame(
        handle: *mut c_void,
        dst: *mut u8,
        capacity: u32,
        w: *mut u32,
        h: *mut u32,
        interval: u32,
    ) -> i32;
}
struct Device {
    name: String,
    id: Vec<u16>,
}
extern "C" fn add_device(out: *mut c_void, name: *const u16, id: *const u16) {
    unsafe fn wide(p: *const u16) -> Vec<u16> {
        let mut n = 0;
        unsafe {
            while *p.add(n) != 0 {
                n += 1;
            }
            std::slice::from_raw_parts(p, n + 1).to_vec()
        }
    }
    unsafe {
        let devices = &mut *out.cast::<Vec<Device>>();
        let name = wide(name);
        devices.push(Device {
            name: String::from_utf16_lossy(&name[..name.len() - 1]),
            id: wide(id),
        });
    }
}

/// The names of all webcams. Opens none of them. Slow, so not for the window's
/// thread.
pub fn cameras() -> Vec<String> {
    let mut list = Vec::<Device>::new();
    unsafe { vesper_cameras((&mut list as *mut Vec<Device>).cast(), add_device) };
    list.into_iter().map(|d| d.name).collect()
}

struct Feed {
    handle: *mut c_void,
    pixels: Vec<u8>,
    size: [u32; 2],
    sequence: u64,
    texture: Option<TextureHandle>,
    last: Instant,
}
impl Drop for Feed {
    fn drop(&mut self) {
        unsafe { vesper_camera_stop(self.handle) }
    }
}
impl Feed {
    fn start(device: &Device) -> Option<Self> {
        let handle = unsafe { vesper_camera_start(device.id.as_ptr()) };
        if handle.is_null() {
            return None;
        }
        Some(Self {
            handle,
            pixels: vec![0; 1280 * 720 * 4],
            size: [0; 2],
            sequence: 0,
            texture: None,
            last: Instant::now(),
        })
    }
    fn update(&mut self, ctx: &Context, gpu: bool) -> bool {
        let (mut w, mut h) = (0, 0);
        let interval = if optics::Frame::get(ctx).light {
            66
        } else {
            40
        };
        let result = unsafe {
            vesper_camera_frame(
                self.handle,
                self.pixels.as_mut_ptr(),
                self.pixels.len() as u32,
                &mut w,
                &mut h,
                interval,
            )
        };
        if result < 0 {
            return false;
        }
        if result > 0 {
            self.last = Instant::now();
            self.size = [w, h];
            self.sequence += 1;
        }
        if gpu {
            self.texture = None;
        } else if self.sequence > 0 && (result > 0 || self.texture.is_none()) {
            let [w, h] = self.size;
            let pixels = ColorImage::from_rgba_premultiplied(
                [w as usize, h as usize],
                &self.pixels[..(w * h * 4) as usize],
            );
            if let Some(tex) = &mut self.texture {
                tex.set(pixels, TextureOptions::LINEAR);
            } else {
                self.texture =
                    Some(ctx.load_texture("local-camera", pixels, TextureOptions::LINEAR));
            }
        }
        ctx.request_repaint_after(Duration::from_millis(interval.into()));
        self.last.elapsed() < Duration::from_secs(if self.sequence > 0 { 3 } else { 8 })
    }
}

#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
struct Layout {
    anchor: [f32; 2],
    size: u8,
    mirror: bool,
    backdrop: Option<PathBuf>,
    #[serde(default)]
    game: bool,
    #[serde(default = "fit")]
    mode: u8,
}
fn fit() -> u8 {
    1
}
impl Default for Layout {
    fn default() -> Self {
        Self {
            anchor: [0.96, 0.94],
            size: 30,
            mirror: false,
            backdrop: None,
            game: true,
            mode: fit(),
        }
    }
}
#[derive(Default, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
struct Presets {
    index: usize,
    slots: [Layout; 3],
}
#[derive(Default)]
pub struct Scene {
    saved: Presets,
    draft: Presets,
    devices: Vec<Device>,
    scan: Option<mpsc::Receiver<Option<Vec<Device>>>>,
    selected: usize,
    feed: Option<Feed>,
    game: Option<preview::LiveView>,
    failed_source: Option<(usize, usize, u128, u32)>,
    note: String,
    pub air: air::Air,
    /// The camera that is in the stream. The preview lets go of it.
    lent: Option<String>,
    /// Whether the panel shows the scene instead of the stream.
    arranging: bool,
}
impl Scene {
    pub fn load() -> Self {
        let saved = library::read::<Presets>(&library::settings().join("live-scene.json"))
            .filter(|v| {
                v.index < 3
                    && v.slots.iter().all(|v| {
                        v.mode <= 2
                            && (15..=100).contains(&v.size)
                            && v.anchor.iter().all(|x| (0.0..=1.0).contains(x))
                    })
            })
            .unwrap_or_default();
        Self {
            draft: saved.clone(),
            saved,
            ..Self::default()
        }
    }
    pub fn stop(&mut self) {
        self.feed = None;
        self.game = None;
    }
    pub fn leave(&mut self) {
        self.stop();
        self.draft = self.saved.clone();
        self.failed_source = None;
        self.note.clear();
    }
    fn refresh(&mut self, ctx: &Context) {
        self.stop();
        self.devices.clear();
        self.selected = 0;
        let (tx, rx) = mpsc::channel();
        self.scan = Some(rx);
        self.note.clear();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let mut list = Vec::<Device>::new();
            let ok = unsafe { vesper_cameras((&mut list as *mut Vec<Device>).cast(), add_device) };
            let _ = tx.send((ok != 0).then_some(list));
            ctx.request_repaint();
        });
    }
    fn poll(&mut self, ctx: &Context, gpu: bool) {
        if let Some(rx) = &self.scan {
            match rx.try_recv() {
                Ok(Some(devices)) => {
                    self.devices = devices;
                    if self.devices.is_empty() {
                        self.note = "No video devices found".into();
                    }
                    self.scan = None;
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(200))
                }
                _ => {
                    self.scan = None;
                    self.note = "Camera list unavailable".into();
                }
            }
        }
        if let Some(feed) = &mut self.feed
            && !feed.update(ctx, gpu)
        {
            self.stop();
            self.note = "Camera stopped · Check access or connection".into();
        }
    }
    fn canvas(&mut self, ui: &Ui, area: Rect, key: Option<(usize, usize, u128, u32)>) {
        let scale = (area.width() / 1920.).min(area.height() / 1080.);
        let r = Rect::from_center_size(area.center(), vec2(1920., 1080.) * scale);
        let p = ui.painter();
        p.rect_filled(r, 8, Color32::from_gray(14));
        let game = self.draft.slots[self.draft.index].game;
        if !game || key.is_none() {
            self.game = None;
        }
        if game {
            if key.is_none() {
                p.text(
                    r.center(),
                    Align2::CENTER_CENTER,
                    "Start replay in Capture to preview the game",
                    FontId::proportional(18.),
                    MUTED,
                );
            }
        } else if let Some(path) = &self.draft.slots[self.draft.index].backdrop {
            match glass::scene_picture(ui.ctx(), path) {
                Ok(tex) => {
                    let dims = tex.size_vec2();
                    let fit = (r.width() / dims.x).max(r.height() / dims.y);
                    let uv = Rect::from_center_size(pos2(0.5, 0.5), r.size() / (dims * fit));
                    p.image(tex.id(), r, uv, Color32::WHITE);
                }
                Err(message) => {
                    p.text(
                        r.center(),
                        Align2::CENTER_CENTER,
                        message,
                        FontId::proportional(17.),
                        MUTED,
                    );
                }
            }
        } else {
            for t in [1. / 3., 2. / 3.] {
                let at = r.min + r.size() * t;
                let stroke = Stroke::new(1_f32, Color32::from_white_alpha(17));
                p.vline(at.x, r.y_range(), stroke);
                p.hline(r.x_range(), at.y, stroke);
            }
        }
        let frame = self.feed.as_ref().and_then(|f| f.texture.as_ref());
        let feed = self.feed.as_ref().filter(|f| f.sequence > 0);
        let dims = feed.map_or(vec2(4., 3.), |f| vec2(f.size[0] as f32, f.size[1] as f32));
        let size = dims
            * (r.width() / dims.x).min(r.height() / dims.y)
            * f32::from(self.draft.slots[self.draft.index].size)
            / 100.;
        let room = (r.size() - size).max(Vec2::ZERO);
        let mut anchor = Vec2::from(self.draft.slots[self.draft.index].anchor);
        let drag = ui
            .interact(
                Rect::from_min_size(r.min + room * anchor, size),
                ui.id().with("live-camera"),
                Sense::drag(),
            )
            .on_hover_cursor(CursorIcon::Grab);
        if drag.dragged() {
            let delta = drag.drag_delta();
            if room.x > 0.5 {
                anchor.x = (anchor.x + delta.x / room.x).clamp(0., 1.);
            }
            if room.y > 0.5 {
                anchor.y = (anchor.y + delta.y / room.y).clamp(0., 1.);
            }
            self.draft.slots[self.draft.index].anchor = [anchor.x, anchor.y];
        }
        let camera = Rect::from_min_size(r.min + room * anchor, size);
        if game && let Some(key) = key {
            if self.failed_source == Some(key) {
                p.text(
                    r.center(),
                    Align2::CENTER_CENTER,
                    "Game preview unavailable · Turn Game off and on to retry",
                    FontId::proportional(17.),
                    MUTED,
                );
                return;
            }
            let config = &self.draft.slots[self.draft.index];
            let video = feed.map(|f| preview::CameraFrame {
                pixels: &f.pixels,
                size: f.size,
                sequence: f.sequence,
            });
            if !preview::LiveView::show(
                &mut self.game,
                key,
                ui,
                preview::Placement {
                    area: r,
                    mode: config.mode,
                    camera,
                    mirror: config.mirror,
                },
                video,
            ) {
                self.failed_source = Some(key);
                self.stop();
                self.note = "Game preview unavailable · Check Capture".into();
                ui.ctx().request_repaint();
            }
            return;
        }
        if let Some(tex) = frame {
            let uv = if self.draft.slots[self.draft.index].mirror {
                Rect::from_min_max(pos2(1., 0.), pos2(0., 1.))
            } else {
                Rect::from_min_max(Pos2::ZERO, pos2(1., 1.))
            };
            p.image(tex.id(), camera, uv, Color32::WHITE);
        } else {
            surface(ui, camera, 9, Surface::Lens);
            p.text(
                camera.center(),
                Align2::CENTER_CENTER,
                if self.lent.is_some() {
                    "On the stream"
                } else if self.feed.is_some() {
                    "Starting…"
                } else {
                    "Camera off"
                },
                FontId::proportional((size.x / 6.5).min(18.)),
                WHITE,
            );
        }
    }
    /// The applied scene as work/stream.rs reads it.
    fn program(&self) -> serde_json::Value {
        let slot = &self.saved.slots[self.saved.index];
        serde_json::json!({
            "game": slot.game,
            "mode": slot.mode,
            "image": slot.backdrop.as_ref().filter(|_| !slot.game),
            "camera": {
                "x": slot.anchor[0], "y": slot.anchor[1], "size": slot.size,
                "mirror": slot.mirror, "device": self.lent,
            },
        })
    }
    /// Images for review, without a camera or a stream.
    pub fn pose(&mut self, name: &str) {
        self.arranging = name == "Live-scene";
        self.air.pose(name == "Live-air");
    }
    pub fn show(
        &mut self,
        ui: &mut Ui,
        owner: usize,
        blocked: bool,
        recorder: &recorder::Recorder,
    ) {
        let [wide, low, side] = [0, 1, 2].map(|i| widgets::room(ui, i));
        let mut scene = widgets::section(ui, 0);
        let mut layout = widgets::section(ui, 1);
        let mut setup = widgets::section(ui, 2);
        let input = recorder.live_source(owner);
        let covered = input.is_some_and(|(_, hwnd, _, _)| preview::covered(owner, hwnd));
        let allowed = !blocked && !covered && scene.is_visible() && setup.is_visible();
        if !allowed {
            self.stop();
        }
        let source = if allowed { input } else { None };
        self.poll(
            ui.ctx(),
            self.draft.slots[self.draft.index].game && source.is_some(),
        );
        let (dx, dy) = side;
        let x = 945. + dx;
        let u = &mut setup;
        panel(u, rect(916. + dx, 86., 460., 694. + dy));
        for (i, name) in ["Stream", "Scene"].into_iter().enumerate() {
            let r = rect(x + i as f32 * 203., 104., 197., 40.);
            if button(u, r, name, self.arranging == (i == 1)) {
                self.arranging = i == 1;
            }
        }
        let on = self.air.on();
        if !on {
            self.lent = None;
        } else if let Some(device) = self.air.camera() {
            self.lent = Some(device);
        }
        if !self.arranging {
            let game = self.saved.slots[self.saved.index].game;
            let ready = if recorder.session().is_none() || !recorder.armed {
                Err("Start replay in Capture first")
            } else if self.draft != self.saved {
                Err("Apply or discard the scene changes first")
            } else {
                Ok(())
            };
            if let air::Ask::Start { rehearse } = self.air.show(u, x, ready, blocked) {
                // Only a camera that is on right now goes into the stream.
                self.lent = self.feed.as_ref().and_then(|_| {
                    let id = &self.devices.get(self.selected)?.id;
                    Some(String::from_utf16_lossy(&id[..id.len() - 1]))
                });
                self.feed = None;
                let program = self.program();
                self.air.start(program, &recorder.clips(), rehearse);
            }
            let line = if game {
                "The desktop is never shown, even if the game closes."
            } else {
                "This scene has no game. Add it under Scene."
            };
            text(u, x, 640. + dy, line, 15., MUTED);
            text(
                u,
                x,
                668. + dy,
                "Closing Vesper to the tray keeps the stream on.",
                15.,
                MUTED,
            );
            text(
                u,
                x,
                696. + dy,
                "Clips keep their own clean picture and sound.",
                15.,
                MUTED,
            );
        } else if on {
            let text_line = match (&self.lent, self.devices.is_empty()) {
                (Some(_), _) => "Your camera is in the stream",
                _ => "No camera in the stream",
            };
            text(u, x, 198., text_line, 19., WHITE);
            if self.lent.is_some() && button(u, rect(x, 230., 400., 48.), "Remove camera", false) {
                self.lent = None;
                let program = self.program();
                self.air.take(program);
            }
            text(u, x, 310., "Apply puts changes on air.", 17., MUTED);
        } else if self.scan.is_some() {
            text(u, x, 200., "Finding cameras…", 19., MUTED);
        } else if self.feed.is_none()
            && button(
                u,
                rect(x, 174., 400., 48.),
                if self.devices.is_empty() {
                    "Find cameras"
                } else {
                    "Refresh cameras"
                },
                false,
            )
        {
            self.refresh(u.ctx());
        } else if self.feed.is_some() {
            if let Some(feed) = self.feed.as_ref().filter(|f| f.sequence > 0) {
                let [w, h] = feed.size;
                text(
                    u,
                    x,
                    198.,
                    format!("{w} × {h}   ·   Video only"),
                    19.,
                    WHITE,
                );
            } else {
                text(u, x, 198., "Waiting for camera…", 19., MUTED);
            }
        }
        let camera = self.arranging && !on;
        if let Some(device) = self.devices.get(self.selected).filter(|_| camera) {
            let label = recorder::short(&device.name, 30);
            if self.devices.len() > 1 && self.feed.is_none() {
                if button(
                    u,
                    rect(x, 242., 400., 48.),
                    format!(
                        "{} / {}    {}    ›",
                        self.selected + 1,
                        self.devices.len(),
                        recorder::short(&label, 22)
                    ),
                    false,
                ) {
                    self.selected = (self.selected + 1) % self.devices.len();
                    self.note.clear();
                }
            } else {
                text(u, x, 266., label, 19., WHITE);
            }
        }
        if !camera {
        } else if self.feed.is_some() {
            if button(u, rect(x, 310., 400., 52.), "Stop camera", true) {
                self.stop();
                self.note.clear();
            }
        } else if let Some(device) = self.devices.get(self.selected)
            && allowed
            && !(self.draft.slots[self.draft.index].game
                && self.failed_source.is_some()
                && self.failed_source == source)
            && button(u, rect(x, 310., 400., 52.), "Start local camera", true)
        {
            self.feed = Feed::start(device);
            self.note = if self.feed.is_none() {
                "Could not start camera".into()
            } else {
                String::new()
            };
            u.ctx().request_repaint();
        }
        if camera && !scene.is_visible() {
            text(u, x, 332., "Show the Preview widget to start", 17., MUTED);
        }
        if self.arranging {
            text(u, x, 400., recorder::short(&self.note, 48), 16., MUTED);
            let current = &mut self.draft.slots[self.draft.index];
            text(u, x, 451., "Background", 20., WHITE);
            if button(
                u,
                rect(x + 162., 429., 238., 42.),
                if current.game {
                    "Game on · Turn off"
                } else {
                    "Use captured game"
                },
                current.game,
            ) {
                current.game = !current.game;
                self.failed_source = None;
                self.note.clear();
            }
            if current.game {
                for (i, name) in ["Stretch", "Fit", "Fill"].iter().enumerate() {
                    if button(
                        u,
                        rect(x + i as f32 * 136., 482., 128., 45.),
                        *name,
                        current.mode == i as u8,
                    ) {
                        current.mode = i as u8;
                    }
                }
            } else {
                if button(u, rect(x, 482., 258., 45.), "Choose image", false) {
                    self.stop();
                    match player::pick(owner, 2) {
                        Ok(Some(path)) => {
                            self.draft.slots[self.draft.index].backdrop = Some(path);
                            self.note.clear();
                        }
                        Err(_) => self.note = "Could not open image picker".into(),
                        _ => {}
                    }
                }
                if button(u, rect(x + 270., 482., 130., 45.), "Clear", false) {
                    self.draft.slots[self.draft.index].backdrop = None;
                }
            }
            for index in 0..3 {
                if button(
                    u,
                    rect(x + 136. * index as f32, 552., 128., 43.),
                    format!("Scene {}", index + 1),
                    self.draft.index == index,
                ) {
                    self.draft.index = index;
                    self.note.clear();
                }
            }
            for (i, label) in [
                "Camera stays out of clips and recordings.",
                "Leaving Live stops the camera preview.",
                "A camera that is on goes live with the scene.",
            ]
            .iter()
            .enumerate()
            {
                text(u, x, 640. + dy + i as f32 * 32., label, 17., MUTED);
            }
        }
        let (dx, dy) = low;
        let u = &mut layout;
        panel(u, rect(24., 599. + dy, 872. + dx, 181.));
        text(u, 50., 635. + dy, "Camera placement", 22., WHITE);
        right(
            u,
            868. + dx,
            635. + dy,
            if self.draft != self.saved {
                "Unsaved changes"
            } else {
                "Drag the camera in the preview"
            },
            17.,
            MUTED,
        );
        let current = &mut self.draft.slots[self.draft.index];
        let y = 681. + dy;
        if button(u, rect(50., y, 44., 46.), "−", false) {
            current.size = (current.size - 5).max(15);
        }
        text(u, 108., y + 23., format!("{}%", current.size), 18., WHITE);
        if button(u, rect(163., y, 44., 46.), "+", false) {
            current.size = (current.size + 5).min(100);
        }
        if button(u, rect(221., y, 131., 46.), "Mirror", current.mirror) {
            current.mirror = !current.mirror;
        }
        if button(u, rect(365., y, 132., 46.), "Centre", false) {
            current.anchor = [0.5, 0.5];
        }
        if button(u, rect(548. + dx, y, 150., 46.), "Discard", false) {
            self.draft = self.saved.clone();
            self.note.clear();
        }
        if button(u, rect(710. + dx, y, 156., 46.), "Apply", true) {
            // A missing image in another preset must not block this scene.
            let problem = self.draft.slots[self.draft.index]
                .backdrop
                .as_ref()
                .filter(|_| !self.draft.slots[self.draft.index].game)
                .and_then(|path| glass::scene_picture(u.ctx(), path).err())
                .map(str::to_owned);
            if let Some(problem) = problem {
                self.note = problem;
            } else if library::store(&library::settings().join("live-scene.json"), &self.draft)
                .is_ok()
            {
                self.saved = self.draft.clone();
                self.note = "Live layout saved".into();
                let program = self.program();
                self.air.take(program);
            } else {
                self.note = "Could not save Live layout".into();
            }
        }
        let (dx, dy) = wide;
        let u = &mut scene;
        panel(u, rect(24., 86., 872. + dx, 495. + dy));
        let title = if self.draft.slots[self.draft.index].game && source.is_some() {
            format!("Live   ·   {}", recorder::short(recorder.title(), 25))
        } else {
            "Live preview".into()
        };
        text(u, 50., 123., title, 25., WHITE);
        right(
            u,
            868. + dx,
            123.,
            match &self.feed {
                _ if self.lent.is_some() => "Camera in the stream",
                Some(f) if f.sequence > 0 => "● Camera on   ·   Offline",
                Some(_) => "Starting camera…   ·   Offline",
                None if on => "Preview",
                None => "Camera off   ·   Offline",
            },
            18.,
            WHITE,
        );
        if covered {
            text(
                u,
                68.,
                330. + dy * 0.5,
                "Preview paused while covered",
                18.,
                MUTED,
            );
        } else if u.is_visible() {
            self.canvas(u, rect(45., 158., 830. + dx, 402. + dy), source);
        }
    }
}
