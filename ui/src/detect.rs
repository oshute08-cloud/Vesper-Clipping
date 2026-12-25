//! Find a running game without hooks, injection or reading its memory.
use super::*;
use std::path::PathBuf;
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow},
    System::Registry::*,
    UI::WindowsAndMessaging::{GetClassNameW, GetWindowRect},
};

/// Both settings are off by default so tests and reviews never scan the
/// desktop. The app loads them, and a new installation starts with both on.
#[derive(Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct Automation {
    /// Select a running game when none was picked by hand.
    pub detect: bool,
    /// Record the desktop while no game is in focus, or none is open.
    pub follow: bool,
}
impl Automation {
    fn file() -> PathBuf {
        library::settings().join("capture-automation.json")
    }
    pub fn load() -> Self {
        library::read(&Self::file()).unwrap_or(Self {
            detect: true,
            follow: true,
        })
    }
    pub fn store(self) -> bool {
        library::store(&Self::file(), &self).is_ok()
    }
}

// Folders that only hold games, for every common store.
const FOLDERS: [&str; 12] = [
    r"\steamapps\common\",
    r"\epic games\",
    r"\riot games\",
    r"\xboxgames\",
    r"\ea games\",
    r"\origin games\",
    r"\ubisoft game launcher\games\",
    r"\gog games\",
    r"\gog galaxy\games\",
    r"\rockstar games\",
    r"\roblox\versions\",
    r"\amazon games\library\",
];
// Window classes registered by game engines.
const ENGINES: [&str; 8] = [
    "UnityWndClass",
    "UnrealWindow",
    "LaunchUnrealUWindowsClient",
    "Valve001",
    "CryENGINE",
    "grcWindow",
    "TankWindowClass",
    "RiotWindowClass",
];
// These libraries are also used by ordinary apps, so they must fill the screen.
const TOOLKITS: [&str; 4] = ["SDL_app", "GLFW30", "LWJGL", "Engine"];
// Store clients, tools sold in game stores and apps Windows mistakes for games.
const APPS: [&str; 40] = [
    "steam.exe",
    "steamwebhelper.exe",
    "epicgameslauncher.exe",
    "epicwebhelper.exe",
    "riotclientux.exe",
    "riotclientservices.exe",
    "riot client.exe",
    "battle.net.exe",
    "agent.exe",
    "eadesktop.exe",
    "origin.exe",
    "upc.exe",
    "ubisoftconnect.exe",
    "galaxyclient.exe",
    "prismlauncher.exe",
    "discord.exe",
    "obs64.exe",
    "wallpaper32.exe",
    "wallpaper64.exe",
    "ui32.exe",
    "vrserver.exe",
    "vrmonitor.exe",
    "vrdashboard.exe",
    "blender.exe",
    "unity.exe",
    "unrealeditor.exe",
    "robloxstudiobeta.exe",
    "chrome.exe",
    "msedge.exe",
    "firefox.exe",
    "brave.exe",
    "opera.exe",
    "vivaldi.exe",
    "vlc.exe",
    "spotify.exe",
    "code.exe",
    "devenv.exe",
    "windowsterminal.exe",
    "applicationframehost.exe",
    "claude.exe",
];
const NOT_GAMES: [&str; 10] = [
    "riotclient",
    "launcher",
    "crash",
    "setup",
    "install",
    "redist",
    "anticheat",
    "easyanti",
    "updater",
    "helper",
];

fn excluded(path: &str) -> bool {
    let exe = path.rsplit('\\').next().unwrap_or_default();
    APPS.contains(&exe) || NOT_GAMES.iter().any(|part| exe.contains(part))
}

