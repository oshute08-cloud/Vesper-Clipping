//! Work done outside the window: capture sessions, saving, exports, streams.
//! Each job is another Vesper process started with `--work <name>`, so a slow
//! or failed job can never hold up the window, and the window can close.
use super::*;
use std::{
    ffi::OsStr,
    fs,
    io::{self, Read},
    os::windows::{io::AsRawHandle, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

pub mod append;
mod care;
mod coder;
mod cut;
mod display;
mod export;
mod join;
mod line;
mod look;
pub mod media;
pub mod mp4;
mod notice;
mod pad;
mod pressed;
mod reel;
mod rtmp;
mod save;
mod session;
mod shortcuts;
mod sound;
mod stream;
mod titles;
mod tls;
mod webcam;

pub use coder::{Records, nvenc as nvidia, tall, upscaling, who_records};
pub use export::name_of;
pub use look::budget;
pub use save::publish;
pub use session::{Gate, Target};

/// Detached helpers need no console host. Each one costs a few megabytes.
pub const HIDDEN: u32 = 0x8;
pub const BELOW_NORMAL: u32 = 0x4000;
/// Only read the named file, as MP4.
pub const LOCAL: [&str; 4] = ["-protocol_whitelist", "file", "-f", "mov"];
pub const RATES: [i64; 5] = [30, 60, 120, 144, 240];

/// Why a job ended early. The window shows a message for each code.
#[derive(Debug)]
pub enum Fail {
    Cancelled,
    Exists,
    Space,
    Io(io::Error),
    Bad(&'static str),
    /// The chosen file size cannot hold this much video.
    TooLong,
    /// The graphics tool could not make the pictures.
    Tool,
}
pub type Done<T = ()> = Result<T, Fail>;
impl std::fmt::Display for Fail {
    fn fmt(&self, out: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(out, "{error}"),
            Self::Bad(why) => write!(out, "{why}"),
            other => write!(out, "{other:?}"),
        }
    }
}
impl Fail {
    fn code(&self) -> i32 {
        match self {
            Self::Cancelled => 6,
            Self::Exists => 2,
            Self::Space => 3,
            Self::Io(_) => 4,
            Self::Bad(_) | Self::Tool => 5,
            Self::TooLong => 7,
        }
    }
}
impl From<io::Error> for Fail {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::AlreadyExists => Self::Exists,
            io::ErrorKind::StorageFull => Self::Space,
            _ => Self::Io(error),
        }
    }
}
impl From<serde_json::Error> for Fail {
    fn from(_: serde_json::Error) -> Self {
        Self::Bad("Unreadable data")
    }
}
pub fn require(good: bool, why: &'static str) -> Done {
    if good { Ok(()) } else { Err(Fail::Bad(why)) }
}

pub fn tool(name: &str) -> PathBuf {
    recorder::root().join("target/release").join(name)
}
pub fn ffmpeg() -> PathBuf {
    recorder::root().join(".tools/ffmpeg.exe")
}
/// Tests compare with it. Vesper itself does not need it.
#[cfg(test)]
pub fn ffprobe() -> PathBuf {
    recorder::root().join(".tools/ffprobe.exe")
}

/// The clock that pictures and sound are stamped with, and its rate.
pub fn ticks() -> i64 {
    let mut value = 0;
    unsafe { windows_sys::Win32::System::Performance::QueryPerformanceCounter(&mut value) };
    value
}
pub fn frequency() -> i64 {
    let mut value = 0;
    unsafe { windows_sys::Win32::System::Performance::QueryPerformanceFrequency(&mut value) };
    value.max(1)
}

/// Wait for a process. False when the time is up.
pub fn ended(child: &Child, limit: Duration) -> bool {
    use windows_sys::Win32::{Foundation::WAIT_OBJECT_0, System::Threading::WaitForSingleObject};
    unsafe { WaitForSingleObject(child.as_raw_handle(), limit.as_millis() as u32) == WAIT_OBJECT_0 }
}

