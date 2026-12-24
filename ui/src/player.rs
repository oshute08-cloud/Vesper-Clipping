use super::*;
use std::{
    ffi::{OsString, c_void},
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr::NonNull,
};

unsafe extern "C" {
    fn vesper_folder(owner: usize, pick: i32, out: *mut u16, count: usize) -> i32;
    fn vesper_thumbnail(
        path: *const u16,
        pixels: *mut u8,
        width: *mut u32,
        height: *mut u32,
        duration: *mut f64,
    ) -> i32;
    fn vesper_open(owner: usize, path: *const u16, tracks: u32) -> *mut c_void;
    fn vesper_close(p: *mut c_void);
    fn vesper_place(p: *mut c_void, x: i32, y: i32, w: i32, h: i32);
    fn vesper_state(p: *mut c_void, position: *mut f64, duration: *mut f64) -> i32;
    fn vesper_control(p: *mut c_void, action: i32, value: f64) -> i32;
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

pub fn folder(owner: Option<usize>) -> Result<Option<PathBuf>, ()> {
    pick(owner.unwrap_or(0), i32::from(owner.is_some()))
}
pub fn pick(owner: usize, mode: i32) -> Result<Option<PathBuf>, ()> {
    let mut buf = vec![0u16; 32768];
    let n = unsafe { vesper_folder(owner, mode, buf.as_mut_ptr(), buf.len()) };
    match n {
        -1 => Err(()),
        0 => Ok(None),
        _ => Ok(Some(PathBuf::from(OsString::from_wide(&buf[..n as usize])))),
    }
}

pub fn thumbnail(path: &Path) -> (Option<ColorImage>, f64) {
    let mut pixels = vec![0u8; 480 * 270 * 4];
    let (mut w, mut h, mut duration) = (0, 0, 0.);
    let ok = unsafe {
        vesper_thumbnail(
            wide(path).as_ptr(),
            pixels.as_mut_ptr(),
            &mut w,
            &mut h,
            &mut duration,
        )
    };
    if ok == 0 {
        return (None, duration);
    }
    pixels.truncate(w as usize * h as usize * 4);
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
        pixel[3] = 255;
    }
    (
        Some(ColorImage::from_rgba_unmultiplied(
            [w as usize, h as usize],
            &pixels,
        )),
        duration,
    )
}

// Only apply Vesper's stream layout to files with a verified Mix followed
// by known isolated audio tracks. Leave ordinary imported videos alone.
fn audio_tracks(path: &Path) -> Option<Vec<String>> {
    use std::os::windows::process::CommandExt;
    let output = std::process::Command::new(recorder::root().join(".tools/ffprobe.exe"))
        .args([
            "-v",
            "error",
            "-protocol_whitelist",
            "file",
            "-f",
            "mov",
            "-show_entries",
            "stream=index,codec_type:stream_tags=handler_name",
            "-of",
            "json",
        ])
        .arg(path)
        .creation_flags(0x08000000)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let data: serde_json::Value = serde_json::from_slice(&output.stdout).ok()?;
    let streams = data["streams"].as_array()?;
    if !(4..=5).contains(&streams.len()) || streams[0]["codec_type"] != "video" {
        return None;
    }
    let mut tracks = Vec::new();
    for (i, s) in streams.iter().enumerate().skip(1) {
        let label = s["tags"]["handler_name"].as_str()?;
        if s["index"] != i
            || s["codec_type"] != "audio"
            || !(if i == 1 {
                label == "Mix"
            } else {
                TRACKS.contains(&label)
            })
        {
            return None;
        }
        tracks.push(label.to_owned());
    }
    Some(tracks)
}

pub struct Player {
    tracks: Vec<String>,
    selected: usize,
    handle: NonNull<c_void>,
    bounds: [i32; 4],
    flight: motion::Flight,
    pub path: PathBuf,
    position: f64,
    duration: f64,
    state: i32,
    muted: bool,
    rate: usize,
    scrub: Option<f64>,
    error: bool,
    pub fullscreen: bool,
    restore_full: bool,
    last_move: Instant,
}

