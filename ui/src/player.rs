use super::*;
use eframe::glow::{self, HasContext};
use std::{
    ffi::{OsString, c_void},
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr::NonNull,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

unsafe extern "C" {
    fn vesper_folder(owner: usize, pick: i32, out: *mut u16, count: usize) -> i32;
    fn vesper_drag(owner: usize, files: *const u16) -> i32;
    #[cfg(test)]
    fn vesper_carried(files: *const u16, out: *mut u16, count: usize) -> i32;
    fn vesper_thumbnail(
        path: *const u16,
        pixels: *mut u8,
        width: *mut u32,
        height: *mut u32,
        duration: *mut f64,
    ) -> i32;
    fn vesper_open(path: *const u16) -> *mut c_void;
    #[cfg(test)]
    fn vesper_columns(p: *mut c_void, out: *mut u8) -> i32;
    fn vesper_open_row(
        data: *const u8,
        size: usize,
        files: *const *const u16,
        count: i32,
        pieces: *const strip::Piece,
        length: i32,
    ) -> *mut c_void;
    fn vesper_close(p: *mut c_void);
    fn vesper_compact();
    fn vesper_state(
        p: *mut c_void,
        position: *mut f64,
        duration: *mut f64,
        fps: *mut f64,
        tracks: *mut u32,
    ) -> i32;
    fn vesper_frame(
        p: *mut c_void,
        texture: u32,
        stamp: *mut f64,
        width: *mut u32,
        height: *mut u32,
    ) -> i32;
    fn vesper_unlock(p: *mut c_void);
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

/// One path after the other, each with its own end, and one more at the end.
fn listed(files: &[PathBuf]) -> Vec<u16> {
    files.iter().flat_map(|f| wide(f)).chain([0]).collect()
}
/// Drag files to another program, as File Explorer does. Returns once they are
/// dropped or the drag is cancelled. False when Windows did not take them.
pub fn drag(owner: usize, files: &[PathBuf]) -> bool {
    unsafe { vesper_drag(owner, listed(files).as_ptr()) != 0 }
}

/// Enough for a card in the Library.
pub const SMALL: (u32, u32) = (480, 270);
pub const SMALL_UPRIGHT: (u32, u32) = (304, 540);
/// A picture of a video, no larger than this, and its length in seconds.
pub fn thumbnail(path: &Path, (width, height): (u32, u32)) -> (Option<ColorImage>, f64) {
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    let (mut w, mut h, mut duration) = (width, height, 0.);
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
        // Windows makes none of large vertical videos, for example.
        return (work::still(path, (width, height), duration), duration);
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
    let streams = work::mp4::read(path).ok()?;
    let (video, sounds) = streams.split_first()?;
    let names: Vec<_> = sounds.iter().map(|s| s.name.clone()).collect();
    let known = names.first()? == "Mix" && names[1..].iter().all(|n| TRACKS.contains(&n.as_str()));
    (video.video && names.len() > 2 && known && sounds.iter().all(|s| !s.video)).then_some(names)
}

/// Return freed memory to Windows after a large release.
pub fn compact() {
    unsafe { vesper_compact() }
}
const SPEEDS: [f64; 6] = [0.25, 0.5, 1., 1.25, 1.5, 2.];
/// Show the number of the frame at the playhead, with buttons beside it.
pub static FRAMES: AtomicBool = AtomicBool::new(true);

/// Timeline drag. The playhead is always under the pointer.
pub(super) struct Scrub {
    pub frame: f64,
    pub resume: bool,
}
impl Scrub {
    /// `frames` is the clip length and `x` the pointer from the track start.
    pub fn at(x: f32, width: f32, frames: f64) -> f64 {
        (f64::from(x / width) * frames).clamp(0., (frames - 1.).max(0.))
    }
}
/// A pill with words between two buttons for one frame back and forward. They
/// repeat while they are held. Gives how far to go.
pub(super) fn stepper(ui: &Ui, r: Rect, words: &str) -> i64 {
    surface(ui, r, (r.height() * 0.5) as u8, Surface::Bar);
    let font = FontId::proportional((r.height() * 0.55).min(16.));
    ui.painter()
        .text(r.center(), Align2::CENTER_CENTER, words, font, WHITE);
    // Clicks between the buttons must not move the playhead underneath.
    let id = ui.id().with("stepper");
    ui.interact(r, id, Sense::click());
    let now = ui.input(|i| i.time);
    let mut by = 0;
    for (label, side) in [("One frame back", -1), ("One frame forward", 1)] {
        let half = r.height() * 0.5;
        let x = if side < 0 {
            r.left() + half
        } else {
            r.right() - half
        };
        let place = Rect::from_center_size(pos2(x, r.center().y), Vec2::splat(r.height() - 2.));
        let hit = ui
            .interact(place.expand(2.), id.with(side), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        hit.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), label));
        let hover = tween(ui, hit.id.with("hover"), hit.hovered());
        let fill = Color32::from_white_alpha((46. * hover) as u8);
        ui.painter().circle_filled(place.center(), half - 1., fill);
        let (c, d) = (place.center(), half * 0.34 * side as f32);
        let ink = Stroke::new(1.7_f32, Color32::from_gray((205. + 50. * hover) as u8));
        let tip = c + vec2(d * 0.6, 0.);
        for y in [-1., 1.] {
            let end = c + vec2(-d * 0.6, y * d.abs() * 1.15);
            ui.painter().line_segment([tip, end], ink);
        }
        // When it was pressed, and the steps since.
        let held = hit.id.with("held");
        if hit.is_pointer_button_down_on() {
            let (since, done) = ui
                .data(|d| d.get_temp::<(f64, i64)>(held))
                .unwrap_or((now, 0));
            let wanted = 1 + ((now - since - 0.35).max(0.) * 14.) as i64;
            by += side * (wanted - done);
            ui.data_mut(|d| d.insert_temp(held, (since, wanted)));
            ui.ctx().request_repaint();
        } else {
            ui.data_mut(|d| d.remove::<(f64, i64)>(held));
            if hit.clicked() && !hit.is_pointer_button_down_on() && hit.has_focus() {
                // From the keyboard.
                by += side;
            }
        }
    }
    by
}

/// How long one draw of the window takes. Often the display sets that, but the
/// graphics driver does not always wait for it, so find out by drawing.
struct Beat {
    /// Draws left in this trial, and when its second half began.
    left: u32,
    half: Instant,
    done: Instant,
    each: Duration,
}
impl Beat {
    /// The first few can be quicker, while Windows still has room for them.
    const TRIAL: u32 = 8;
    fn new() -> Self {
        Self {
            left: Self::TRIAL,
            half: Instant::now(),
            done: Instant::now(),
            each: Duration::MAX,
        }
    }
    /// Count this draw. True while the next one should follow at once.
    fn trial(&mut self) -> bool {
        let now = Instant::now();
        if self.left == 0 {
            // The window can move to another display at any time.
            if now - self.done > Duration::from_secs(2) {
                self.left = Self::TRIAL;
            }
        } else {
            self.left -= 1;
            if self.left == Self::TRIAL / 2 {
                self.half = now;
            } else if self.left == 0 {
                self.each = (now - self.half) / (Self::TRIAL / 2);
                self.done = now;
            }
        }
        self.left > 0
    }
}

