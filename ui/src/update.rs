//! Looks for a newer Vesper on GitHub, only when someone presses the button.
//! Nothing about this PC is sent. A download is only used when it is exactly
//! the file that GitHub lists.
use std::{
    fs, io,
    io::Write,
    path::{Path, PathBuf},
    ptr::null,
    sync::{Arc, Mutex},
};
use windows_sys::{
    Win32::{Foundation::GetLastError, Networking::WinHttp::*, Security::Cryptography::*},
    core::w,
};

const FEED: &str = "https://api.github.com/repos/oshute08-cloud/Vesper-Clipping/releases/latest";
const SETUP: &str = "VesperSetup.exe";
/// Larger than any setup so far, so a wrong file cannot fill the drive.
const MOST: u64 = 600 << 20;

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    url: String,
    size: u64,
    /// SHA-256 in lower case.
    sum: String,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub enum State {
    #[default]
    Idle,
    Checking,
    /// This is the newest.
    Newest,
    Found(Release),
    /// The part that is here, up to one.
    Loading(f32),
    Ready(PathBuf),
    Failed(String),
}
#[derive(Clone, Default)]
pub struct Updates(Arc<Mutex<State>>);

fn bad(why: &str) -> io::Error {
    io::Error::other(why)
}
/// Where to ask. Checks can use a server on this PC, and nothing else.
fn feed() -> String {
    std::env::var("VESPER_UPDATE_FEED")
        .ok()
        .filter(|u| u.starts_with("http://127.0.0.1:"))
        .unwrap_or(FEED.into())
}
fn numbers(version: &str) -> Option<[u32; 3]> {
    let mut parts = version.trim().trim_start_matches(['v', 'V']).split('.');
    let mut next = || parts.next()?.parse().ok();
    let found = [next()?, next()?, next()?];
    parts.next().is_none().then_some(found)
}
/// The setup of a release, when it is newer than `now`.
fn newer(text: &[u8], now: &str) -> io::Result<Option<Release>> {
    let odd = || bad("GitHub's answer makes no sense.");
    let about: serde_json::Value = serde_json::from_slice(text).map_err(|_| odd())?;
    let version = about["tag_name"].as_str().ok_or_else(odd)?;
    let (there, here) = (numbers(version).ok_or_else(odd)?, numbers(now));
    if Some(there) <= here {
        return Ok(None);
    }
    let files = about["assets"].as_array().ok_or_else(odd)?;
    let file = files.iter().find(|f| f["name"] == SETUP);
    let file = file.ok_or(bad("The new version has no setup file yet."))?;
    let sum = file["digest"]
        .as_str()
        .and_then(|d| d.strip_prefix("sha256:"));
    let release = Release {
        version: version.trim_start_matches(['v', 'V']).into(),
        url: file["browser_download_url"]
            .as_str()
            .ok_or_else(odd)?
            .into(),
        size: file["size"]
            .as_u64()
            .filter(|s| *s <= MOST)
            .ok_or_else(odd)?,
        sum: sum
            .filter(|s| s.len() == 64)
            .ok_or_else(odd)?
            .to_lowercase(),
    };
    Ok(Some(release))
}

