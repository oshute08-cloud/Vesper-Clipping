//! What Vesper knows about clips besides their files: names given by hand,
//! the game, bookmarks and suggested titles. Clips themselves never change.
use super::*;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    io::Write,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
    time::SystemTime,
};

/// A higher number studies clips again.
const VERSION: u32 = 2;
/// How long the PC must be free of games and capture first.
const QUIET: Duration = Duration::from_secs(60);
const MOST_STUDIES: usize = 4000;
const GAMES: Duration = Duration::from_secs(5);

/// Written by `work::shortcuts` when a clip is saved.
#[derive(Clone, Default, serde::Deserialize)]
#[serde(default)]
pub struct Note {
    file: String,
    pub game: String,
    /// Bookmarks, in seconds from the start of the clip.
    pub marks: Vec<f64>,
}
#[derive(Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Study {
    pub version: u32,
    pub game: String,
    pub title: String,
    /// Seconds and what the game showed then.
    pub evidence: Vec<(f64, String)>,
    /// Loud parts, for clips from any game.
    pub moments: Vec<moments::Moment>,
    pub dismissed: bool,
}
type Finished = (String, Option<Study>);

#[derive(Default)]
pub struct Details {
    /// Empty in tests, which never write.
    home: PathBuf,
    titles: HashMap<String, String>,
    studies: HashMap<String, Study>,
    notes: HashMap<String, Note>,
    /// Games set by hand. An empty name means no game.
    games: HashMap<String, String>,
    notes_time: Option<SystemTime>,
    pub smart: bool,
    waiting: VecDeque<(String, PathBuf)>,
    /// Clips that could not be read in this session.
    skipped: HashSet<String>,
    running: Option<(String, Receiver<Finished>, Arc<AtomicBool>)>,
    quiet: Option<Instant>,
    listed: Option<Instant>,
    known: detect::Known,
    /// When games were last looked for, and whether one was open.
    /// When windows were last looked at, and the game among them.
    gaming: Option<(Instant, Option<String>)>,
    worker: worker::Worker,
}

