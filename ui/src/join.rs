//! Run one media worker at a time, and join recordings with it.
//! Join only the uninterrupted sequence containing the opened part.
use super::*;
use std::{
    ffi::OsString,
    io::{self, BufRead, BufReader, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
};

/// The program that does the work. A test is another one, so it asks Vesper.
pub fn own_program() -> io::Result<PathBuf> {
    if cfg!(test) {
        let built = std::env::var_os("VESPER_BIN").map(PathBuf::from);
        let built = built.unwrap_or_else(|| recorder::root().join("target/release"));
        return Ok(built.join("Vesper.exe"));
    }
    std::env::current_exe()
}

fn part(path: &Path) -> Option<(&str, u32, u32)> {
    let name = path.file_name()?.to_str()?;
    if !recorder::valid_clip(name) {
        return None;
    }
    let mut fields = name
        .strip_prefix("Recording-")?
        .strip_suffix(".mp4")?
        .split('-');
    let (session, first, last) = (
        fields.next()?,
        fields.next()?.parse().ok()?,
        fields.next()?.parse().ok()?,
    );
    (first <= last).then_some((session, first, last))
}

pub type Parts = Vec<(String, u64)>;
pub fn sequence<'a>(path: &Path, clips: impl Iterator<Item = (&'a Path, u64)>) -> Parts {
    let Some((id, _, _)) = part(path) else {
        return vec![];
    };
    let mut list: Vec<_> = clips
        .filter_map(|(p, size)| {
            if p.parent() != path.parent() {
                return None;
            }
            let (session, a, b) = part(p)?;
            (session == id).then_some((a, b, p, size))
        })
        .collect();
    list.sort_unstable_by_key(|v| v.0);
    let Some(index) = list.iter().position(|v| v.2 == path) else {
        return vec![];
    };
    if list.windows(2).any(|pair| pair[0].1 >= pair[1].0) {
        return vec![];
    }
    let mut left = index;
    let mut right = index;
    while left > 0 && list[left - 1].1.checked_add(1) == Some(list[left].0) {
        left -= 1;
    }
    while right + 1 < list.len() && list[right].1.checked_add(1) == Some(list[right + 1].0) {
        right += 1;
    }
    list[left..=right]
        .iter()
        .map(|(_, _, p, size)| (p.file_name().unwrap().to_string_lossy().into_owned(), *size))
        .collect()
}

#[derive(Clone)]
pub struct Job(Arc<Mutex<Progress>>);
struct Progress {
    message: String,
    done: bool,
    code: Option<i32>,
    cancelled: bool,
    control: Option<std::process::ChildStdin>,
}
/// Held while a worker is being started.
static STARTING: Mutex<()> = Mutex::new(());
/// Before the program ends: let a start that is under way finish, and allow no
/// more. Windows leaves a process that was only half started behind for good,
/// and that would keep the program's file in use.
pub fn settle() {
    std::mem::forget(STARTING.lock());
}

impl Job {
    /// The latest message, and the worker's result once it is done.
    pub fn report(&self) -> (String, Option<i32>) {
        let progress = self.0.lock().unwrap();
        (progress.message.clone(), progress.code)
    }
    pub fn status(&self) -> (String, bool) {
        let state = self.0.lock().unwrap();
        (state.message.clone(), state.done)
    }
    /// The worker's exit code once it has finished. -1 if it never ran.
    pub fn code(&self) -> Option<i32> {
        self.0.lock().unwrap().code
    }
    pub fn cancel(&self) {
        let mut state = self.0.lock().unwrap();
        if !state.done {
            state.cancelled = true;
            state.message = "Cancelling…".into();
            state.control = None;
        }
    }
    pub fn start(ctx: &Context, dir: PathBuf, parts: Parts, game: &str) -> Self {
        Self::launch_for(
            game,
            ctx,
            "join",
            vec![dir.into()],
            serde_json::to_vec(&parts).expect("serialize parts"),
            format!("Preparing {} recording parts…", parts.len()),
            |code| match code {
                0 => "Joined recording saved · Original parts kept",
                2 => "This joined recording already exists",
                3 => "Not enough free space to join the recording",
                4 => "Could not read or write recording files",
                6 => "Join cancelled · Original parts kept",
                5 => "Join failed · Check part continuity and audio tracks",
                _ => "Join unavailable · Check the folder and media tools",
            },
        )
    }
    /// Start another Vesper process which reads one line of JSON, prints its progress
    /// and reports the result through its exit code.
    pub fn launch(
        ctx: &Context,
        work: &'static str,
        args: Vec<OsString>,
        input: Vec<u8>,
        message: String,
        outcome: fn(i32) -> &'static str,
    ) -> Self {
        Self::launch_for("", ctx, work, args, input, message, outcome)
    }
    /// The same for a new video of `game`, which gets its tag.
    pub fn launch_for(
        game: &str,
        ctx: &Context,
        work: &'static str,
        args: Vec<OsString>,
        mut input: Vec<u8>,
        message: String,
        outcome: fn(i32) -> &'static str,
    ) -> Self {
        let job = Self(Arc::new(Mutex::new(Progress {
            message,
            done: false,
            code: None,
            cancelled: false,
            control: None,
        })));
        let state = job.clone();
        let ctx = ctx.clone();
        let game = game.to_owned();
        std::thread::spawn(move || {
            let run = || -> io::Result<i32> {
                input.push(b'\n');
                let starting = STARTING.lock();
                let mut child = Command::new(own_program()?)
                    .creation_flags(
                        windows_sys::Win32::System::Threading::CREATE_NO_WINDOW
                            | windows_sys::Win32::System::Threading::BELOW_NORMAL_PRIORITY_CLASS,
                    )
                    .current_dir(recorder::root())
                    .args(["--work", work])
                    .args(args)
                    .env("VESPER_GAME", game)
                    .env("VESPER_NOTES", details::notes_file())
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .spawn()?;
                drop(starting);
                // EOF after the request cancels the worker, including on UI exit.
                {
                    let mut control = child.stdin.take().unwrap();
                    let sent = control.write_all(&input).is_ok();
                    let mut progress = state.0.lock().unwrap();
                    if sent && !progress.cancelled {
                        progress.control = Some(control);
                    }
                }
                for line in BufReader::new(child.stdout.take().unwrap())
                    .lines()
                    .map_while(Result::ok)
                {
                    let mut progress = state.0.lock().unwrap();
                    if !progress.cancelled {
                        progress.message = line;
                    }
                    drop(progress);
                    ctx.request_repaint();
                }
                let result = child.wait()?;
                Ok(result.code().unwrap_or(-1))
            };
            let code = run().unwrap_or(-1);
            {
                let mut progress = state.0.lock().unwrap();
                progress.message = outcome(code).into();
                progress.done = true;
                progress.code = Some(code);
                progress.control = None;
            }
            ctx.request_repaint();
        });
        job
    }
}