/// Higher is more certain. `path` is lowercase.
fn score(path: &str, class: &str, fullscreen: bool, listed: bool, picked: bool) -> Option<u32> {
    if excluded(path) {
        return None;
    }
    let base = if listed || FOLDERS.iter().any(|folder| path.contains(folder)) {
        100
    } else if ENGINES.contains(&class) {
        80
    } else if picked || (fullscreen && TOOLKITS.contains(&class)) {
        60
    } else {
        return None;
    };
    Some(base + if fullscreen { 10 } else { 0 })
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Windows keeps its own list of games this person has played, for Game Bar
/// and fullscreen handling. It covers games outside the usual store folders.
fn windows_games() -> Vec<String> {
    let mut games = vec![];
    unsafe {
        let mut root: HKEY = std::ptr::null_mut();
        let key = wide(r"System\GameConfigStore\Children");
        if RegOpenKeyExW(HKEY_CURRENT_USER, key.as_ptr(), 0, KEY_READ, &mut root) != 0 {
            return games;
        }
        let value = wide("MatchedExeFullPath");
        for index in 0..4096 {
            let mut name = [0u16; 256];
            let mut length = 256;
            if RegEnumKeyExW(
                root,
                index,
                name.as_mut_ptr(),
                &mut length,
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            ) != 0
            {
                break;
            }
            let mut path = [0u16; 1024];
            let mut bytes = std::mem::size_of_val(&path) as u32;
            if RegGetValueW(
                root,
                name.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                path.as_mut_ptr().cast(),
                &mut bytes,
            ) == 0
            {
                let end = path.iter().position(|c| *c == 0).unwrap_or(path.len());
                if end > 0 {
                    games.push(String::from_utf16_lossy(&path[..end]).to_lowercase());
                }
            }
        }
        RegCloseKey(root);
    }
    games
}

/// Whether the window fills its monitor, and its area in pixels.
fn extent(hwnd: HWND) -> (bool, i64) {
    unsafe {
        let mut r: RECT = std::mem::zeroed();
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        if GetWindowRect(hwnd, &mut r) == 0
            || GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info) == 0
        {
            return (false, 0);
        }
        let m = info.rcMonitor;
        (
            r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom,
            i64::from(r.right - r.left) * i64::from(r.bottom - r.top),
        )
    }
}

#[derive(Default)]
pub(super) struct Known {
    listed: Option<(Instant, Vec<String>)>,
    /// Programs the person has picked by hand, oldest first.
    picks: Option<Vec<String>>,
}
impl Known {
    fn file() -> PathBuf {
        library::settings().join("games.json")
    }
    fn picks(&mut self) -> &mut Vec<String> {
        self.picks
            .get_or_insert_with(|| library::read(&Self::file()).unwrap_or_default())
    }
    /// Returns false only when a new choice could not be saved.
    pub fn remember(&mut self, path: &str) -> bool {
        let path = path.to_lowercase();
        // Tests pick synthetic windows. Keep those out of real preferences.
        if cfg!(test) || excluded(&path) || self.picks().contains(&path) {
            return true;
        }
        let picks = self.picks();
        picks.push(path);
        if picks.len() > 64 {
            picks.remove(0);
        }
        library::store(&Self::file(), picks).is_ok()
    }
    /// The most likely game. `held` wins a tie, so two games never alternate.
    pub fn best(
        &mut self,
        windows: Vec<recorder::Found>,
        held: Option<usize>,
    ) -> Option<recorder::Found> {
        // A game played for the first time is added while Vesper is open.
        if self
            .listed
            .as_ref()
            .is_none_or(|(at, _)| at.elapsed() > Duration::from_secs(20))
        {
            self.listed = Some((Instant::now(), windows_games()));
        }
        self.picks();
        let listed = &self.listed.as_ref()?.1;
        let picks = self.picks.as_ref()?;
        windows
            .into_iter()
            .filter_map(|found| {
                let hwnd = found.handle() as HWND;
                let path = found.path.to_lowercase();
                let mut class = [0u16; 128];
                let length = unsafe { GetClassNameW(hwnd, class.as_mut_ptr(), 128) }.max(0);
                let class = String::from_utf16_lossy(&class[..length as usize]);
                let (fullscreen, area) = extent(hwnd);
                // Skip splash screens. A minimised window reports no real size.
                if !found.minimized() && area < 640 * 360 {
                    return None;
                }
                let value = score(
                    &path,
                    &class,
                    fullscreen,
                    listed.contains(&path),
                    picks.contains(&path),
                )?;
                Some(((value, held == Some(found.handle()), area), found))
            })
            .max_by_key(|(rank, _)| *rank)
            .map(|(_, found)| found)
    }
}