/// A pipe straight from one helper to the next. The standard library would
/// copy everything through this process, which is a lot for raw pictures.
pub fn link() -> io::Result<(Stdio, Stdio)> {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    let (mut read, mut write) = (std::ptr::null_mut(), std::ptr::null_mut());
    let made = unsafe {
        windows_sys::Win32::System::Pipes::CreatePipe(
            &mut read,
            &mut write,
            std::ptr::null(),
            1 << 20,
        )
    };
    if made == 0 {
        return Err(io::Error::last_os_error());
    }
    let own = |handle| Stdio::from(unsafe { OwnedHandle::from_raw_handle(handle) });
    Ok((own(read), own(write)))
}

static CANCELLED: AtomicBool = AtomicBool::new(false);
pub fn checkpoint() -> Done {
    if CANCELLED.load(Ordering::Relaxed) {
        Err(Fail::Cancelled)
    } else {
        Ok(())
    }
}

/// Run a media tool and return what it prints. Ends it on cancel or timeout.
pub fn run<S: AsRef<OsStr>>(
    program: &Path,
    args: impl IntoIterator<Item = S>,
    seconds: u64,
    flags: u32,
) -> Done<Vec<u8>> {
    checkpoint()?;
    let mut child = Command::new(program)
        .args(args)
        .creation_flags(flags)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut out = child.stdout.take().unwrap();
    let reader = thread::spawn(move || {
        let mut data = vec![];
        out.read_to_end(&mut data).map(|_| data)
    });
    let until = Instant::now() + Duration::from_secs(seconds);
    let result = loop {
        if ended(&child, Duration::from_millis(100)) {
            break Ok(());
        }
        if let Err(stop) = checkpoint() {
            break Err(stop);
        }
        if Instant::now() > until {
            break Err(Fail::Bad("A media tool took too long"));
        }
    };
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    let data = reader.join().map_err(|_| Fail::Bad("Reader failed"))??;
    result?;
    require(status.success(), "A media tool failed")?;
    Ok(data)
}