pub struct Player {
    tracks: Vec<String>,
    selected: usize,
    handle: NonNull<c_void>,
    /// Shared with the decoder. Must be deleted after it closes.
    source: Option<(Arc<glow::Context>, glow::Texture)>,
    picture: Option<cinema::Picture>,
    /// Keep the picture on screen before the next one replaces it.
    pub keep: bool,
    kept: Option<TextureId>,
    /// How much of the kept picture lies over the current one.
    pub veil: f32,
    flight: motion::Flight,
    /// The picture of its tile in Library, to show until the first frame.
    cover: Option<TextureHandle>,
    /// Where its picture was drawn last, on the screen.
    pub shown_at: Rect,
    pub path: PathBuf,
    /// Where the button at the top goes.
    pub back: &'static str,
    /// How loud the Library plays, from zero to one, and what the engine was
    /// told. Only for listening: no clip or export changes.
    volume: f32,
    told: Option<f32>,
    /// What was pressed, once looked for. Studio has its own.
    inputs: Option<Option<overlay::View>>,
    position: f64,
    /// When the position was read.
    read: Instant,
    beat: Beat,
    /// Told to play, while the engine still says that it is paused.
    starting: bool,
    duration: f64,
    fps: f64,
    /// The frame on screen, from its presentation time.
    shown: i64,
    /// Seconds that Windows adds to every frame's time, usually none.
    ahead: f64,
    /// The frame to show after the one under way.
    again: Option<i64>,
    state: i32,
    muted: bool,
    rate: usize,
    scrub: Option<Scrub>,
    /// The frame to show next, and the request already sent for it.
    aim: Option<i64>,
    sent: Option<(i64, Instant)>,
    resume: bool,
    /// Playback speed set by an edit.
    pace: f64,
    speeds: bool,
    error: bool,
    pub fullscreen: bool,
    restore_full: bool,
    last_move: Instant,
    pub signs: Vec<Sign>,
    /// The frame and track to return to once a reopened clip has loaded.
    restore: Option<(i64, usize)>,
    #[cfg(test)]
    placed: Rect,
}

/// A place on the timeline worth jumping to.
pub struct Sign {
    /// Seconds from the start.
    pub at: f64,
    pub label: String,
    /// Seen or marked, not only guessed from loud sound.
    pub own: bool,
}
impl Sign {
    pub fn new(at: f64, label: &str, own: bool) -> Self {
        Self {
            at,
            label: label.into(),
            own,
        }
    }
}

/// Everything needed to reopen a clip where it was, without its decoder.
pub struct Parked {
    path: PathBuf,
    frame: i64,
    selected: usize,
    rate: usize,
    muted: bool,
    fps: f64,
    duration: f64,
    fullscreen: bool,
    restore_full: bool,
}
impl Parked {
    /// A clip which has not been open yet. It loads paused on its first frame.
    pub fn fresh(path: PathBuf) -> Self {
        Self {
            path,
            frame: 0,
            selected: 0,
            rate: 2,
            muted: false,
            fps: 0.,
            duration: 0.,
            fullscreen: false,
            restore_full: false,
        }
    }
    /// The same place in another file.
    pub fn of(self, path: PathBuf) -> Self {
        // The first track of a timeline is its only one here.
        Self {
            path,
            selected: 0,
            ..self
        }
    }
    /// Reopen paused at the same frame.
    pub fn wake(self) -> Option<Player> {
        let mut movie = Player::open(self.path)?;
        // Stay silent until the clip is back at its frame.
        movie.command(3, 1.);
        movie.restore = Some((self.frame, self.selected));
        movie.shown = self.frame;
        movie.rate = self.rate;
        movie.muted = self.muted;
        movie.fps = self.fps;
        movie.duration = self.duration;
        movie.fullscreen = self.fullscreen;
        movie.restore_full = self.restore_full;
        Some(movie)
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        unsafe {
            vesper_close(self.handle.as_ptr());
            if let Some((gl, texture)) = self.source.take() {
                gl.delete_texture(texture);
            }
        }
    }
}