impl Drop for Player {
    fn drop(&mut self) {
        unsafe { vesper_close(self.handle.as_ptr()) }
    }
}

impl Player {
    pub fn open(owner: usize, path: PathBuf) -> Option<Self> {
        if !path.is_file() || !path.is_absolute() {
            return None;
        }
        let mut tracks = audio_tracks(&path).unwrap_or_default();
        let open = |count| NonNull::new(unsafe { vesper_open(owner, wide(&path).as_ptr(), count) });
        let handle = open(tracks.len() as u32).or_else(|| {
            if tracks.is_empty() {
                return None;
            }
            tracks.clear();
            open(0)
        })?;
        Some(Self {
            handle,
            tracks,
            selected: 0,
            path,
            bounds: [0; 4],
            flight: motion::Flight::default(),
            position: 0.,
            duration: 0.,
            state: 0,
            muted: false,
            rate: 1,
            scrub: None,
            error: false,
            fullscreen: false,
            restore_full: false,
            last_move: Instant::now(),
        })
    }
    fn poll(&mut self) {
        self.state =
            unsafe { vesper_state(self.handle.as_ptr(), &mut self.position, &mut self.duration) };
    }
    fn command(&mut self, action: i32, value: f64) -> bool {
        self.error = unsafe { vesper_control(self.handle.as_ptr(), action, value) } == 0;
        !self.error
    }
    fn cycle_audio(&mut self) {
        let next = (self.selected + 1) % self.tracks.len();
        let playing = self.state == 2;
        let position = self.position;
        if self.command(6, next as f64) {
            self.selected = next;
            self.seek(position);
            if self.muted || !playing {
                self.command(3, 1.);
            }
            self.command(1, 0.);
            if !playing {
                self.command(0, 0.);
                self.seek(position);
                if !self.muted {
                    self.command(3, 0.);
                }
            }
            if self.rate != 1 && !self.command(4, [0.5, 1., 1.5, 2.][self.rate]) {
                self.rate = 1;
            }
        }
    }
    fn seek(&mut self, seconds: f64) {
        self.command(2, seconds.clamp(0., (self.duration - 0.01).max(0.)));
    }
    fn place(&mut self, bounds: [i32; 4]) {
        if self.bounds != bounds {
            self.bounds = bounds;
            let [x, y, w, h] = bounds;
            unsafe { vesper_place(self.handle.as_ptr(), x, y, w, h) }
        }
    }
    fn toggle_full(&mut self, ctx: &Context) {
        if !self.fullscreen {
            self.restore_full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        }
        self.flight.start(ctx);
        self.fullscreen = !self.fullscreen;
        self.last_move = Instant::now();
        ctx.send_viewport_cmd(ViewportCommand::Fullscreen(
            self.fullscreen || self.restore_full,
        ));
        ctx.request_repaint();
    }
    pub fn immersive(&mut self, ctx: &Context) {
        CentralPanel::default()
            .frame(Frame::NONE.fill(Color32::BLACK))
            .show(ctx, |ui| {
                let area = ui.max_rect();
                let scale = (area.width() / 1400.).min(area.height() / 860.);
                let size = area.size() / scale;
                let layer = LayerId::new(Order::Middle, Id::new("fullscreen-clip"));
                ctx.set_transform_layer(layer, emath::TSTransform::new(area.min.to_vec2(), scale));
                let bounds = Rect::from_min_size(Pos2::ZERO, size);
                let mut canvas = ui.new_child(UiBuilder::new().layer_id(layer).max_rect(bounds));
                canvas.set_clip_rect(bounds);
                self.show(&mut canvas, "", false);
            });
    }
    pub fn show(&mut self, ui: &mut Ui, title: &str, blocked: bool) -> bool {
        self.poll();
        let full = self.fullscreen;
        let (dx, mut dy) = extra(ui);
        if full {
            dy -= 16.;
        }
        if ui.input(|i| {
            i.pointer.delta() != Vec2::ZERO || i.pointer.any_down() || !i.keys_down.is_empty()
        }) {
            self.last_move = Instant::now();
        }
        let hide = full && self.state == 2 && self.last_move.elapsed() > Duration::from_secs(2);
        let reveal = if ui.style().animation_time > 0. {
            ui.ctx().animate_bool_with_time_and_easing(
                Id::new("player-controls"),
                !hide,
                0.22,
                emath::easing::quadratic_in_out,
            )
        } else {
            f32::from(!hide)
        };
        let hide = hide && reveal <= 0.;
        if full {
            ui.multiply_opacity(reveal);
        }
        let toggle = !blocked
            && ui.input(|i| {
                i.events.iter().any(|event| {
                    matches!(event,
            Event::Key{key,pressed:true,repeat:false,modifiers,..}
            if modifiers.is_none() && (matches!(key,Key::F|Key::F11)||(full && *key==Key::Escape)))
                })
            });
        if toggle
            || (!hide
                && button(
                    ui,
                    rect(562. + dx * 0.5, 733. + dy, 150., 44.),
                    if full {
                        "Exit fullscreen"
                    } else {
                        "Fullscreen"
                    },
                    false,
                ))
        {
            self.toggle_full(ui.ctx());
            return false;
        }
        if !full
            && (button(ui, rect(25., 96., 174., 43.), "‹   Library", false)
                || (!blocked && ui.input(|i| i.key_pressed(Key::Escape))))
        {
            return true;
        }
        text(ui, 221., 117., recorder::short(title, 58), 24., WHITE);
        if self.error || self.state < 0 {
            right(
                ui,
                1370. + dx,
                117.,
                "Playback command unavailable",
                17.,
                MUTED,
            );
        }
        let video = if full {
            let mut area = ui.max_rect();
            area.max.y -= 128. * reveal;
            area
        } else {
            let r = rect(26., 155., 1348. + dx, 525. + dy);
            media_slot(ui, r);
            r.shrink(5.)
        };
        let map = ui
            .ctx()
            .layer_transform_to_global(ui.layer_id())
            .unwrap_or_default();
        if !blocked
            && ui
                .interact(video, ui.id().with("expand-video"), Sense::click())
                .double_clicked()
        {
            self.toggle_full(ui.ctx());
            return false;
        }
        let screen = self.flight.place(ui.ctx(), map * video);
        let scale = ui.ctx().pixels_per_point();
        self.place(
            [screen.left(), screen.top(), screen.width(), screen.height()]
                .map(|v| (v * scale).round() as i32),
        );
        if hide {
            ui.ctx().set_cursor_icon(CursorIcon::None);
            ui.ctx().request_repaint_after(Duration::from_millis(120));
            return false;
        }
        let track = rect(33., 695. + dy, 1334. + dx, 26.);
        let response = ui
            .interact(track, ui.id().with("timeline"), Sense::click_and_drag())
            .on_hover_cursor(CursorIcon::PointingHand);
        if (response.clicked() || response.dragged() || response.drag_stopped())
            && let Some(pos) = response.interact_pointer_pos()
        {
            self.scrub = Some(
                self.duration * f64::from(((pos.x - track.left()) / track.width()).clamp(0., 1.)),
            );
        }
        if (response.drag_stopped() || response.clicked())
            && let Some(t) = self.scrub.take()
        {
            self.seek(t)
        }
        let time = self.scrub.unwrap_or(self.position);
        let at =
            track.left() + track.width() * (time / self.duration.max(0.001)).clamp(0., 1.) as f32;
        let y = track.center().y;
        ui.painter().line_segment(
            [track.left_center(), track.right_center()],
            Stroke::new(4_f32, LINE),
        );
        ui.painter().line_segment(
            [track.left_center(), pos2(at, y)],
            Stroke::new(4_f32, WHITE),
        );
        ui.painter()
            .circle_filled(pos2(at, y), if response.hovered() { 8. } else { 6. }, WHITE);
        let y = 733. + dy;
        let playing = self.state == 2;
        let toggle = !blocked
            && !ui.ctx().wants_keyboard_input()
            && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Space));
        if button(
            ui,
            rect(26., y, 122., 44.),
            if playing { "Pause" } else { "Play" },
            false,
        ) || toggle
        {
            if playing {
                self.command(0, 0.);
            } else {
                if self.state == 1 {
                    self.seek(0.);
                }
                self.command(1, 0.);
            }
        }
        for (x, label, delta, key) in [
            (160., "−5 s", -5., Key::ArrowLeft),
            (262., "+5 s", 5., Key::ArrowRight),
        ] {
            if button(ui, rect(x, y, 90., 44.), label, false)
                || (!blocked && ui.input(|i| i.key_pressed(key)))
            {
                self.seek(time + delta);
            }
        }
        text(
            ui,
            380.,
            y + 22.,
            format!(
                "{}   /   {}",
                clock(time as f32),
                clock(self.duration as f32)
            ),
            19.,
            WHITE,
        );
        if !self.tracks.is_empty()
            && button(
                ui,
                rect(724. + dx * 0.5, y, 169., 44.),
                format!("Audio   {}  ›", self.tracks[self.selected]),
                false,
            )
            && !blocked
        {
            self.cycle_audio();
        }
        if self.state == 3 && button(ui, rect(905. + dx, y, 154., 44.), "Next frame", false) {
            self.command(5, 0.);
        }
        let speeds = [0.5, 1., 1.5, 2.];
        if button(
            ui,
            rect(1072. + dx, y, 116., 44.),
            format!("{}×", speeds[self.rate]),
            false,
        ) {
            let next = (self.rate + 1) % speeds.len();
            if self.command(4, speeds[next]) {
                self.rate = next;
            }
        }
        if button(
            ui,
            rect(1201. + dx, y, 172., 44.),
            if self.muted { "Unmute" } else { "Mute" },
            self.muted,
        ) && self.command(3, f64::from(!self.muted))
        {
            self.muted = !self.muted;
        }
        ui.ctx()
            .request_repaint_after(Duration::from_millis(if playing { 33 } else { 120 }));
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ptr::null_mut;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    #[test]
    #[ignore = "Windows desktop and a local 10+ second video-only MP4 via VESPER_PLAYER_TEST"]
    fn desktop_playback() {
        let path = PathBuf::from(std::env::var_os("VESPER_PLAYER_TEST").unwrap());
        assert!(folder(None).unwrap().unwrap().is_absolute());
        let (image, duration) = thumbnail(&path);
        println!("thumbnail {} duration {duration}", image.is_some());
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                windows_sys::w!("STATIC"),
                windows_sys::w!("Vesper playback test"),
                WS_OVERLAPPEDWINDOW,
                100,
                100,
                680,
                430,
                null_mut(),
                null_mut(),
                null_mut(),
                std::ptr::null(),
            )
        };
        assert!(!hwnd.is_null());
        let video_ready = |m: &Player| unsafe { vesper_control(m.handle.as_ptr(), 7, 0.) == 1 };
        let mut movie = Player::open(hwnd as usize, path).expect("Media Foundation open");
        movie.place([0, 0, 640, 360]);
        let pump = |movie: &mut Player| {
            unsafe {
                let mut msg = std::mem::zeroed();
                while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            movie.poll();
        };
        let wait = |movie: &mut Player, check: fn(&Player) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(6);
            while Instant::now() < deadline {
                pump(movie);
                if check(movie) {
                    println!(
                        "state {} time {} duration {}",
                        movie.state, movie.position, movie.duration
                    );
                    return;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            panic!(
                "state {} at {} / {}",
                movie.state, movie.position, movie.duration
            )
        };
        wait(&mut movie, |m| {
            m.state == 2 && m.position > 0.3 && m.duration > 10.
        });
        if std::env::var_os("VESPER_TONE_TEST").is_some() {
            assert!(!movie.tracks.is_empty());
            for step in 0..=movie.tracks.len() {
                if step != 0 {
                    movie.cycle_audio();
                }
                let until = Instant::now() + Duration::from_millis(1700);
                while Instant::now() < until {
                    pump(&mut movie);
                    std::thread::sleep(Duration::from_millis(20));
                }
                assert!(video_ready(&movie));
                println!("SIGNAL {}", movie.tracks[movie.selected]);
            }
            drop(movie);
            unsafe {
                DestroyWindow(hwnd);
            }
            return;
        }
        if std::env::var_os("VESPER_MULTITRACK_TEST").is_some() {
            assert_eq!(movie.tracks, ["Mix", "Game", "Mic", "Discord"]);
            let selected = |m: &Player| unsafe { vesper_control(m.handle.as_ptr(), 8, 0.) };
            assert!(video_ready(&movie), "Mix must preserve the video renderer");
            assert_eq!(selected(&movie), 0);
            movie.cycle_audio();
            wait(&mut movie, |m| m.state == 2 && m.position > 0.55);
            assert_eq!(selected(&movie), 1);
            assert!(video_ready(&movie), "Game must preserve video");
        }
        assert!(movie.command(0, 0.));
        wait(&mut movie, |m| m.state == 3);
        movie.seek(8.);
        assert!(!movie.error);
        wait(&mut movie, |m| (7.9..8.2).contains(&m.position));
        if std::env::var_os("VESPER_MULTITRACK_TEST").is_some() {
            for index in [2, 3, 0] {
                movie.cycle_audio();
                std::thread::sleep(Duration::from_millis(150));
                wait(&mut movie, |m| {
                    m.state == 3 && (7.9..8.2).contains(&m.position)
                });
                assert!(video_ready(&movie), "Video lost on audio track {index}");
                assert_eq!(
                    unsafe { vesper_control(movie.handle.as_ptr(), 8, 0.) },
                    index
                );
            }
        }
        assert!(movie.command(1, 0.));
        wait(&mut movie, |m| m.state == 2 && m.position > 8.3);
        if !movie.tracks.is_empty() {
            assert!(video_ready(&movie));
        }
        let ctx = Context::default();
        let mut app = App::new(&ctx);
        app.go(1);
        let mut shelf = library::Library::load();
        shelf.player = Some(movie);
        app.shelf = Some(shelf);
        let draw = |app: &mut App, full: bool, key: Option<Key>| {
            let mut input = RawInput {
                screen_rect: Some(rect(0., 0., 1920., 1080.)),
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&ViewportId::ROOT)
                .unwrap()
                .fullscreen = Some(full);
            if key.is_none() {
                input.events.push(Event::Key {
                    key: Key::F,
                    physical_key: None,
                    pressed: false,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                });
            }
            if let Some(key) = key {
                input.events.push(Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                });
            }
            ctx.run(input, |ctx| app.draw(ctx))
        };
        let entering = draw(&mut app, false, Some(Key::F));
        assert!(
            entering.viewport_output[&ViewportId::ROOT]
                .commands
                .iter()
                .any(|cmd| matches!(cmd, ViewportCommand::Fullscreen(true)))
        );
        let movie = app.shelf.as_mut().unwrap().player.as_mut().unwrap();
        assert!(movie.fullscreen);
        movie.last_move -= Duration::from_secs(4);
        draw(&mut app, true, None);
        let movie = app.shelf.as_ref().unwrap().player.as_ref().unwrap();
        assert_eq!(movie.bounds, [0, 0, 1920, 1080]);
        let leaving = draw(&mut app, true, Some(Key::Escape));
        assert!(
            leaving.viewport_output[&ViewportId::ROOT]
                .commands
                .iter()
                .any(|cmd| matches!(cmd, ViewportCommand::Fullscreen(false)))
        );
        let movie = app.shelf.as_mut().unwrap().player.take().unwrap();
        assert!(!movie.fullscreen);
        drop(movie);
        unsafe {
            DestroyWindow(hwnd);
        }
    }
}