/// Games that need the lighter capture mode.
pub fn lighter(exe: &str) -> bool {
    exe.eq_ignore_ascii_case("RocketLeague.exe")
}

/// Runs beside a capture session and names each game that comes into focus.
/// The session goes on in the tray, so this cannot live in the window. Ends
/// with the process that started it.
pub fn watch(parent: u32, priority: Option<bool>) {
    use std::io::Write;
    use windows_sys::Win32::{
        Foundation::WAIT_TIMEOUT, System::Threading::*,
        UI::WindowsAndMessaging::GetForegroundWindow,
    };
    let parent = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, parent) };
    if parent.is_null() {
        return;
    }
    let mut known = Known::default();
    let mut renewed = Instant::now();
    let mut last = None;
    let mut seen = 0;
    while unsafe { WaitForSingleObject(parent, 400) } == WAIT_TIMEOUT {
        // Games picked in the app meanwhile count too.
        if renewed.elapsed() > Duration::from_secs(20) {
            known = Known::default();
            renewed = Instant::now();
            seen = 0;
        }
        let front = unsafe { GetForegroundWindow() } as usize;
        if front == seen {
            continue;
        }
        let Some(found) = recorder::inspect_window(front as HWND, false)
            .and_then(|found| known.best(vec![found], None))
        else {
            continue;
        };
        seen = front;
        let game = found.identity();
        if last == Some(game) {
            continue;
        }
        last = Some(game);
        let exe = found.exe();
        let line = format!(
            "GAME {} {} {} {} {}\n",
            game.0,
            game.1,
            game.2,
            u8::from(priority.unwrap_or_else(|| lighter(exe))),
            super::extras::game(exe)
        );
        let mut out = std::io::stdout();
        if out
            .write_all(line.as_bytes())
            .and_then(|()| out.flush())
            .is_err()
        {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn games_are_told_apart_from_launchers_and_apps() {
        let steam = r"d:\steamlibrary\steamapps\common\elden ring\game\eldenring.exe";
        assert_eq!(score(steam, "", false, false, false), Some(100));
        assert_eq!(score(steam, "", true, false, false), Some(110));
        // Listed by Windows, such as Minecraft inside a third-party launcher.
        let java = r"c:\users\me\appdata\roaming\prismlauncher\java\bin\javaw.exe";
        assert_eq!(score(java, "GLFW30", false, true, false), Some(100));
        assert_eq!(score(java, "GLFW30", false, false, false), None);
        assert_eq!(score(java, "GLFW30", true, false, false), Some(70));
        assert_eq!(
            score(r"c:\mine\thing.exe", "UnityWndClass", false, false, false),
            Some(80)
        );
        for app in [
            r"c:\program files (x86)\steam\steam.exe",
            r"d:\steamapps\common\wallpaper_engine\wallpaper64.exe",
            r"c:\riot games\riot client\riotclientservices.exe",
            r"c:\program files\epic games\launcher\epicgameslauncher.exe",
            r"d:\steamapps\common\game\unitycrashhandler64.exe",
            r"c:\program files\google\chrome\application\chrome.exe",
        ] {
            assert_eq!(score(app, "UnrealWindow", true, true, true), None, "{app}");
        }
    }

    #[test]
    fn picked_programs_are_found_again_below_certain_games() {
        let tool = r"c:\odd\oddgame.exe";
        assert_eq!(score(tool, "OddClass", true, false, false), None);
        let picked = score(tool, "OddClass", false, false, true).unwrap();
        assert!(picked < score(tool, "UnityWndClass", false, false, false).unwrap());
    }

    #[test]
    fn settings_from_an_older_session_stay_off_until_loaded() {
        let r: recorder::Recorder = serde_json::from_str("{}").unwrap();
        assert!(r.automation == Automation::default());
        assert!(!r.automation.detect && !r.automation.follow);
    }

    #[test]
    #[ignore = "Lists games found on this Windows desktop"]
    fn show_detected_game() {
        let start = Instant::now();
        let found = Known::default().best(recorder::windows(true), None);
        println!(
            "{} listed, {:?} in {:?}",
            windows_games().len(),
            found.map(|f| f.path),
            start.elapsed()
        );
    }
}