impl Player {
    pub fn open(path: PathBuf) -> Option<Self> {
        if !path.is_file() || !path.is_absolute() {
            return None;
        }
        let handle = if strip::is(&path) {
            let row = strip::row(&path)?;
            let files: Vec<_> = row.files.iter().map(|f| wide(f)).collect();
            let files: Vec<_> = files.iter().map(|f| f.as_ptr()).collect();
            unsafe {
                vesper_open_row(
                    row.data.as_ptr(),
                    row.data.len(),
                    files.as_ptr(),
                    files.len() as i32,
                    row.pieces.as_ptr(),
                    row.pieces.len() as i32,
                )
            }
        } else {
            unsafe { vesper_open(wide(&path).as_ptr()) }
        };
        let handle = NonNull::new(handle)?;
        Some(Self {
            handle,
            source: None,
            picture: None,
            keep: false,
            kept: None,
            veil: 0.,
            tracks: audio_tracks(&path).unwrap_or_default(),
            selected: 0,
            path,
            back: "Library",
            inputs: None,
            volume: Self::usual_volume(),
            told: None,
            flight: motion::Flight::default(),
            cover: None,
            shown_at: Rect::NOTHING,
            position: 0.,
            read: Instant::now(),
            beat: Beat::new(),
            starting: false,
            duration: 0.,
            fps: 0.,
            shown: 0,
            ahead: 0.,
            again: None,
            state: 0,
            muted: false,
            rate: 2,
            scrub: None,
            aim: None,
            sent: None,
            resume: false,
            pace: 1.,
            speeds: false,
            signs: vec![],
            error: false,
            fullscreen: false,
            restore_full: false,
            last_move: Instant::now(),
            restore: None,
            #[cfg(test)]
            placed: Rect::NOTHING,
        })
    }
    pub fn park(&self) -> Parked {
        let (frame, selected) = self
            .restore
            .unwrap_or((self.again.or(self.aim).unwrap_or(self.shown), self.selected));
        Parked {
            path: self.path.clone(),
            frame,
            selected,
            rate: self.rate,
            muted: self.muted,
            fps: self.fps,
            duration: self.duration,
            fullscreen: self.fullscreen,
            restore_full: self.restore_full,
        }
    }
    #[cfg(test)]
    pub fn shown(&self) -> i64 {
        self.shown
    }
    /// The number that lab/test_export.py drew on the picture.
    #[cfg(test)]
    pub fn number(&self) -> i64 {
        let bit = |(i, v): (usize, &[u8; 3])| i64::from(v[1] > 125) << i;
        self.columns()[..14].iter().enumerate().map(bit).sum()
    }
    /// Blue, green and red of 16 equal columns.
    #[cfg(test)]
    pub fn columns(&self) -> [[u8; 3]; 16] {
        let mut all = [[0; 3]; 16];
        let done = unsafe { vesper_columns(self.handle.as_ptr(), all.as_mut_ptr().cast()) };
        assert_eq!(done, 1);
        all
    }
    /// Prints what the player shows of VESPER_PLAYER_TEST in 16 columns.
    #[cfg(test)]
    pub fn read_colours(path: PathBuf) {
        let mut movie = Player::open(path).unwrap();
        let start = Instant::now();
        movie.restore = Some((30, 0));
        while movie.resting() != Some(30) {
            Self::pump();
            movie.advance(None);
            assert!(start.elapsed().as_secs() < 10);
            std::thread::sleep(Duration::from_millis(4));
        }
        println!("COLOURS {:?}", movie.columns());
    }
    #[cfg(test)]
    pub fn about(&self) -> String {
        format!(
            "state {} shown {} aim {:?} sent {:?} again {:?} resume {} at {}",
            self.state, self.shown, self.aim, self.sent, self.again, self.resume, self.position
        )
    }
    #[cfg(test)]
    pub fn pump() {
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        let null_mut = std::ptr::null_mut;
        unsafe {
            let mut msg = std::mem::zeroed();
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
    /// Checks run without sound.
    pub fn silence(&mut self) {
        self.muted = self.command(3, 1.);
    }
    /// The settled frame, for checks. None while loading, playing or seeking.
    pub fn resting(&self) -> Option<i64> {
        (self.state == 3 && self.restore.is_none() && self.aim.is_none() && self.sent.is_none())
            .then_some(self.shown)
    }
    /// Hold the controls on or off screen for a review render.
    pub fn review(&mut self, clear: bool) {
        self.last_move = Instant::now() - Duration::from_secs(if clear { 5 } else { 0 });
        if clear {
            self.speeds = false;
        }
    }
    /// Show these inputs, for review renders.
    pub fn pose_inputs(&mut self, file: PathBuf) {
        if self.inputs.is_none() {
            overlay::demo(&file, false);
            let mut view = overlay::View::of(file, Default::default());
            view.iter_mut().for_each(|v| v.on = true);
            self.inputs = Some(view);
        }
    }
    pub fn failed(&self) -> bool {
        self.state < 0
    }
    fn command(&mut self, action: i32, value: f64) -> bool {
        self.error = unsafe { vesper_control(self.handle.as_ptr(), action, value) } == 0;
        if action < 2 {
            self.starting = action == 1 && !self.error;
        }
        !self.error
    }
    /// Collect the newest decoded frame. Runs before each draw, with OpenGL
    /// current. Without a screen, frames only advance the timeline.
    pub fn advance(&mut self, screen: Option<&mut cinema::Screen>) {
        let p = self.handle.as_ptr();
        let mut count = 0;
        self.state = unsafe {
            vesper_state(
                p,
                &mut self.position,
                &mut self.duration,
                &mut self.fps,
                &mut count,
            )
        };
        self.read = Instant::now();
        self.starting &= self.state == 3;
        if self.state <= 0 {
            return;
        }
        // Container rates are rounded to 100 ns. Restore exact frame numbers.
        if self.fps <= 0. {
            self.fps = 60.;
        } else if (self.fps - self.fps.round()).abs() < 0.01 {
            self.fps = self.fps.round();
        }
        if count as usize != self.tracks.len() {
            self.tracks.clear();
        }
        if let Some((frame, track)) = self.restore.take() {
            self.command(0, 0.);
            if track != 0 && track < self.tracks.len() && self.command(6, track as f64) {
                self.selected = track;
            }
            self.command(4, SPEEDS[self.rate]);
            self.command(3, f64::from(self.muted));
            // A first jump to the very end leaves Windows' player with wrong
            // frame times. Coming from another frame, it gets there correctly.
            let frames = self.frames();
            if frame > 1 && frame + 3 >= frames {
                self.show_frame(frame / 2);
                self.again = Some(frame.min(frames - 1));
            } else {
                self.show_frame(frame);
            }
        }
        if let Some(screen) = &screen
            && self.source.is_none()
        {
            let gl = screen.gl().clone();
            self.source = unsafe { gl.create_texture() }.ok().map(|t| (gl, t));
        }
        let texture = self.source.as_ref().map_or(0, |(_, t)| t.0.get());
        let (mut stamp, mut w, mut h) = (0., 0, 0);
        let result = unsafe { vesper_frame(p, texture, &mut stamp, &mut w, &mut h) };
        if result != 0 {
            if let (Some(screen), Some((_, texture))) = (screen, &self.source) {
                if std::mem::take(&mut self.keep) {
                    self.kept = Some(screen.hold());
                }
                self.picture = Some(screen.store(*texture, w, h));
            }
            if result == 1 {
                unsafe { vesper_unlock(p) };
            }
            // Times past the end are shifted. The engine's own position is not,
            // and equals the frame's time while paused.
            if stamp - self.ahead > self.duration + 0.5 / self.fps {
                self.ahead = stamp - self.position;
            } else if stamp < self.ahead {
                self.ahead = 0.;
            }
            self.shown = ((stamp - self.ahead) * self.fps + 0.02).floor() as i64;
        }
        self.settle(result != 0);
    }
    fn seeking(&self) -> bool {
        unsafe { vesper_control(self.handle.as_ptr(), 7, 0.) != 0 }
    }
    /// Work towards the wanted frame. Only one request is in flight, and the
    /// latest target replaces any others, so a drag never builds a queue.
    fn settle(&mut self, arrived: bool) {
        if let Some((target, at)) = self.sent {
            // The previous frame can be delivered once more after a request.
            // Paused clips therefore wait for the exact frame. Files with an
            // uneven frame rate may not have it, so stop waiting after a while.
            let busy = self.seeking();
            let settled = !busy && at.elapsed() > Duration::from_millis(400);
            let landed = !busy && (self.shown == target || (arrived && self.state == 2));
            if !landed && !settled && at.elapsed() < Duration::from_millis(1500) {
                return;
            }
            self.sent = None;
            if self.aim == Some(target) {
                self.aim = self.again.take();
            }
        }
        if let Some(target) = self.aim {
            if target == self.shown && self.state == 3 {
                self.aim = self.again.take();
            } else {
                // Decoding just the next frame is much quicker than a seek.
                if self.state == 3 && target == self.shown + 1 {
                    self.command(5, 0.);
                } else {
                    self.command(2, (target as f64 + 0.5) / self.fps);
                }
                self.sent = Some((target, Instant::now()));
            }
        }
        if self.aim.is_none() && self.scrub.is_none() && std::mem::take(&mut self.resume) {
            self.command(1, 0.);
        }
    }
    fn frames(&self) -> i64 {
        ((self.duration * self.fps).round() as i64).max(1)
    }
    pub fn show_frame(&mut self, frame: i64) {
        self.again = None;
        self.aim = Some(frame.clamp(0, self.frames() - 1));
        self.settle(false);
    }
    /// Fetch the frame on screen once more, after something else was there.
    pub fn redraw(&mut self) {
        (self.picture, self.kept) = (None, None);
        if self.state == 3 && self.aim.is_none() && self.sent.is_none() && self.restore.is_none() {
            self.command(2, (self.shown as f64 + 0.5) / self.fps);
            self.sent = Some((self.shown, Instant::now()));
        }
    }
    fn seek(&mut self, seconds: f64) {
        self.show_frame((seconds * self.fps + 0.02).floor() as i64);
    }
    pub fn playing(&self) -> bool {
        self.state == 2 || self.resume
    }
    /// Playing without a jump under way, so the position can be trusted.
    pub fn rolling(&self) -> bool {
        self.state == 2 && self.aim.is_none() && self.sent.is_none()
    }
    /// The frame being shown or sought. Fractions only occur while playing.
    pub fn head(&self) -> f64 {
        if self.state == 2 && self.aim.is_none() {
            self.position * self.fps
        } else {
            self.again.or(self.aim).unwrap_or(self.shown) as f64
        }
    }
    pub fn pause(&mut self) {
        self.resume = false;
        if self.state == 2 {
            self.command(0, 0.);
            self.state = 3;
        }
    }
    /// Play at an edit's speed.
    pub fn pace(&mut self, speed: f64) {
        if self.state > 0 && self.pace != speed && self.command(4, speed) {
            self.pace = speed;
        }
    }
    /// The playback clock in seconds, as of the last `advance`.
    pub fn clock(&self) -> f64 {
        self.position
    }
    pub fn unsilence(&mut self) {
        self.muted = !self.command(3, 0.);
    }
    pub fn play_from(&mut self, frame: i64) {
        self.resume = true;
        self.show_frame(frame);
    }
    /// Stay paused on a frame, also while the clip still loads.
    pub fn wait_at(&mut self, frame: i64) {
        if let Some(place) = &mut self.restore {
            place.0 = frame;
        } else if self.again.or(self.aim).unwrap_or(self.shown) != frame {
            self.show_frame(frame);
        }
    }
    /// Take over from another player of the same clip, which stops. This one
    /// waits on `frame` and starts at once.
    pub fn relieve(&mut self, other: &mut Player, frame: i64) {
        other.pause();
        self.picture = other.picture;
        self.kept = other.kept;
        self.last_move = other.last_move;
        self.play_from(frame);
    }
    /// Go on where another player is, whose file was replaced.
    pub fn succeed(&mut self, other: &mut Player) {
        let (frame, playing) = (other.head() as i64, other.playing());
        other.pause();
        self.picture = other.picture;
        self.kept = other.kept;
        self.last_move = other.last_move;
        if playing {
            self.play_from(frame);
        } else {
            self.wait_at(frame);
        }
    }
    pub fn listening(&self) -> Option<&str> {
        self.tracks.get(self.selected).map(String::as_str)
    }
    fn step(&mut self, by: i64) {
        self.resume = false;
        if self.state == 2 {
            self.command(0, 0.);
            self.state = 3;
        }
        self.show_frame(self.aim.unwrap_or(self.shown) + by);
    }
    fn toggle_play(&mut self) {
        if self.state == 2 || self.resume {
            self.resume = false;
            self.command(0, 0.);
        } else if self.state == 1 {
            self.seek(0.);
            self.resume = true;
        } else if self.aim.is_some() {
            self.resume = true;
        } else {
            self.command(1, 0.);
        }
    }
    fn set_rate(&mut self, index: usize) {
        if self.command(4, SPEEDS[index]) {
            self.rate = index;
        }
    }
    pub fn cycle_audio(&mut self) {
        let next = (self.selected + 1) % self.tracks.len();
        if self.command(6, next as f64) {
            self.selected = next;
        }
    }
    fn toggle_full(&mut self, ctx: &Context) {
        if !self.fullscreen {
            self.restore_full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        }
        self.flight.start(ctx);
        self.fullscreen = !self.fullscreen;
        self.speeds = false;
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
                let scale = density::cinema_scale(area.size());
                let size = area.size() / scale;
                let layer = LayerId::new(Order::Middle, Id::new("fullscreen-clip"));
                ctx.set_transform_layer(layer, emath::TSTransform::new(area.min.to_vec2(), scale));
                let bounds = Rect::from_min_size(Pos2::ZERO, size);
                let mut canvas = ui.new_child(UiBuilder::new().layer_id(layer).max_rect(bounds));
                canvas.set_clip_rect(bounds);
                self.show(&mut canvas, "", 0., false);
            });
    }
    /// Draw the frame inside `area`, keeping its shape. Returns its place on
    /// the screen, which the glass needs to line up its refraction.
    /// Grow out of a tile at this place on the screen, which shows `cover`.
    pub fn grow(&mut self, ctx: &Context, from: Rect, cover: TextureHandle) {
        self.flight.start_from(ctx, from);
        self.cover = Some(cover);
    }
    pub fn cover(&self) -> Option<TextureHandle> {
        self.cover.clone()
    }
    fn paint(&mut self, ui: &Ui, area: Rect) -> Rect {
        let map = ui
            .ctx()
            .layer_transform_to_global(ui.layer_id())
            .unwrap_or_default();
        let slot = map.inverse() * self.flight.place(ui.ctx(), map * area);
        #[cfg(test)]
        {
            self.placed = map * slot;
        }
        // Its first frame takes a moment. The tile's picture is the same clip.
        let cover = self.cover.as_ref().map(|c| (c.id(), c.size_vec2()));
        let picture = self.picture.map(|p| (p.sharp, p.size));
        let Some((texture, size)) = picture.or(cover) else {
            return map * slot;
        };
        let fit = (slot.width() / size.x).min(slot.height() / size.y);
        let mut video = Rect::from_center_size(slot.center(), size * fit);
        // Absorb rounding, which would leave a hairline at the screen edge.
        if (video.width() - slot.width()).abs() < 1.5
            && (video.height() - slot.height()).abs() < 1.5
        {
            video = slot;
        }
        let whole = Rect::from_min_max(Pos2::ZERO, pos2(1., 1.));
        let radius = if self.fullscreen { 0 } else { 14 };
        let shape = |r| epaint::RectShape::filled(r, radius, Color32::WHITE);
        self.shown_at = map * video;
        if self.flight.flying() && cover.is_some() && !self.fullscreen {
            // Over both pages, which fade into each other meanwhile.
            let layer = LayerId::new(Order::Foreground, Id::new("clip-grows"));
            let painter = ui.ctx().layer_painter(layer);
            painter.add(shape(map * video).with_texture(texture, whole));
        } else {
            ui.painter().add(shape(video).with_texture(texture, whole));
        }
        map * video
    }
    /// The frame on screen, for showing parts of it elsewhere.
    pub fn sharp(&self) -> Option<TextureId> {
        self.picture.map(|p| p.sharp)
    }
    /// Draw the picture and keep the page awake while it changes.
    pub fn stage(&mut self, ui: &Ui, area: Rect) -> Rect {
        let video = self.paint(ui, area);
        self.keep_awake(ui);
        video
    }
    /// Draw the kept part of the frame as a finished video will show it, with
    /// its blurred edges. `out` has the video's shape.
    pub fn rehearse(&mut self, ui: &Ui, out: Rect, [x, y, w, h]: [f32; 4]) {
        self.keep_awake(ui);
        let Some(picture) = self.picture else {
            return;
        };
        let p = ui.painter().with_clip_rect(ui.clip_rect().intersect(out));
        let put = |r: Rect, radius: u8, id: TextureId, from: Rect, tint: Color32| {
            p.add(epaint::RectShape::filled(r, radius, tint).with_texture(id, from));
        };
        let ratio = out.aspect_ratio();
        // Until the next picture has come, the one to keep is still shown.
        let veil = (self.kept.filter(|_| self.veil > 0. && !self.keep))
            .map(|id| (id, Color32::WHITE.gamma_multiply(self.veil)));
        // The kept part as large as fits. Smaller than the frame when it holds
        // more than the crop would.
        let own = picture.size.x / picture.size.y;
        let shape = w * own / h;
        let fit = vec2(
            out.width().min(out.height() * shape),
            out.height().min(out.width() / shape),
        );
        if fit.x < out.width() - 0.75 || fit.y < out.height() - 0.75 {
            // What fills the whole frame, of that part.
            let part = vec2((ratio / shape).min(1.) * w, (shape / ratio).min(1.) * h);
            let back = Rect::from_center_size(pos2(x + w * 0.5, y + h * 0.5), part);
            put(out, 12, picture.soft, back, Color32::from_gray(210));
            let inner = Rect::from_center_size(out.center(), fit);
            put(inner, 0, picture.sharp, rect(x, y, w, h), Color32::WHITE);
            if let Some((id, tint)) = veil {
                put(inner, 0, id, rect(x, y, w, h), tint);
            }
        } else {
            put(out, 12, picture.sharp, rect(x, y, w, h), Color32::WHITE);
            if let Some((id, tint)) = veil {
                put(out, 12, id, rect(x, y, w, h), tint);
            }
        }
    }
    /// Time until the next frame of the clip. None while draws have to follow
    /// each other at once, to show every frame at the right moment.
    fn until_next(&mut self) -> Option<Duration> {
        let speed = SPEEDS[self.rate] * self.pace;
        let frame = 1. / (self.fps.max(1.) * speed);
        // A display that is not much faster than the clip sets the time itself.
        if self.beat.trial() || self.beat.each.as_secs_f64() * 3. > frame {
            return None;
        }
        let next = (self.shown + 1) as f64 / self.fps.max(1.);
        // At least 60 a second, for a playhead that glides in slow motion too.
        let left = ((next - self.position) / speed).clamp(0., 1. / 60.);
        // Look every millisecond for a frame that is late.
        let left = Duration::from_secs_f64(left);
        Some(
            left.saturating_sub(self.read.elapsed())
                .max(Duration::from_millis(1)),
        )
    }
    fn keep_awake(&mut self, ui: &Ui) {
        let ctx = ui.ctx();
        // Follow the clip while frames move. An idle clip needs no redraws.
        if self.state == 2 && ui.input(|i| i.focused) {
            match self.until_next() {
                // egui takes the length of a frame at 60 Hz off every wait.
                Some(wait) => ctx.request_repaint_after(
                    wait + Duration::from_secs_f32(ui.input(|i| i.predicted_dt)),
                ),
                None => ctx.request_repaint(),
            }
        } else {
            let busy = self.state != 3 && self.state != 1 || self.sent.is_some() || self.resume;
            let wait = match self.state {
                // Beside a game or another window, fewer pictures will do.
                2 if self.sent.is_none() && self.aim.is_none() => 33,
                _ if busy => 8,
                // Nothing happens by itself here.
                _ => 1000,
            };
            ctx.request_repaint_after(Duration::from_millis(wait));
        }
        if self.sent.is_some() || self.aim.is_some() || self.starting {
            ctx.request_repaint();
        }
    }
    /// `side` is the width kept free at the right, for details about the clip.
    pub fn show(&mut self, ui: &mut Ui, title: &str, side: f32, blocked: bool) -> bool {
        let full = self.fullscreen;
        let (dx, dy) = extra(ui);
        let dx = dx - side;
        let typing = ui.ctx().wants_keyboard_input();
        if ui.input(|i| {
            i.pointer.delta() != Vec2::ZERO || i.pointer.any_down() || !i.keys_down.is_empty()
        }) {
            self.last_move = Instant::now();
        }
        let playing =
            self.state == 2 || self.resume || self.scrub.as_ref().is_some_and(|s| s.resume);
        let hide = full
            && self.state == 2
            && !self.speeds
            && self.last_move.elapsed() > Duration::from_secs(2);
        let reveal = if ui.style().animation_time > 0. {
            ui.ctx().animate_bool_with_time_and_easing(
                Id::new("player-controls"),
                !hide,
                0.26,
                emath::easing::cubic_in_out,
            )
        } else {
            f32::from(!hide)
        };
        let hidden = full && hide && reveal <= 0.;
        let key = |k| {
            !blocked
                && !typing
                && ui.input(|i| {
                    i.events.iter().any(|e| {
                        matches!(e, Event::Key { key, pressed: true, repeat: false, modifiers, .. }
                        if modifiers.is_none() && *key == k)
                    })
                })
        };
        let escape = key(Key::Escape);
        if escape && self.speeds {
            self.speeds = false;
        } else if key(Key::F) || key(Key::F11) || (full && escape) {
            self.toggle_full(ui.ctx());
            return false;
        } else if !full && escape {
            return true;
        }
        if !full {
            if button(
                ui,
                rect(25., 96., 174., 43.),
                format!("‹   {}", self.back),
                false,
            ) {
                return true;
            }
            let title = if self.error {
                "Playback command unavailable".into()
            } else {
                recorder::short(title, 58)
            };
            text(ui, 221., 117., title, 24., WHITE);
        }
        let area = if full {
            ui.max_rect()
        } else {
            let r = rect(26., 155., 1348. + dx, 525. + dy);
            // A picture of quite another shape gets a frame of its own.
            let size = (self.picture.map(|p| p.size))
                .or(self.cover.as_ref().map(TextureHandle::size_vec2));
            let r = match size {
                Some(size) if !(0.6..1.7).contains(&(size.x / size.y / r.aspect_ratio())) => {
                    let room = r.shrink(5.);
                    let fit = (room.width() / size.x).min(room.height() / size.y);
                    Rect::from_center_size(r.center(), size * fit + Vec2::splat(10.))
                }
                _ => r,
            };
            media_slot(ui, r);
            r.shrink(5.)
        };
        let pressed = ui.interact(area, ui.id().with("expand-video"), Sense::click());
        if !blocked && pressed.double_clicked() {
            self.toggle_full(ui.ctx());
            return false;
        }
        if pressed.clicked() {
            self.speeds = false;
        }
        self.sound_out();
        let video = self.stage(ui, area);
        let seconds = self.shown as f64 / self.fps.max(1.);
        let inputs = (self.inputs).get_or_insert_with(|| overlay::View::find(&self.path));
        if let Some(inputs) = inputs.as_mut().filter(|_| self.fps > 0.) {
            let global = (ui.ctx().layer_transform_to_global(ui.layer_id())).unwrap_or_default();
            let own = self.picture.map_or(16. / 9., |p| p.size.x / p.size.y);
            let room = area.width().min(area.height() * own);
            inputs.show(ui, global.inverse() * video, room, seconds);
        }
        self.keys(ui, blocked);
        if hidden {
            ui.ctx().set_cursor_icon(CursorIcon::None);
            return false;
        }
        let bounds = ui.max_rect();
        if full {
            // The bar floats on the picture and bends it like any other glass.
            let wallpaper = self
                .picture
                .map(|p| glass::scene(ui.ctx(), p.sharp, p.soft, video));
            let width = (bounds.width() - 64.).min(1120.);
            let bar = Rect::from_min_size(
                pos2(
                    bounds.center().x - width * 0.5,
                    bounds.bottom() - 138. + 26. * (1. - reveal),
                ),
                vec2(width, 106.),
            );
            let opacity = ui.opacity();
            ui.multiply_opacity(reveal);
            self.controls(ui, bar, playing, blocked);
            ui.set_opacity(opacity);
            if let Some(previous) = wallpaper {
                glass::restore(ui.ctx(), previous);
            }
        } else {
            self.controls(ui, rect(26., 690. + dy, 1348. + dx, 98.), playing, blocked);
        }
        false
    }
    /// Go to a place, starting a little earlier to show how it happened.
    pub fn visit(&mut self, at: f64) {
        self.seek((at - 2.).max(0.));
    }
    fn volume_file() -> PathBuf {
        library::settings().join("player-volume.json")
    }
    fn usual_volume() -> f32 {
        let saved = library::read(&Self::volume_file()).unwrap_or(1_f32);
        if (0.0..=1.).contains(&saved) {
            saved
        } else {
            1.
        }
    }
    /// The next clip starts as loud. A louder one is never muted.
    fn set_volume(&mut self, volume: f32, keep: bool) {
        self.volume = volume.clamp(0., 1.);
        if self.muted && self.volume > 0. && self.command(3, 0.) {
            self.muted = false;
        }
        if keep && !cfg!(test) {
            let _ = library::store(&Self::volume_file(), &self.volume);
        }
    }
    /// Tell the engine, also after it was opened again.
    fn sound_out(&mut self) {
        if self.state > 0 && self.told != Some(self.volume) {
            // Ears hear steps like this as even.
            if self.command(9, f64::from(self.volume).powi(2)) {
                self.told = Some(self.volume);
            }
        }
    }
    fn keys(&mut self, ui: &mut Ui, blocked: bool) {
        if blocked || ui.ctx().wants_keyboard_input() {
            return;
        }
        let press = |key| ui.input_mut(|i| i.consume_key(Modifiers::NONE, key));
        if press(Key::Space) {
            self.toggle_play();
        }
        let now = self.aim.unwrap_or(self.shown) as f64 / self.fps.max(1.);
        if press(Key::ArrowLeft) {
            self.seek(now - 5.);
        }
        if press(Key::ArrowRight) {
            self.seek(now + 5.);
        }
        for (key, by) in [(Key::ArrowUp, 0.05), (Key::ArrowDown, -0.05)] {
            if press(key) {
                self.set_volume(self.volume + by, true);
            }
        }
        if press(Key::Comma) {
            self.step(-1);
        }
        if press(Key::Period) {
            self.step(1);
        }
        if press(Key::OpenBracket) {
            self.set_rate(self.rate.saturating_sub(1));
        }
        if press(Key::I)
            && let Some(Some(inputs)) = &mut self.inputs
        {
            inputs.toggle();
        }
        if press(Key::CloseBracket) {
            self.set_rate((self.rate + 1).min(SPEEDS.len() - 1));
        }
    }
    fn controls(&mut self, ui: &mut Ui, bar: Rect, playing: bool, blocked: bool) {
        // Clicks between the buttons must not reach the picture underneath.
        ui.interact(bar, ui.id().with("player-bar"), Sense::click());
        surface(ui, bar, 30, Surface::Bar);
        self.timeline(ui, bar, blocked);
        let y = bar.bottom() - 34.;
        let c = bar.center().x;
        let at = |x: f32| Rect::from_center_size(pos2(x, y), Vec2::splat(42.));
        let label = if playing { "Pause" } else { "Play" };
        let big = Rect::from_center_size(pos2(c, y), Vec2::splat(52.));
        let morph = tween(ui, ui.id().with("play-shape"), playing);
        if icon_button(ui, big, label, true, |p, c, ink| {
            icons::play_pause(p, c, morph, ink)
        }) {
            self.toggle_play();
        }
        let now = self.aim.unwrap_or(self.shown) as f64 / self.fps.max(1.);
        for (x, label, seconds) in [
            (-124., "Back 5 seconds", -5.),
            (124., "Forward 5 seconds", 5.),
        ] {
            if icon_button(ui, at(c + x), label, false, |p, c, ink| {
                icons::skip(p, c, seconds > 0., ink)
            }) {
                self.seek(now + seconds);
            }
        }
        for (x, label, by) in [(-68., "Previous frame", -1), (68., "Next frame", 1)] {
            if icon_button(ui, at(c + x), label, false, |p, c, ink| {
                icons::frame(p, c, by > 0, ink)
            }) {
                self.step(by);
            }
        }
        let left = bar.left() + 20.;
        if button(
            ui,
            rect(left, y - 19., 78., 38.),
            format!("{}×", SPEEDS[self.rate]),
            self.speeds || self.rate != 2,
        ) {
            self.speeds = !self.speeds;
        }
        if !self.tracks.is_empty()
            && button(
                ui,
                rect(left + 88., y - 19., 150., 38.),
                format!("Audio   {}", self.tracks[self.selected]),
                self.selected != 0,
            )
        {
            self.cycle_audio();
        }
        if let Some(Some(inputs)) = &mut self.inputs
            && button(
                ui,
                rect(bar.right() - 328., y - 19., 96., 38.),
                "Inputs",
                inputs.on,
            )
        {
            inputs.toggle();
        }
        let mut volume = if self.muted { 0. } else { self.volume };
        ui.spacing_mut().slider_width = 92.;
        let slider = Slider::new(&mut volume, 0.0..=1.).show_value(false);
        let hit = ui
            .put(rect(bar.right() - 216., y - 14., 100., 28.), slider)
            .on_hover_text(format!("Volume {:.0}%", self.volume * 100.));
        if hit.changed() {
            self.set_volume(volume, false);
        }
        if hit.drag_stopped() || hit.clicked() {
            self.set_volume(self.volume, true);
        }
        let label = if self.muted { "Unmute" } else { "Mute" };
        let muted = self.muted || self.volume == 0.;
        if icon_button(ui, at(bar.right() - 92.), label, false, |p, c, ink| {
            icons::speaker(p, c, muted, ink)
        }) && self.command(3, f64::from(!self.muted))
        {
            self.muted = !self.muted;
        }
        let full = self.fullscreen;
        let label = if full {
            "Exit fullscreen"
        } else {
            "Fullscreen"
        };
        if icon_button(ui, at(bar.right() - 42.), label, false, |p, c, ink| {
            icons::expand(p, c, full, ink)
        }) {
            self.toggle_full(ui.ctx());
        }
        if self.speeds {
            let menu = rect(left - 6., bar.top() - 62., 6. * 72. + 12., 50.);
            ui.interact(menu, ui.id().with("speed-menu"), Sense::click());
            surface(ui, menu, 25, Surface::Bar);
            for (i, speed) in SPEEDS.iter().enumerate() {
                let r = rect(left + i as f32 * 72., menu.top() + 6., 68., 38.);
                if button(ui, r, format!("{speed}×"), self.rate == i) {
                    self.set_rate(i);
                    self.speeds = false;
                }
            }
        }
    }
    fn timeline(&mut self, ui: &mut Ui, bar: Rect, blocked: bool) {
        let frames = self.frames() as f64;
        let y = bar.top() + 27.;
        let track =
            Rect::from_x_y_ranges(bar.left() + 94.0..=bar.right() - 94., y - 13.0..=y + 13.);
        let response = ui
            .interact(
                track.expand2(vec2(8., 0.)),
                ui.id().with("timeline"),
                Sense::click_and_drag(),
            )
            .on_hover_cursor(CursorIcon::PointingHand);
        let place =
            |frame: f64| track.left() + track.width() * (frame / frames).clamp(0., 1.) as f32;
        let held = response.is_pointer_button_down_on() && !blocked && self.duration > 0.;
        if held && let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
            let x = pos.x_in(ui) - track.left();
            let frame = Scrub::at(x, track.width(), frames);
            if let Some(scrub) = &mut self.scrub {
                scrub.frame = frame;
            } else {
                let resume = self.state == 2 || self.resume;
                self.resume = false;
                self.command(0, 0.);
                self.scrub = Some(Scrub { frame, resume });
            }
            let target = self.scrub.as_ref().unwrap().frame as i64;
            if self.aim.or(self.sent.map(|s| s.0)).unwrap_or(self.shown) != target {
                self.show_frame(target);
            }
            ui.ctx().request_repaint();
        } else if let Some(scrub) = self.scrub.take() {
            self.resume = scrub.resume;
            self.show_frame(scrub.frame as i64);
        }
        let frame = self.scrub.as_ref().map_or_else(
            || {
                if self.state == 2 && self.aim.is_none() {
                    self.position * self.fps
                } else {
                    self.aim.unwrap_or(self.shown) as f64
                }
            },
            |s| s.frame,
        );
        let at = place(frame);
        let grow = tween(
            ui,
            ui.id().with("timeline-grow"),
            response.hovered() || held,
        );
        let half = 2.2 + 1.3 * grow;
        let line = |from: f32, to: f32| {
            Rect::from_min_max(pos2(from, y - half), pos2(to.max(from), y + half))
        };
        let p = ui.painter();
        p.rect_filled(
            line(track.left(), track.right()),
            4,
            Color32::from_white_alpha(58),
        );
        p.rect_filled(line(track.left(), at), 4, WHITE);
        p.circle_filled(pos2(at, y), 6. + 2.5 * grow, WHITE);
        let mut wanted = None;
        for (i, sign) in self.signs.iter().enumerate() {
            let c = pos2(place(sign.at * self.fps), y - 14.);
            let hit = ui
                .interact(
                    Rect::from_center_size(c, vec2(14., 14.)),
                    ui.id().with(("sign", i)),
                    Sense::click(),
                )
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(format!("{} at {}", sign.label, clock(sign.at as f32)));
            let size = if hit.hovered() { 5.5 } else { 4. };
            let shape = [
                vec2(0., -size),
                vec2(size, 0.),
                vec2(0., size),
                vec2(-size, 0.),
            ]
            .map(|v| c + v)
            .to_vec();
            let fill = if sign.own {
                WHITE
            } else {
                Color32::from_gray(40)
            };
            ui.painter().add(Shape::convex_polygon(
                shape,
                fill,
                Stroke::new(1.3_f32, WHITE),
            ));
            if hit.clicked() && !blocked {
                wanted = Some(sign.at);
            }
        }
        if let Some(at) = wanted {
            self.visit(at);
        }
        let p = ui.painter();
        let seconds = (frame / self.fps.max(1.)) as f32;
        let small = FontId::proportional(16.);
        for (x, align, value) in [
            (track.left() - 18., Align2::RIGHT_CENTER, seconds),
            (
                track.right() + 18.,
                Align2::LEFT_CENTER,
                self.duration as f32,
            ),
        ] {
            p.text(pos2(x, y), align, clock(value), small.clone(), WHITE);
        }
        let still = self.state != 2 && !self.resume && self.duration > 0.;
        let dragged = self.scrub.is_some();
        if dragged || (still && !blocked && !self.speeds && FRAMES.load(Ordering::Relaxed)) {
            let x = at.clamp(bar.left() + 150., bar.right() - 150.);
            let tip = Rect::from_center_size(pos2(x, bar.top() - 30.), vec2(284., 38.));
            let words = format!(
                "{}.{:02}   ·   Frame {}",
                clock(seconds),
                (seconds.fract() * 100.) as u32,
                frame as i64 + 1
            );
            let by = stepper(ui, tip, &words);
            if by != 0 && !dragged {
                self.step(by);
            }
        }
    }
}
/// Raw pointer positions are in screen space. Convert to this layer.
pub(super) trait InLayer {
    fn x_in(self, ui: &Ui) -> f32;
}
impl InLayer for Pos2 {
    fn x_in(self, ui: &Ui) -> f32 {
        let map = ui
            .ctx()
            .layer_transform_to_global(ui.layer_id())
            .unwrap_or_default();
        (map.inverse() * self).x
    }
}
/// A bare symbol on glass. Only the primary control has its own surface.
pub(super) fn icon_button(
    ui: &Ui,
    r: Rect,
    label: &str,
    primary: bool,
    draw: impl FnOnce(&Painter, Pos2, Color32),
) -> bool {
    let id = ui
        .id()
        .with(("icon", r.center().x as i32, r.width() as i32));
    let response = ui
        .interact(r, id, Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), label));
    let hover = tween(ui, id.with("hover"), response.hovered());
    let down = tween(ui, id.with("down"), response.is_pointer_button_down_on());
    let r = r.expand(1.2 * hover - 2.4 * down);
    let radius = (r.width() * 0.5) as u8;
    if primary {
        surface(ui, r, radius, Surface::Control(0.35 + 0.65 * hover));
    } else {
        ui.painter()
            .rect_filled(r, radius, Color32::from_white_alpha((30. * hover) as u8));
    }
    if response.has_focus() {
        ui.painter().rect_stroke(
            r.expand(2.),
            radius,
            Stroke::new(1.5_f32, WHITE),
            StrokeKind::Outside,
        );
    }
    draw(ui.painter(), r.center(), WHITE);
    response.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ptr::null_mut;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    #[test]
    fn a_trial_measures_how_fast_the_window_draws() {
        let mut beat = Beat::new();
        // When each draw began and ended. A busy PC sleeps longer than asked.
        let mut times = vec![];
        let mut draw = |beat: &mut Beat| {
            std::thread::sleep(Duration::from_millis(5));
            let began = Instant::now();
            let more = beat.trial();
            times.push((began, Instant::now()));
            more
        };
        assert_eq!((0..Beat::TRIAL).filter(|_| draw(&mut beat)).count(), 7);
        let (half, last) = (times[3], times[7]);
        let least = (last.0 - half.1) / 4;
        assert!(least >= Duration::from_millis(5) && beat.each >= least);
        assert!(beat.each <= (last.1 - half.0) / 4, "{:?}", beat.each);
        let draw = |beat: &mut Beat| beat.trial();
        // Then no more, until it is time to look again.
        assert!(!draw(&mut beat));
        beat.done -= Duration::from_secs(3);
        assert!(draw(&mut beat) && beat.left == Beat::TRIAL);
    }
    /// The files that another program would get from a drag.
    fn carried(files: &[PathBuf]) -> Vec<PathBuf> {
        let mut out = vec![0; 32768];
        let n = unsafe { vesper_carried(listed(files).as_ptr(), out.as_mut_ptr(), out.len()) };
        out.split(|c| *c == 0)
            .take(n as usize)
            .map(|p| PathBuf::from(OsString::from_wide(p)))
            .collect()
    }
    #[test]
    fn dragged_files_arrive_whatever_their_names() {
        let root = std::env::temp_dir().join(format!("vesper drag {}", std::process::id()));
        let other = root.join("Other folder, É");
        std::fs::create_dir_all(&other).unwrap();
        // Windows writes a short folder name such as TEMPAD~1 out in full.
        let full = |files: &[PathBuf]| -> Vec<PathBuf> {
            let full = files.iter().map(|f| f.canonicalize().unwrap());
            full.collect()
        };
        let files = [
            root.join("Vesper-1-2.mp4"),
            root.join("It's a 'great' play, 100% & more; (1).mp4"),
            root.join("Été 日本語 🎮.mp4"),
            other.join("  two  spaces.mp4"),
        ];
        for file in &files {
            std::fs::write(file, b"clip").unwrap();
        }
        assert_eq!(full(&carried(&files[1..2])), full(&files[1..2]));
        // From several folders, in the order they were chosen.
        assert_eq!(full(&carried(&files)), full(&files));
        // A clip that is gone stops the drag, instead of leaving one out.
        assert!(carried(&[files[0].clone(), root.join("gone.mp4")]).is_empty());
        assert!(carried(&[]).is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn the_playhead_is_under_the_pointer() {
        // A minute at 120 fps on a timeline of 1000 points.
        for x in [0., 1., 250., 500.5, 999.] {
            let frame = Scrub::at(x, 1000., 7200.);
            assert!((frame / 7.2 - f64::from(x)).abs() < 0.01, "{x} {frame}");
        }
        // Never leaves the clip.
        assert_eq!(Scrub::at(-40., 1000., 7200.), 0.);
        assert_eq!(Scrub::at(1400., 1000., 7200.), 7199.);
    }
    #[test]
    #[ignore = "Windows desktop and a video by lab/colour_check.py"]
    fn colours_of_the_preview() {
        Player::read_colours(std::env::var_os("VESPER_PLAYER_TEST").unwrap().into());
    }
    #[test]
    #[ignore = "Windows desktop and a local 10+ second video-only MP4 via VESPER_PLAYER_TEST"]
    fn desktop_playback() {
        let path = PathBuf::from(std::env::var_os("VESPER_PLAYER_TEST").unwrap());
        assert!(folder(None).unwrap().unwrap().is_absolute());
        let (image, duration) = thumbnail(&path, SMALL);
        println!("thumbnail {} duration {duration}", image.is_some());
        let mut movie = Player::open(path).expect("Media Foundation open");
        let pump = |movie: &mut Player| {
            unsafe {
                let mut msg = std::mem::zeroed();
                while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            movie.advance(None);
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
                println!("SIGNAL {}", movie.tracks[movie.selected]);
            }
            return;
        }
        if std::env::var_os("VESPER_MULTITRACK_TEST").is_some() {
            assert_eq!(movie.tracks, ["Mix", "Game", "Mic", "Discord"]);
            let selected = |m: &Player| unsafe { vesper_control(m.handle.as_ptr(), 8, 0.) };
            assert_eq!(selected(&movie), 0);
            movie.cycle_audio();
            wait(&mut movie, |m| m.state == 2 && m.position > 0.55);
            assert_eq!(selected(&movie), 1);
            let before = movie.shown;
            wait(&mut movie, |m| m.position > 1.);
            assert!(movie.shown > before + 5, "Game must preserve video");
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
                assert_eq!(
                    unsafe { vesper_control(movie.handle.as_ptr(), 8, 0.) },
                    index
                );
            }
        }
        assert!(movie.command(1, 0.));
        wait(&mut movie, |m| m.state == 2 && m.position > 8.3);
        // Each speed must change real playback time and survive a seek.
        for (index, speed) in SPEEDS.iter().enumerate() {
            movie.set_rate(index);
            movie.seek(1.);
            wait(&mut movie, |m| m.sent.is_none() && m.aim.is_none());
            let (from, at) = (movie.position, Instant::now());
            while at.elapsed() < Duration::from_millis(1200) {
                pump(&mut movie);
                std::thread::sleep(Duration::from_millis(4));
            }
            let measured = (movie.position - from) / at.elapsed().as_secs_f64();
            println!("speed {speed} measured {measured:.3}");
            assert!(
                (measured / speed - 1.).abs() < 0.12,
                "{speed} ran at {measured}"
            );
        }
        movie.set_rate(2);
        movie.toggle_play();
        wait(&mut movie, |m| m.state == 3);
        // Dragged frames replace each other, and single steps are exact.
        for target in [240, 300, 301, 150] {
            movie.show_frame(target);
        }
        wait(&mut movie, |m| m.aim.is_none() && m.sent.is_none());
        assert_eq!(movie.shown, 150);
        for (by, expected) in [(1, 151), (1, 152), (-1, 151), (-1, 150), (-1, 149)] {
            movie.step(by);
            wait(&mut movie, |m| m.aim.is_none() && m.sent.is_none());
            assert_eq!(movie.shown, expected);
        }
        movie.seek(movie.duration - 0.2);
        movie.toggle_play();
        wait(&mut movie, |m| m.state == 1);
        movie.toggle_play();
        wait(&mut movie, |m| m.state == 2 && m.position < 1.);
        // Frame numbers stay right after the end, by replaying and by a jump.
        for target in [150, 90] {
            movie.toggle_play();
            wait(&mut movie, |m| m.state == 3);
            movie.show_frame(target);
            wait(&mut movie, |m| m.aim.is_none() && m.sent.is_none());
            println!("asked {target}, shown {}", movie.shown);
            assert_eq!(movie.shown, target);
            movie.seek(movie.duration - 0.2);
            movie.toggle_play();
            wait(&mut movie, |m| m.state == 1);
            movie.play_from(30);
            wait(&mut movie, |m| m.state == 2 && m.position < 1.);
        }
        movie.toggle_play();
        wait(&mut movie, |m| m.state == 3);
        // Windows counts on from the end when a clip opens on its last frame.
        let last = movie.frames() - 1;
        movie.show_frame(last);
        let parked = movie.park();
        drop(movie);
        let mut movie = parked.wake().expect("reopen");
        wait(&mut movie, |m| m.resting() == Some(m.frames() - 1));
        for target in [last, 200, last, 77, 78, 60] {
            movie.show_frame(target);
            wait(&mut movie, |m| m.aim.is_none() && m.sent.is_none());
            println!("asked {target}, shown {}", movie.shown);
            assert_eq!(movie.shown, target);
        }
        // Minimising closes the decoder. Coming back restores the same view.
        movie.set_rate(3);
        movie.muted = true;
        movie.show_frame(321);
        let parked = movie.park();
        drop(movie);
        let mut movie = parked.wake().expect("reopen");
        wait(&mut movie, |m| m.resting() == Some(321));
        assert!(movie.muted && movie.rate == 3);
        // The volume is told once, survives a new engine and ends a mute.
        movie.set_volume(0.5, true);
        movie.sound_out();
        assert!(!movie.muted && movie.told == Some(0.5));
        movie.set_volume(7., true);
        assert_eq!((movie.volume, movie.told), (1., Some(0.5)));
        assert!(movie.command(3, 1.));
        movie.muted = true;
        movie.set_rate(2);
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
        // Controls fade over the picture without changing its size.
        for frame in 0..60 {
            draw(&mut app, true, None);
            let movie = app.shelf.as_ref().unwrap().player.as_ref().unwrap();
            if frame > 30 {
                let screen = rect(0., 0., 1920., 1080.);
                assert!((movie.placed.min - screen.min).length() < 0.01);
                assert!((movie.placed.max - screen.max).length() < 0.01);
            }
        }
        let leaving = draw(&mut app, true, Some(Key::Escape));
        assert!(
            leaving.viewport_output[&ViewportId::ROOT]
                .commands
                .iter()
                .any(|cmd| matches!(cmd, ViewportCommand::Fullscreen(false)))
        );
        let movie = app.shelf.as_mut().unwrap().player.take().unwrap();
        assert!(!movie.fullscreen);
    }
}