struct Web(*mut core::ffi::c_void);
impl Drop for Web {
    fn drop(&mut self) {
        unsafe { WinHttpCloseHandle(self.0) };
    }
}
/// Read an address in blocks. Follows redirects, but never to plain HTTP.
fn fetch(url: &str, mut to: impl FnMut(&[u8]) -> io::Result<()>) -> io::Result<()> {
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (secure, rest) = match url.split_once("://") {
        Some(("https", rest)) => (true, rest),
        Some(("http", rest)) if rest.starts_with("127.0.0.1:") => (false, rest),
        _ => return Err(bad("Only secure addresses are used.")),
    };
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let usual = if secure { 443 } else { 80 };
    let (host, port) = match host.split_once(':') {
        Some((host, port)) => (host, port.parse().map_err(|_| bad("Unknown address"))?),
        None => (host, usual),
    };
    let away = || match unsafe { GetLastError() } {
        ERROR_WINHTTP_NAME_NOT_RESOLVED | ERROR_WINHTTP_CANNOT_CONNECT => {
            bad("GitHub cannot be reached. Check your connection.")
        }
        _ => bad("The connection to GitHub broke off. Try again."),
    };
    let open = |handle: *mut core::ffi::c_void| {
        if handle.is_null() {
            Err(away())
        } else {
            Ok(Web(handle))
        }
    };
    unsafe {
        let way = WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY;
        let session = open(WinHttpOpen(w!("Vesper"), way, null(), null(), 0))?;
        WinHttpSetTimeouts(session.0, 8000, 8000, 15000, 20000);
        let line = open(WinHttpConnect(session.0, wide(host).as_ptr(), port, 0))?;
        let flags = if secure { WINHTTP_FLAG_SECURE } else { 0 };
        let path = wide(if path.is_empty() { "/" } else { path });
        let ask = open(WinHttpOpenRequest(
            line.0,
            w!("GET"),
            path.as_ptr(),
            null(),
            null(),
            null(),
            flags,
        ))?;
        if WinHttpSendRequest(ask.0, null(), 0, null(), 0, 0, 0) == 0
            || WinHttpReceiveResponse(ask.0, std::ptr::null_mut()) == 0
        {
            return Err(away());
        }
        let (mut code, mut size) = (0_u32, 4_u32);
        let what = WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER;
        let none = std::ptr::null_mut();
        let data = (&raw mut code).cast();
        WinHttpQueryHeaders(ask.0, what, null(), data, &mut size, none);
        match code {
            200 => {}
            // A repository that is not public looks like none at all.
            404 => return Err(bad("There is no public release yet.")),
            403 | 429 => return Err(bad("GitHub is busy. Try again in an hour.")),
            _ => return Err(bad("GitHub did not answer as expected.")),
        }
        let mut block = vec![0_u8; 1 << 17];
        loop {
            let mut n = 0;
            let room = block.len() as u32;
            if WinHttpReadData(ask.0, block.as_mut_ptr().cast(), room, &mut n) == 0 {
                return Err(away());
            }
            if n == 0 {
                return Ok(());
            }
            to(&block[..n as usize])?;
        }
    }
}
/// SHA-256 of what is given to it.
struct Sum(BCRYPT_HASH_HANDLE);
impl Sum {
    fn new() -> io::Result<Self> {
        let mut handle = std::ptr::null_mut();
        let none = std::ptr::null_mut();
        let made = unsafe {
            BCryptCreateHash(BCRYPT_SHA256_ALG_HANDLE, &mut handle, none, 0, null(), 0, 0)
        };
        if made == 0 {
            Ok(Self(handle))
        } else {
            Err(bad("No SHA-256"))
        }
    }
    fn add(&mut self, data: &[u8]) {
        unsafe { BCryptHashData(self.0, data.as_ptr(), data.len() as u32, 0) };
    }
    fn text(self) -> String {
        let mut out = [0_u8; 32];
        unsafe { BCryptFinishHash(self.0, out.as_mut_ptr(), 32, 0) };
        out.iter().map(|b| format!("{b:02x}")).collect()
    }
}
impl Drop for Sum {
    fn drop(&mut self) {
        unsafe { BCryptDestroyHash(self.0) };
    }
}
fn look(feed: &str, now: &str) -> io::Result<Option<Release>> {
    let mut text = vec![];
    fetch(feed, |block| {
        text.extend_from_slice(block);
        if text.len() > 4 << 20 {
            return Err(bad("GitHub's answer makes no sense."));
        }
        Ok(())
    })?;
    newer(&text, now)
}
fn load(release: &Release, folder: &Path, told: impl Fn(f32)) -> io::Result<PathBuf> {
    fs::create_dir_all(folder)?;
    let (part, whole) = (folder.join("setup.part"), folder.join(SETUP));
    let mut file = fs::File::create(&part)?;
    let (mut sum, mut done) = (Sum::new()?, 0);
    fetch(&release.url, |block| {
        done += block.len() as u64;
        if done > release.size {
            return Err(bad("The download is not the file that GitHub lists."));
        }
        sum.add(block);
        told(done as f32 / release.size.max(1) as f32);
        file.write_all(block)
    })?;
    file.sync_all()?;
    drop(file);
    if done != release.size || sum.text() != release.sum {
        let _ = fs::remove_file(&part);
        return Err(bad("The download is not the file that GitHub lists."));
    }
    fs::rename(part, &whole)?;
    Ok(whole)
}