/// Whether a file is a recording of Vesper, or a replay as OBS names it. Other
/// videos in the folder can be anything.
fn recorded(name: &str) -> bool {
    let day = name.strip_prefix("Replay ").and_then(|rest| rest.get(..11));
    let dated = day.is_some_and(|day| {
        day.char_indices().all(|(i, c)| match i {
            4 | 7 => c == '-',
            10 => c == ' ',
            _ => c.is_ascii_digit(),
        })
    });
    recorder::valid_clip(name) || dated && name.ends_with(".mp4")
}
pub fn notes_file() -> PathBuf {
    library::settings().join("clip-notes.jsonl")
}
fn study(path: &Path, game: &str, stop: &AtomicBool) -> Option<Study> {
    let moments = studio::suggest(path, stop)?;
    if stop.load(Ordering::Relaxed) {
        return None;
    }
    let mut child = Command::new(std::env::current_exe().ok()?)
        // Without a console, and only on time nobody else wants.
        .creation_flags(0x0800_0000 | 0x40)
        .args(["--work", "titles"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut input = serde_json::to_vec(&serde_json::json!({
        "path": path.to_string_lossy(), "game": game
    }))
    .ok()?;
    input.push(b'\n');
    let mut pipe = child.stdin.take()?;
    let _ = pipe.write_all(&input);
    let mut pipe = Some(pipe);
    let status = loop {
        if stop.load(Ordering::Relaxed) {
            // The worker ends itself and its helpers once this closes.
            pipe = None;
        }
        if let Some(status) = child.try_wait().ok()? {
            break status;
        }
        std::thread::sleep(Duration::from_millis(60));
    };
    drop(pipe);
    let mut out = String::new();
    std::io::Read::read_to_string(&mut child.stdout.take()?, &mut out).ok()?;
    if stop.load(Ordering::Relaxed) || !status.success() {
        return None;
    }
    let mut found: Study = serde_json::from_str(&out).ok()?;
    found.version = VERSION;
    found.moments = moments;
    Some(found)
}

impl Details {
    pub fn load() -> Self {
        let home = library::settings();
        let mut details = Self::default();
        details.titles = library::read(&home.join("titles.json")).unwrap_or_default();
        details.studies = library::read(&home.join("studies.json")).unwrap_or_default();
        details.smart = library::read(&home.join("smart-titles.json")).unwrap_or_default();
        details.games = library::read(&home.join("clip-games.json")).unwrap_or_default();
        details.home = home;
        details.read_notes(&notes_file());
        details
    }
    /// Read the notes again if a clip was saved since.
    pub fn refresh(&mut self) {
        if !self.home.as_os_str().is_empty() {
            self.read_notes(&notes_file());
        }
    }
    fn read_notes(&mut self, file: &Path) {
        let time = file.metadata().and_then(|m| m.modified()).ok();
        if time == self.notes_time {
            return;
        }
        self.notes_time = time;
        if let Ok(text) = std::fs::read_to_string(file) {
            self.notes = text
                .lines()
                .filter_map(|line| serde_json::from_str::<Note>(line).ok())
                .map(|n| (n.file.clone(), n))
                .collect();
        }
    }
    fn store<T: serde::Serialize>(&self, name: &str, value: &T) -> bool {
        self.home.as_os_str().is_empty() || library::store(&self.home.join(name), value).is_ok()
    }
    /// The name given by hand, if there is one.
    pub fn title(&self, id: &str) -> Option<&str> {
        self.titles.get(id).map(String::as_str)
    }
    pub fn game(&self, id: &str, path: &Path) -> &str {
        if let Some(name) = self.games.get(id) {
            return name;
        }
        let noted = path
            .file_name()
            .and_then(|n| self.notes.get(n.to_str()?))
            .map_or("", |n| n.game.as_str());
        if noted.is_empty() {
            self.studies.get(id).map_or("", |s| s.game.as_str())
        } else {
            noted
        }
    }
    pub fn known(&self, id: &str) -> bool {
        self.studies.contains_key(id)
    }
    /// What the search box looks through besides titles.
    pub fn mentions(&self, id: &str, path: &Path, needle: &str) -> bool {
        self.game(id, path).to_lowercase().contains(needle)
            || self.studies.get(id).is_some_and(|s| {
                s.title.to_lowercase().contains(needle)
                    || s.evidence
                        .iter()
                        .any(|(_, label)| label.to_lowercase().contains(needle))
            })
    }
    /// A title to offer. Never for a clip that was named by hand.
    pub fn suggestion(&self, id: &str) -> Option<&str> {
        let study = self.studies.get(id)?;
        (!study.dismissed && !study.title.is_empty() && !self.titles.contains_key(id))
            .then_some(study.title.as_str())
    }
    /// Seconds bookmarked by hand while the clip was captured.
    pub fn bookmarks(&self, path: &Path) -> Vec<f64> {
        path.file_name()
            .and_then(|n| self.notes.get(n.to_str()?))
            .map_or(vec![], |n| n.marks.clone())
    }
    /// The one moment to show: a bookmark, else what was seen, else heard.
    pub fn best(&self, id: &str, path: &Path) -> Option<f64> {
        if let Some(&at) = self.bookmarks(path).last() {
            return Some(at);
        }
        let study = self.studies.get(id)?;
        let loud = study
            .moments
            .iter()
            .max_by(|a, b| a.score.total_cmp(&b.score));
        study
            .evidence
            .last()
            .map(|(at, _)| *at)
            .or(loud.map(|m| f64::from(m.at)))
    }
    /// Places worth jumping to: bookmarks, evidence, then loud parts.
    pub fn signs(&self, id: &str, path: &Path) -> Vec<player::Sign> {
        let mut signs: Vec<player::Sign> = vec![];
        let note = path.file_name().and_then(|n| self.notes.get(n.to_str()?));
        for &at in note.iter().flat_map(|n| &n.marks) {
            signs.push(player::Sign::new(at, "Bookmark", true));
        }
        if let Some(study) = self.studies.get(id) {
            for (at, label) in &study.evidence {
                signs.push(player::Sign::new(*at, label, true));
            }
            for m in &study.moments {
                let at = f64::from(m.at);
                if signs.iter().all(|s| (s.at - at).abs() > 3.) {
                    signs.push(player::Sign::new(at, &m.reason, false));
                }
            }
        }
        signs.sort_by(|a, b| a.at.total_cmp(&b.at));
        signs
    }
    /// Give a clip a name. An empty one returns to the usual title.
    pub fn rename(&mut self, id: &str, title: &str) -> bool {
        let title: String = title.split_whitespace().collect::<Vec<_>>().join(" ");
        let old = if title.is_empty() {
            self.titles.remove(id)
        } else {
            self.titles.insert(id.into(), title)
        };
        let saved = self.store("titles.json", &self.titles);
        if !saved {
            match old {
                Some(old) => self.titles.insert(id.into(), old),
                None => self.titles.remove(id),
            };
        }
        saved
    }
    /// Say which game a clip shows. This wins over what Vesper noticed.
    pub fn set_game(&mut self, id: &str, name: &str) -> bool {
        let name: String = name.split_whitespace().collect::<Vec<_>>().join(" ");
        self.games.insert(id.into(), name);
        self.store("clip-games.json", &self.games)
    }
    pub fn accept(&mut self, id: &str) -> bool {
        let Some(title) = self.suggestion(id).map(str::to_owned) else {
            return false;
        };
        self.rename(id, &title)
    }
    pub fn dismiss(&mut self, id: &str) {
        if let Some(study) = self.studies.get_mut(id) {
            study.dismissed = true;
        }
        self.store("studies.json", &self.studies);
    }
    pub fn set_smart(&mut self, on: bool) -> bool {
        self.smart = on;
        if !on {
            self.pause();
            self.waiting.clear();
        }
        self.store("smart-titles.json", &on)
    }
    fn pause(&mut self) {
        // A stopped clip has no result, so it is found again later.
        if let Some((_, _, stop)) = &self.running {
            stop.store(true, Ordering::Relaxed);
        }
    }
    /// Study new clips one at a time while nothing else needs this PC.
    pub fn tick<'a>(
        &mut self,
        ctx: &Context,
        capturing: bool,
        clips: impl Iterator<Item = (&'a str, &'a Path)>,
    ) {
        if !self.smart && self.running.is_none() {
            return;
        }
        // Listing is cheap, but not worth doing for every frame.
        if self.smart
            && self
                .listed
                .is_none_or(|t| t.elapsed() > Duration::from_secs(1))
        {
            self.list(clips);
        }
        if self.waiting.is_empty() && self.running.is_none() {
            return;
        }
        let busy = capturing || self.game_open().is_some();
        if busy {
            // Look again even when nothing else redraws the window.
            draw_after(ctx, GAMES);
            self.quiet = None;
        } else {
            self.quiet.get_or_insert_with(Instant::now);
        }
        if let Some((id, rx, stop)) = &self.running {
            match rx.try_recv() {
                Ok((id, found)) => {
                    let stopped = stop.load(Ordering::Relaxed);
                    self.running = None;
                    if let Some(mut found) = found {
                        found.dismissed = self.studies.get(&id).is_some_and(|s| s.dismissed);
                        if self.studies.len() >= MOST_STUDIES {
                            self.studies.clear();
                        }
                        self.studies.insert(id, found);
                        self.store("studies.json", &self.studies);
                    } else if !stopped {
                        self.skipped.insert(id);
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.skipped.insert(id.clone());
                    self.running = None;
                }
                Err(mpsc::TryRecvError::Empty) => {
                    if busy {
                        self.pause();
                    }
                    return;
                }
            }
        }
        if !self.smart {
            return;
        }
        let Some(since) = self.quiet else {
            return;
        };
        if self.waiting.is_empty() {
            return;
        }
        if since.elapsed() < QUIET {
            draw_after(ctx, QUIET - since.elapsed());
            return;
        }
        let (id, path) = self.waiting.pop_front().unwrap();
        self.listed = None;
        let game = self.game(&id, &path).to_owned();
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        self.running = Some((id.clone(), rx, stop.clone()));
        let ctx = ctx.clone();
        self.worker.run(move || {
            let found = study(&path, &game, &stop);
            let _ = tx.send((id, found));
            ctx.request_repaint();
        });
    }
    /// The game that is open, minimised ones included.
    pub fn game_open(&mut self) -> Option<String> {
        if cfg!(test) {
            return None;
        }
        if let Some((at, open)) = &self.gaming
            && at.elapsed() < GAMES
        {
            return open.clone();
        }
        let found = self.known.best(recorder::windows(true), None);
        let open = found.map(|f| f.title().to_owned());
        self.gaming = Some((Instant::now(), open.clone()));
        open
    }
    /// The same clip after its file was changed. What the user gave it stays.
    pub fn moved(&mut self, was: &str, now: &str) {
        if let Some(title) = self.titles.remove(was) {
            self.titles.insert(now.into(), title);
            self.store("titles.json", &self.titles);
        }
        if let Some(game) = self.games.remove(was) {
            self.games.insert(now.into(), game);
            self.store("clip-games.json", &self.games);
        }
    }
    fn list<'a>(&mut self, clips: impl Iterator<Item = (&'a str, &'a Path)>) {
        self.listed = Some(Instant::now());
        let running = self.running.as_ref().map(|r| r.0.as_str());
        self.waiting = clips
            .filter(|(id, path)| {
                running != Some(*id)
                    && path
                        .file_name()
                        .is_some_and(|n| recorded(&n.to_string_lossy()))
                    && !self.skipped.contains(*id)
                    && self.studies.get(*id).is_none_or(|s| s.version < VERSION)
            })
            .map(|(id, path)| (id.to_owned(), path.to_owned()))
            .collect();
    }
    /// A short line about the analysis, or nothing when it is off or done.
    pub fn status(&self) -> String {
        let waiting = self.waiting.len();
        if !self.smart {
            String::new()
        } else if self.running.is_some() {
            format!("Reading clips · {} left", waiting + 1)
        } else if waiting == 0 {
            "Every clip checked".into()
        } else if self.quiet.is_none() {
            format!("{waiting} clips waiting · Paused while gaming")
        } else {
            format!("{waiting} clips waiting · Starts when the PC is quiet")
        }
    }
    /// Details of one clip, for tests and review images. Never stored.
    pub fn with(id: &str, study: Study) -> Self {
        let mut details = Self::default();
        details.studies.insert(id.into(), study);
        details
    }
    /// Give a clip a game without storing it.
    #[cfg(test)]
    pub fn pretend(&mut self, id: &str, game: &str) {
        let study = Study {
            game: game.into(),
            ..Study::default()
        };
        self.studies.insert(id.into(), study);
    }
}
impl Drop for Details {
    fn drop(&mut self) {
        self.pause();
    }
}

fn wide(text: &std::ffi::OsStr) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    text.encode_wide().chain([0]).collect()
}
/// Put the file itself on the clipboard, ready to paste into a chat.
pub fn copy_file(path: &Path) -> bool {
    copy_files(&[path])
}
/// Put files on the clipboard, as Explorer does.
pub fn copy_files(paths: &[&Path]) -> bool {
    use windows_sys::Win32::{
        Foundation::GlobalFree,
        System::{DataExchange::*, Memory::*},
        UI::Shell::DROPFILES,
    };
    const CF_HDROP: u32 = 15;
    let mut names: Vec<u16> = paths.iter().flat_map(|p| wide(p.as_os_str())).collect();
    names.push(0);
    let head = size_of::<DROPFILES>();
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, head + names.len() * 2);
        if memory.is_null() {
            return false;
        }
        let data = GlobalLock(memory).cast::<u8>();
        if data.is_null() {
            GlobalFree(memory);
            return false;
        }
        let mut drop: DROPFILES = std::mem::zeroed();
        drop.pFiles = head as u32;
        drop.fWide = 1;
        data.cast::<DROPFILES>().write_unaligned(drop);
        std::ptr::copy_nonoverlapping(names.as_ptr().cast(), data.add(head), names.len() * 2);
        GlobalUnlock(memory);
        // Another program may hold the clipboard for a moment.
        let open = (0..10).any(|_| {
            OpenClipboard(std::ptr::null_mut()) != 0 || {
                std::thread::sleep(Duration::from_millis(10));
                false
            }
        });
        if !open {
            GlobalFree(memory);
            return false;
        }
        EmptyClipboard();
        // Windows owns the memory once this succeeds.
        let done = !SetClipboardData(CF_HDROP, memory).is_null();
        CloseClipboard();
        if !done {
            GlobalFree(memory);
        }
        done
    }
}
pub fn show_in_folder(path: &Path) -> bool {
    Command::new("explorer.exe")
        .raw_arg(format!("/select,\"{}\"", path.display()))
        .spawn()
        .is_ok()
}
/// Move a clip to the Recycle Bin. Windows asks first if it cannot be undone.
pub fn recycle(path: &Path) -> bool {
    use windows_sys::Win32::UI::Shell::*;
    let mut from = wide(path.as_os_str());
    from.push(0);
    unsafe {
        let mut job: SHFILEOPSTRUCTW = std::mem::zeroed();
        job.wFunc = FO_DELETE;
        job.pFrom = from.as_ptr();
        job.fFlags = (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING | FOF_SILENT) as u16;
        SHFileOperationW(&mut job) == 0 && job.fAnyOperationsAborted == 0 && !path.exists()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn found() -> Study {
        Study {
            version: VERSION,
            game: "Rocket League".into(),
            title: "Hat trick".into(),
            evidence: vec![(12., "Goal".into())],
            moments: vec![
                moments::Moment {
                    at: 13.,
                    score: 3.,
                    reason: "Loud game".into(),
                },
                moments::Moment {
                    at: 40.,
                    score: 3.,
                    reason: "Loud voice".into(),
                },
            ],
            dismissed: false,
        }
    }
    #[test]
    fn a_name_given_by_hand_always_wins() {
        let mut d = Details::with("a", found());
        assert_eq!(d.suggestion("a"), Some("Hat trick"));
        assert!(d.rename("a", "  My   clip "));
        assert_eq!((d.title("a"), d.suggestion("a")), (Some("My clip"), None));
        assert!(!d.accept("a"));
        assert!(d.rename("a", " "));
        assert!(d.accept("a"));
        assert_eq!(d.title("a"), Some("Hat trick"));
        let mut d = Details::with("a", found());
        d.dismiss("a");
        assert_eq!((d.suggestion("a"), d.title("a")), (None, None));
    }
    #[test]
    fn notes_give_the_game_and_bookmarks() {
        let file = std::env::temp_dir().join(format!("vesper-notes-{}", std::process::id()));
        std::fs::write(
            &file,
            "{\"file\":\"Vesper-1-2.mp4\",\"at\":5,\"game\":\"Siege\",\"marks\":[4.5]}\nbroken\n",
        )
        .unwrap();
        let mut d = Details::with("a", found());
        d.read_notes(&file);
        std::fs::remove_file(file).unwrap();
        let path = Path::new(r"C:\clips\Vesper-1-2.mp4");
        assert_eq!(d.game("a", path), "Siege");
        assert_eq!(d.game("a", Path::new("other.mp4")), "Rocket League");
        assert!(d.set_game("a", "  Rust "));
        assert_eq!(d.game("a", path), "Rust");
        assert!(d.set_game("a", ""));
        assert_eq!(d.game("a", path), "");
        // The loud part beside the goal says nothing new.
        let signs: Vec<_> = d.signs("a", path).iter().map(|s| (s.at, s.own)).collect();
        assert_eq!(signs, [(4.5, true), (12., true), (40., false)]);
    }
    #[test]
    fn analysis_waits_for_a_quiet_pc() {
        let ctx = Context::default();
        let mut d = Details::default();
        let clips = || {
            [
                ("a", Path::new("Vesper-1-2.mp4")),
                ("b", Path::new("holiday.mp4")),
            ]
            .into_iter()
        };
        d.tick(&ctx, false, clips());
        assert!(d.status().is_empty() && d.waiting.is_empty());
        d.smart = true;
        d.tick(&ctx, true, clips());
        assert!(d.status().contains("Paused while gaming"));
        assert!(d.running.is_none() && d.waiting.len() == 1);
        d.tick(&ctx, false, clips());
        assert!(d.running.is_none() && d.waiting.len() == 1);
        assert!(recorded("Replay 2026-12-04 17-14-16.mp4"));
        assert!(!recorded("Replay of us.mp4") && !recorded("Share-12.mp4"));
    }
    #[test]
    #[ignore = "Uses the desktop clipboard and Recycle Bin"]
    fn desktop_file_actions() {
        let file = std::env::temp_dir().join(format!("vesper bin é {}.txt", std::process::id()));
        std::fs::write(&file, b"test").unwrap();
        assert!(copy_file(&file));
        assert!(recycle(&file) && !file.exists());
        assert!(!recycle(&file));
    }
}
