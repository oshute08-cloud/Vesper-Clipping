//! Tells the window when a session has something new to show, so it does not
//! have to draw again just to find out.
use super::*;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, WAIT_OBJECT_0},
    System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
};

/// The session writes sound levels only while this file is there.
pub const WANTED: &str = "meters";

#[derive(Default)]
struct Shared {
    news: AtomicBool,
    meters: AtomicBool,
    over: AtomicBool,
}
pub struct Watch {
    folder: PathBuf,
    shared: Arc<Shared>,
}
/// Sound levels as the session writes them, from 0 to 100. Below zero is no
/// level but a state.
pub fn levels(folder: &Path) -> Vec<i16> {
    let text = std::fs::read_to_string(folder.join("levels")).unwrap_or_default();
    (text.split_whitespace())
        .map(|v| v.parse().unwrap_or(-1).clamp(-3, 100))
        .collect()
}
/// A quiet microphone changes by one all the time. That is not worth drawing.
pub fn moved(old: i16, new: i16) -> bool {
    (old - new).abs() > 1 || (old < 0) != (new < 0) || old < 0 && old != new
}
impl Watch {
    /// `worker` is the session's process. Its end is news too.
    pub fn new(ctx: &Context, folder: PathBuf, worker: u32) -> Self {
        let shared = Arc::<Shared>::default();
        let own = Self {
            folder: folder.clone(),
            shared: shared.clone(),
        };
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let process = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, worker) };
            let mut wanted = false;
            let log = || {
                let size = std::fs::metadata(folder.join("events")).map_or(0, |m| m.len());
                (size, folder.join("stop").exists())
            };
            let (mut last, mut heard) = (log(), vec![]);
            while !shared.over.load(Ordering::Relaxed) {
                let meters = shared.meters.load(Ordering::Relaxed);
                if meters != wanted {
                    wanted = meters;
                    let mark = folder.join(WANTED);
                    let _ = match meters {
                        true => std::fs::write(mark, []),
                        false => std::fs::remove_file(mark),
                    };
                }
                let ended = !process.is_null()
                    && unsafe { WaitForSingleObject(process, 200) } == WAIT_OBJECT_0;
                if process.is_null() {
                    std::thread::sleep(Duration::from_millis(200));
                }
                let now = log();
                let loud = if meters { levels(&folder) } else { vec![] };
                let other = loud.len() != heard.len()
                    || loud.iter().zip(&heard).any(|(a, b)| moved(*a, *b));
                if other {
                    heard = loud;
                }
                if now != last || other && meters || ended {
                    last = now;
                    shared.news.store(true, Ordering::Relaxed);
                    ctx.request_repaint();
                }
                if ended {
                    break;
                }
            }
            let _ = std::fs::remove_file(folder.join(WANTED));
            if !process.is_null() {
                unsafe { CloseHandle(process) };
            }
        });
        own
    }
    pub fn of(&self, folder: &Path) -> bool {
        self.folder == folder
    }
    /// Whether anything changed since the last time. `meters` asks for sound
    /// levels from now on.
    pub fn any(&self, meters: bool) -> bool {
        self.shared.meters.store(meters, Ordering::Relaxed);
        self.shared.news.swap(false, Ordering::Relaxed)
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        self.shared.over.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_changes_are_news() {
        let folder = std::env::temp_dir().join(format!("vesper-news-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("levels"), "0 0").unwrap();
        let watch = Watch::new(&Context::default(), folder.clone(), std::process::id());
        let heard = |meters: bool| {
            let start = Instant::now();
            while start.elapsed() < Duration::from_millis(900) {
                if watch.any(meters) {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            false
        };
        assert!(!heard(false));
        std::fs::write(folder.join("levels"), "1 0").unwrap();
        assert!(!heard(false), "nobody looks at the levels");
        assert!(heard(true) && folder.join(WANTED).is_file());
        assert!(!heard(true));
        std::fs::write(folder.join("levels"), "2 1").unwrap();
        assert!(!heard(true), "that is only noise");
        std::fs::write(folder.join("levels"), "9 1").unwrap();
        assert!(heard(true));
        std::fs::write(folder.join("levels"), "9 -3").unwrap();
        assert!(heard(true));
        std::fs::write(folder.join("events"), "armed\n").unwrap();
        assert!(heard(false));
        drop(watch);
        std::thread::sleep(Duration::from_millis(500));
        assert!(!folder.join(WANTED).exists());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