impl Updates {
    pub fn state(&self) -> State {
        self.0.lock().unwrap().clone()
    }
    fn set(&self, state: State) {
        *self.0.lock().unwrap() = state;
    }
    fn run(
        &self,
        wake: impl Fn() + Send + 'static,
        work: impl FnOnce(&Self) -> io::Result<State> + Send + 'static,
    ) {
        let own = self.clone();
        std::thread::spawn(move || {
            let result = work(&own);
            own.set(result.unwrap_or_else(|e| State::Failed(e.to_string())));
            wake();
        });
    }
    pub fn check(&self, wake: impl Fn() + Send + 'static) {
        self.set(State::Checking);
        self.run(wake, |_| {
            let found = look(&feed(), env!("CARGO_PKG_VERSION"))?;
            Ok(found.map_or(State::Newest, State::Found))
        });
    }
    pub fn load(&self, release: Release, wake: impl Fn() + Send + Clone + 'static) {
        self.set(State::Loading(0.));
        let paint = wake.clone();
        self.run(wake, move |own| {
            let folder = std::env::temp_dir().join("vesper-update");
            let file = load(&release, &folder, |part| {
                own.set(State::Loading(part));
                paint();
            })?;
            Ok(State::Ready(file))
        });
    }
    /// Start the setup. It closes this program and opens the new one.
    pub fn apply(&self, setup: &Path) -> io::Result<()> {
        let own = std::env::current_exe()?;
        let folder = own.parent().ok_or(bad("No folder"))?;
        std::process::Command::new(setup)
            .arg("--update")
            .arg(folder)
            .current_dir(std::env::temp_dir())
            .spawn()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    #[test]
    fn versions_compare_as_numbers() {
        assert_eq!(numbers("v1.10.2"), Some([1, 10, 2]));
        for odd in ["1.2", "1.2.3.4", "one.2.3", ""] {
            assert_eq!(numbers(odd), None, "{odd}");
        }
        assert!(numbers("0.10.0") > numbers("0.9.9"));
    }
    /// Answers with these bodies, one connection each.
    fn server(answers: Vec<(u16, Vec<u8>)>) -> String {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://127.0.0.1:{}", server.local_addr().unwrap().port());
        std::thread::spawn(move || {
            for (code, body) in answers {
                let (mut line, _) = server.accept().unwrap();
                let mut seen = vec![];
                while !seen.ends_with(b"\r\n\r\n") {
                    let mut byte = [0];
                    line.read_exact(&mut byte).unwrap();
                    seen.push(byte[0]);
                }
                let head = format!(
                    "HTTP/1.1 {code} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                line.write_all(head.as_bytes()).unwrap();
                line.write_all(&body).unwrap();
            }
        });
        at
    }
    fn answer(version: &str, sum: &str, size: usize) -> Vec<u8> {
        let file = serde_json::json!({
            "name": SETUP, "size": size, "digest": format!("sha256:{sum}"),
            "browser_download_url": "https://github.com/a/b/releases/download/v1/VesperSetup.exe",
        });
        let about = serde_json::json!({"tag_name": version, "assets": [{"name": "x.zip"}, file]});
        serde_json::to_vec(&about).unwrap()
    }
    #[test]
    fn a_newer_release_is_found_loaded_and_checked() {
        let data: Vec<u8> = (0..700_000_u32).map(|i| (i % 251) as u8).collect();
        let mut sum = Sum::new().unwrap();
        sum.add(&data);
        let sum = sum.text();
        // The known sum of nothing, so this is really SHA-256.
        assert!(Sum::new().unwrap().text().starts_with("e3b0c44298fc1c14"));
        let at = server(vec![
            (200, answer("v0.9.1", &sum, data.len())),
            (200, answer("v0.9.0", &sum, data.len())),
            (404, vec![]),
            (200, data.clone()),
            (200, data[1..].to_vec()),
        ]);
        let found = look(&at, "0.9.0").unwrap().unwrap();
        assert_eq!((found.version.as_str(), found.size), ("0.9.1", 700_000));
        assert_eq!(look(&at, "0.9.0").unwrap(), None);
        assert_eq!(
            look(&at, "0.9.0").unwrap_err().to_string(),
            "There is no public release yet."
        );
        let folder = std::env::temp_dir().join(format!("vesper-update-{}", std::process::id()));
        let here = Release { url: at, ..found };
        let file = load(&here, &folder, |_| {}).unwrap();
        assert_eq!(fs::read(&file).unwrap(), data);
        fs::remove_file(&file).unwrap();
        // One byte less is not that file, and nothing stays behind.
        assert!(load(&here, &folder, |_| {}).is_err());
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
        fs::remove_dir(folder).unwrap();
        for wrong in ["http://github.com/a", "ftp://x/y", "file:///c"] {
            assert!(fetch(wrong, |_| Ok(())).is_err());
        }
        assert!(newer(b"{}", "0.9.0").is_err());
    }
}