/// Bytes a normal user can still write in this folder.
pub fn free_space(folder: &Path) -> io::Result<u64> {
    // Checks can pretend that a disk is full, see lab/trouble_check.py.
    if let Some(told) = std::env::var_os("VESPER_FREE_FILE")
        && let Ok(text) = fs::read_to_string(told)
        && let Ok(free) = text.trim().parse()
    {
        return Ok(free);
    }
    use std::os::windows::ffi::OsStrExt;
    let path: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0;
    let ok = unsafe {
        windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
            path.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(free)
}

/// A name that no other file or pipe has.
pub fn unique() -> String {
    static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    // Seeded by Windows for each process, so another program cannot guess it.
    use std::hash::{BuildHasher, Hasher, RandomState};
    let half = || {
        let mut hash = RandomState::new().build_hasher();
        hash.write_u64(COUNT.fetch_add(1, Ordering::Relaxed));
        hash.write_i64(ticks());
        hash.finish()
    };
    format!("{:016x}{:016x}", half(), half())
}

/// The one line of JSON that a job gets. The window keeps the pipe open, so
/// its end means that the job was cancelled or the window is gone.
/// Note which game a finished file shows, when the app asked for that.
pub fn credit(target: &Path) {
    let game = std::env::var("VESPER_GAME").unwrap_or_default();
    if let (Some(notes), Some(name)) = (std::env::var_os("VESPER_NOTES"), target.file_name()) {
        shortcuts::write_note(Path::new(&notes), &name.to_string_lossy(), &game, &[]);
    }
}
/// The inputs and cameras of these clips now follow each other in this file.
pub fn keep_inputs(target: &Path, clips: &[(PathBuf, [f64; 2])]) {
    if let Some(notes) = std::env::var_os("VESPER_NOTES") {
        carry_inputs(Path::new(&notes), target, clips);
    }
}
pub fn carry_inputs(notes: &Path, target: &Path, clips: &[(PathBuf, [f64; 2])]) {
    let _ = crate::inputs::Track::joined(notes, target, clips);
    for kind in [crate::webcam::Kind::Webcam, crate::webcam::Kind::Light] {
        let _ = crate::webcam::Track::joined(notes, kind, target, clips);
    }
}
/// One picture of a video by FFmpeg, cut to this shape.
pub fn still(path: &Path, (w, h): (u32, u32), seconds: f64) -> Option<ColorImage> {
    let mut args = media::words(&format!(
        "-v error -nostdin -ss {:.2}",
        (seconds * 0.1).min(3.)
    ));
    args.extend(media::input(path));
    args.extend(media::words(&format!(
        "-map 0:v:0 -frames:v 1 -vf scale={w}:{h}:force_original_aspect_ratio=increase,\
         crop={w}:{h},format=rgb24 -f rawvideo pipe:1"
    )));
    let data = run(&ffmpeg(), args, 15, media::QUIET).ok()?;
    let size = [w as usize, h as usize];
    (data.len() == size[0] * size[1] * 3).then(|| ColorImage::from_rgb(size, &data))
}
fn request<T: serde::de::DeserializeOwned>() -> Done<T> {
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    follow_window();
    Ok(serde_json::from_str(&line)?)
}
fn follow_window() {
    thread::spawn(|| {
        while io::stdin().read(&mut [0]).is_ok_and(|n| n > 0) {}
        CANCELLED.store(true, Ordering::Relaxed);
    });
}

/// Run a job, and once more without AMD's own encoder and upscaler if those
/// had a part in its failure.
fn patient(job: impl Fn() -> Done) -> Done {
    match job() {
        Err(Fail::Bad(_) | Fail::Tool | Fail::TooLong) if coder::give_up_amd() => {
            media::say("Trying another way");
            job()
        }
        result => result,
    }
}

/// Whether H.264, HEVC and AV1 can be encoded here. Each is tried.
pub fn encoders() -> [bool; 3] {
    coder::codecs().map(|(_, codec, _)| {
        let args = format!(
            "-v error -f lavfi -i color=black:s=1920x1080:r=60 -frames:v 3 -c:v {} -f null -",
            codec.display()
        );
        run(&ffmpeg(), media::words(&args), 20, HIDDEN).is_ok()
    })
}
/// Whether a screen is in HDR.
pub fn hdr() -> bool {
    display::hdr()
}
/// Free bytes where this folder is or will be.
pub fn space(folder: &Path) -> Option<u64> {
    folder.ancestors().find_map(|f| free_space(f).ok())
}
/// Entry point of a job. Returns the exit code of the process.
pub fn main(name: &str, args: &[std::ffi::OsString]) -> i32 {
    let folder = || args.first().map(Path::new).ok_or(Fail::Bad("No folder"));
    let result = match name {
        "session" => session::main(args),
        "export" => request().and_then(|order| patient(|| export::main(&order))),
        "join" => folder().and_then(|f| join::main(f, request()?)),
        "append" => request().and_then(|wish| patient(|| append::main(&wish))),
        "reel" => folder().and_then(|f| {
            let wish = request()?;
            patient(|| reel::main(f, &wish))
        }),
        "titles" => request().and_then(|wish| titles::main(&wish)),
        "care" => {
            let _ = io::stdin().read_line(&mut String::new());
            follow_window();
            care::main(args)
        }
        "hardware" => folder().and_then(|clips| {
            let found = crate::hardware::Hardware::look(clips);
            media::say(&serde_json::to_string(&found)?);
            Ok(())
        }),
        "recover" => folder().and_then(join::recover),
        "weights" => folder().and_then(|file| {
            follow_window();
            let names: Vec<_> = args[1..].iter().filter_map(|n| n.to_str()).collect();
            let levels = export::recorded_mix(file, &names)?;
            media::say(&serde_json::to_string(&levels)?);
            Ok(())
        }),
        _ => return 1,
    };
    match result {
        Ok(()) => 0,
        Err(error) => {
            // Only the check scripts read this.
            eprintln!("{name}: {error}");
            error.code()
        }
    }
}
