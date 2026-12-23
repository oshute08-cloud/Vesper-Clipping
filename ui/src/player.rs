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
    fn vesper_open(owner: usize, path: *const u16) -> *mut c_void;
    fn vesper_close(p: *mut c_void);
    fn vesper_place(p: *mut c_void, x: i32, y: i32, w: i32, h: i32);
    fn vesper_state(p: *mut c_void, position: *mut f64, duration: *mut f64) -> i32;
    fn vesper_control(p: *mut c_void, action: i32, value: f64) -> i32;
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

pub fn folder(owner: Option<usize>) -> Result<Option<PathBuf>, ()> {
    let mut buf = vec![0u16; 32768];
    let n = unsafe {
        vesper_folder(
            owner.unwrap_or(0),
            i32::from(owner.is_some()),
            buf.as_mut_ptr(),
            buf.len(),
        )
    };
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

pub struct Player {
    handle: NonNull<c_void>,
    bounds: [i32; 4],
    pub path: PathBuf,
    position: f64,
    duration: f64,
    state: i32,
    muted: bool,
    rate: usize,
    scrub: Option<f64>,
    error: bool,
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
        let handle = NonNull::new(unsafe { vesper_open(owner, wide(&path).as_ptr()) })?;
        Some(Self {
            handle,
            path,
            bounds: [0; 4],
            position: 0.,
            duration: 0.,
            state: 0,
            muted: false,
            rate: 1,
            scrub: None,
            error: false,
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
    pub fn show(&mut self, ui: &mut Ui, title: &str, blocked: bool) -> bool {
        self.poll();
        let (dx, dy) = extra(ui);
        if button(ui, rect(25., 96., 174., 43.), "‹   Library", false)
            || (!blocked && ui.input(|i| i.key_pressed(Key::Escape)))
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
        let video = rect(26., 155., 1348. + dx, 525. + dy);
        media_slot(ui, video);
        let map = ui
            .ctx()
            .layer_transform_to_global(ui.layer_id())
            .unwrap_or_default();
        let screen = map * video.shrink(5.);
        let scale = ui.ctx().pixels_per_point();
        self.place(
            [screen.left(), screen.top(), screen.width(), screen.height()]
                .map(|v| (v * scale).round() as i32),
        );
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
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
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
        let mut movie = Player::open(hwnd as usize, path).expect("Media Foundation open");
        movie.place([0, 0, 640, 360]);
        let wait = |movie: &mut Player, check: fn(&Player) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(6);
            while Instant::now() < deadline {
                unsafe {
                    let mut msg = std::mem::zeroed();
                    while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                movie.poll();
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
        assert!(movie.command(0, 0.));
        wait(&mut movie, |m| m.state == 3);
        movie.seek(8.);
        assert!(!movie.error);
        wait(&mut movie, |m| (7.9..8.2).contains(&m.position));
        assert!(movie.command(1, 0.));
        wait(&mut movie, |m| m.state == 2 && m.position > 8.3);
        drop(movie);
        unsafe {
            DestroyWindow(hwnd);
        }
    }
}
