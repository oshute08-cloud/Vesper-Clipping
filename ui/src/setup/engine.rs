//! Puts Vesper on a PC and takes it away again. `VesperSetup.exe` is Vesper
//! itself with everything else packed behind it, so it looks the same and
//! installs its own first part. Only for this Windows account, so nobody is
//! asked for administrator rights. Clips are never touched.
use crc32fast::Hasher;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Read, Seek, SeekFrom, Write},
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{Foundation::*, System::Registry::*},
    core::w,
};

const MARK: &[u8; 12] = b"VESPER-SETUP";
/// Where the packed files start, the length of their list and its checksum.
const FOOT: u64 = 8 + 4 + 4 + MARK.len() as u64;
const BLOCK: usize = 1 << 20;
/// What a package brings, and the logs that Vesper keeps beside itself.
const OURS: [&str; 9] = [
    "Vesper.exe",
    "lab",
    "target",
    ".tools",
    "Licences",
    "runs",
    "Install.cmd",
    "install.ps1",
    "package.json",
];
const ENTRY: *const u16 = w!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Vesper");
const RUN: *const u16 = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");

#[derive(Debug, Serialize, Deserialize)]
struct Item {
    path: String,
    size: u64,
    packed: u64,
    crc: u32,
}
/// The files behind this program, if there are any.
pub struct Package {
    file: PathBuf,
    start: u64,
    items: Vec<Item>,
}
fn bad(why: &str) -> io::Error {
    io::Error::other(why)
}
fn wide(text: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

/// Make a setup program from a finished package folder.
pub fn pack(folder: &Path, out: &Path) -> io::Result<()> {
    fn files(folder: &Path, found: &mut Vec<PathBuf>) -> io::Result<()> {
        for entry in fs::read_dir(folder)? {
            let path = entry?.path();
            if path.is_dir() {
                files(&path, found)?;
            } else {
                found.push(path);
            }
        }
        Ok(())
    }
    let mut all = vec![];
    files(folder, &mut all)?;
    all.sort();
    let mut made = fs::File::create(out)?;
    let start = io::copy(&mut fs::File::open(folder.join("Vesper.exe"))?, &mut made)?;
    let mut items = vec![];
    for path in all {
        let name = path.strip_prefix(folder).unwrap().to_string_lossy();
        // The program is the first part. The others install the zip.
        if ["Vesper.exe", "Install.cmd", "install.ps1"].contains(&&*name) {
            continue;
        }
        let data = fs::read(&path)?;
        let packed = miniz_oxide::deflate::compress_to_vec(&data, 8);
        made.write_all(&packed)?;
        items.push(Item {
            path: name.replace('\\', "/"),
            size: data.len() as u64,
            packed: packed.len() as u64,
            crc: crc32fast::hash(&data),
        });
    }
    let list = serde_json::to_vec(&items)?;
    made.write_all(&list)?;
    made.write_all(&start.to_le_bytes())?;
    made.write_all(&(list.len() as u32).to_le_bytes())?;
    made.write_all(&crc32fast::hash(&list).to_le_bytes())?;
    made.write_all(MARK)?;
    made.sync_all()
}

impl Package {
    pub fn own() -> Option<Self> {
        Self::open(&std::env::current_exe().ok()?).ok()
    }
    fn open(file: &Path) -> io::Result<Self> {
        let mut read = fs::File::open(file)?;
        let end = read.metadata()?.len();
        read.seek(SeekFrom::Start(end.saturating_sub(FOOT)))?;
        let mut foot = [0; FOOT as usize];
        read.read_exact(&mut foot)?;
        if &foot[16..] != MARK {
            return Err(bad("Nothing is packed here"));
        }
        let start = u64::from_le_bytes(foot[..8].try_into().unwrap());
        let length = u32::from_le_bytes(foot[8..12].try_into().unwrap());
        let sum = u32::from_le_bytes(foot[12..16].try_into().unwrap());
        let mut list = vec![0; length as usize];
        read.seek(SeekFrom::Start(end - FOOT - u64::from(length)))?;
        read.read_exact(&mut list)?;
        if crc32fast::hash(&list) != sum {
            return Err(bad("This setup file is damaged. Get it again."));
        }
        let items: Vec<Item> = serde_json::from_slice(&list)?;
        // Nothing may leave the chosen folder.
        let safe = |i: &Item| {
            !i.path.contains(['\\', ':']) && i.path.split('/').all(|p| !p.is_empty() && p != "..")
        };
        if !items.iter().all(safe) {
            return Err(bad("This setup file is damaged. Get it again."));
        }
        Ok(Self {
            file: file.into(),
            start,
            items,
        })
    }
    /// Bytes on the disk once it is installed.
    pub fn size(&self) -> u64 {
        self.start + self.items.iter().map(|i| i.size).sum::<u64>()
    }
    /// Unpack everything. `told` gets the part that is done, up to one.
    fn unpack(&self, to: &Path, told: &dyn Fn(f32)) -> io::Result<()> {
        let mut read = fs::File::open(&self.file)?;
        fs::create_dir_all(to)?;
        let mut first = fs::File::create(to.join("Vesper.exe"))?;
        io::copy(&mut (&mut read).take(self.start), &mut first)?;
        first.sync_all()?;
        let (all, mut done) = (self.size() as f32, self.start);
        for item in &self.items {
            let path = to.join(&item.path);
            fs::create_dir_all(path.parent().unwrap())?;
            let mut out = fs::File::create(&path)?;
            let mut packed = io::BufReader::with_capacity(BLOCK, (&mut read).take(item.packed));
            let written = inflate(&mut packed, item.crc, |block| {
                out.write_all(block)?;
                done += block.len() as u64;
                told(done as f32 / all);
                Ok(())
            })?;
            if written != item.size {
                return Err(bad("This setup file is damaged. Get it again."));
            }
        }
        Ok(())
    }
}
fn inflate(
    from: &mut impl io::BufRead,
    crc: u32,
    mut to: impl FnMut(&[u8]) -> io::Result<()>,
) -> io::Result<u64> {
    use miniz_oxide::{
        DataFormat, MZFlush, MZStatus,
        inflate::stream::{InflateState, inflate},
    };
    let mut state = InflateState::new_boxed(DataFormat::Raw);
    let (mut block, mut sum, mut written) = (vec![0; BLOCK], Hasher::new(), 0);
    loop {
        let data = from.fill_buf()?;
        let ended = data.is_empty();
        let step = inflate(&mut state, data, &mut block, MZFlush::None);
        let (used, made) = (step.bytes_consumed, step.bytes_written);
        from.consume(used);
        sum.update(&block[..made]);
        written += made as u64;
        to(&block[..made])?;
        match step.status {
            Ok(MZStatus::StreamEnd) => break,
            Ok(_) if !(ended && made == 0) => {}
            _ => return Err(bad("This setup file is damaged. Get it again.")),
        }
    }
    // Every packed byte belongs to this file.
    io::copy(from, &mut io::sink())?;
    if sum.finalize() != crc {
        return Err(bad("This setup file is damaged. Get it again."));
    }
    Ok(written)
}

/// The choices on the options page.
#[derive(Clone, Debug, PartialEq)]
pub struct Wish {
    pub folder: PathBuf,
    pub desktop: bool,
    pub menu: bool,
    pub starts: bool,
    pub open: bool,
    /// Tell Windows about it. Off for checks.
    pub known: bool,
}
impl Default for Wish {
    fn default() -> Self {
        Self {
            folder: installed().unwrap_or_else(usual),
            desktop: true,
            menu: true,
            starts: crate::advanced::startup::enabled(),
            open: true,
            known: true,
        }
    }
}
fn usual() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map_or("C:/".into(), PathBuf::from);
    base.join("Programs").join("Vesper")
}
impl Wish {
    /// The same choices as before, for an update of the Vesper in a folder.
    pub fn again(folder: PathBuf) -> Self {
        let there = |i: usize| links().get(i).is_some_and(|l| l.is_file());
        Self {
            desktop: there(0),
            menu: there(1),
            // A copy that was only unpacked stays unknown to Windows.
            known: installed().is_some_and(|i| i == folder),
            folder,
            ..Self::default()
        }
    }
}
/// Whether a folder can be used: empty, new, or an older Vesper.
pub fn fits(folder: &Path) -> Result<(), &'static str> {
    if !folder.is_absolute() {
        return Err("Choose a folder on this PC.");
    }
    if is_ours(folder) || !folder.exists() {
        return Ok(());
    }
    match fs::read_dir(folder).map(|mut d| d.next().is_none()) {
        Ok(true) => Ok(()),
        Ok(false) => Err("This folder holds other files. Choose an empty one."),
        Err(_) => Err("This folder cannot be opened."),
    }
}
/// A folder picked in Windows' dialog gets a folder of its own inside.
pub fn inside(folder: PathBuf) -> PathBuf {
    let own = folder
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("vesper"));
    if own || is_ours(&folder) {
        folder
    } else {
        folder.join("Vesper")
    }
}
fn is_ours(folder: &Path) -> bool {
    folder.join("package.json").is_file() && folder.join("Vesper.exe").is_file()
}
/// The version in a folder.
pub fn version(folder: &Path) -> Option<String> {
    let text = fs::read_to_string(folder.join("package.json")).ok()?;
    let about: serde_json::Value =
        serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    Some(about["version"].as_str()?.into())
}
/// Free bytes on the drive of a folder that may not exist yet.
pub fn free(folder: &Path) -> Option<u64> {
    let there = folder.ancestors().find(|p| p.is_dir())?;
    crate::work::free_space(there).ok()
}

fn read_entry(name: *const u16) -> Option<String> {
    let mut out = [0_u16; 1024];
    let mut size = size_of_val(&out) as u32;
    let kind = RRF_RT_REG_SZ;
    let data = out.as_mut_ptr().cast();
    let none = std::ptr::null_mut();
    let done = unsafe { RegGetValueW(HKEY_CURRENT_USER, ENTRY, name, kind, none, data, &mut size) };
    let text = String::from_utf16_lossy(&out[..(size as usize / 2).min(out.len())]);
    (done == 0).then(|| text.trim_end_matches('\0').to_owned())
}
/// Where Vesper is installed now.
pub fn installed() -> Option<PathBuf> {
    let folder = PathBuf::from(read_entry(w!("InstallLocation"))?);
    is_ours(&folder).then_some(folder)
}
fn write_text(key: *const u16, name: &str, text: &str) -> io::Result<()> {
    let (name, text) = (wide(name), wide(text));
    let size = (text.len() * 2) as u32;
    let data = text.as_ptr().cast();
    match unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key, name.as_ptr(), REG_SZ, data, size) } {
        0 => Ok(()),
        code => Err(io::Error::from_raw_os_error(code as i32)),
    }
}
fn write_number(name: &str, value: u32) {
    let name = wide(name);
    let data = (&raw const value).cast();
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, ENTRY, name.as_ptr(), REG_DWORD, data, 4) };
}

unsafe extern "C" {
    /// The desktop (0) or the Start menu's programs (1).
    fn vesper_place(which: i32, out: *mut u16, count: usize) -> i32;
    fn vesper_link(
        file: *const u16,
        target: *const u16,
        args: *const u16,
        folder: *const u16,
        about: *const u16,
    ) -> i32;
}
fn place(which: i32) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    let mut out = [0; 1024];
    let n = unsafe { vesper_place(which, out.as_mut_ptr(), out.len()) };
    (n > 0).then(|| std::ffi::OsString::from_wide(&out[..n as usize]).into())
}
/// Shortcuts of this and of older versions.
fn links() -> Vec<PathBuf> {
    let desktop = place(0).map(|p| p.join("Vesper.lnk"));
    let menu = place(1).map(|p| p.join("Vesper.lnk"));
    desktop.into_iter().chain(menu).collect()
}
fn link(file: &Path, folder: &Path, args: &str) -> io::Result<()> {
    let about = "Clips, Studio and streaming";
    let texts = [
        wide(file),
        wide(folder.join("Vesper.exe")),
        wide(args),
        wide(folder),
        wide(about),
    ];
    let [file, target, args, folder, about] = texts.each_ref().map(|t| t.as_ptr());
    match unsafe { vesper_link(file, target, args, folder, about) } {
        0 => Err(bad("Windows did not make a shortcut.")),
        _ => Ok(()),
    }
}
fn unlink() {
    for file in links() {
        let _ = fs::remove_file(file);
    }
    // The first installer had a folder with two of them.
    if let Some(folder) = place(1).map(|p| p.join("Vesper")) {
        for name in ["Vesper.lnk", "Vesper (safe mode).lnk"] {
            let _ = fs::remove_file(folder.join(name));
        }
        let _ = fs::remove_dir(folder);
    }
}

/// Programs that run from a folder.
pub fn running(folder: &Path) -> Vec<u32> {
    use windows_sys::Win32::System::{Diagnostics::ToolHelp::*, Threading::*};
    let start = folder.to_string_lossy().to_lowercase().replace('/', "\\") + "\\";
    let own = std::process::id();
    let mut found = vec![];
    unsafe {
        let list = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if list == INVALID_HANDLE_VALUE {
            return found;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(list, &mut entry);
        while more != 0 {
            let id = entry.th32ProcessID;
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
            if !handle.is_null() {
                let mut path = [0; 1024];
                let mut n = path.len() as u32;
                if QueryFullProcessImageNameW(handle, 0, path.as_mut_ptr(), &mut n) != 0 {
                    let path = String::from_utf16_lossy(&path[..n as usize]);
                    if id != own && path.to_lowercase().replace('/', "\\").starts_with(&start) {
                        found.push(id);
                    }
                }
                CloseHandle(handle);
            }
            more = Process32NextW(list, &mut entry);
        }
        CloseHandle(list);
    }
    found
}
/// Close what runs from a folder. The person was asked before.
fn close(folder: &Path) -> io::Result<()> {
    use windows_sys::Win32::System::Threading::*;
    let until = Instant::now() + Duration::from_secs(12);
    while Instant::now() < until {
        let left = running(folder);
        if left.is_empty() {
            // Windows lets go of the files a moment later.
            std::thread::sleep(Duration::from_millis(200));
            return Ok(());
        }
        for id in left {
            unsafe {
                let handle = OpenProcess(PROCESS_TERMINATE, 0, id);
                if !handle.is_null() {
                    TerminateProcess(handle, 0);
                    CloseHandle(handle);
                }
            }
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    Err(bad("Vesper is still open. Quit it, then try again."))
}
fn clear(folder: &Path) -> io::Result<()> {
    for name in OURS {
        let path = folder.join(name);
        // A virus scanner can hold a new file for a moment.
        for tries in 0.. {
            let done = if path.is_dir() {
                fs::remove_dir_all(&path)
            } else if path.exists() {
                fs::remove_file(&path)
            } else {
                Ok(())
            };
            match done {
                Err(_) if tries < 20 => std::thread::sleep(Duration::from_millis(150)),
                Err(error) => return Err(error),
                Ok(()) => break,
            }
        }
    }
    Ok(())
}

pub fn install(package: &Package, wish: &Wish, told: &dyn Fn(f32, &'static str)) -> io::Result<()> {
    let folder = &wish.folder;
    fits(folder).map_err(bad)?;
    let need = package.size() * 2 + (64 << 20);
    if free(folder).is_some_and(|free| free < need) {
        return Err(bad("There is not enough room on this drive."));
    }
    // A complete copy first, so a failure leaves the old version in place.
    let new = folder.with_extension("new");
    if is_ours(&new) || new.join("Vesper.exe").is_file() {
        clear(&new)?;
    }
    told(0., "Unpacking");
    let result = package.unpack(&new, &|part| told(part * 0.92, "Unpacking"));
    if result.is_err() {
        let _ = clear(&new);
        let _ = fs::remove_dir(&new);
    }
    result?;
    told(0.93, "Putting it in place");
    close(folder)?;
    clear(folder)?;
    fs::create_dir_all(folder)?;
    for entry in fs::read_dir(&new)? {
        let entry = entry?;
        fs::rename(entry.path(), folder.join(entry.file_name()))?;
    }
    fs::remove_dir(&new)?;
    if wish.known {
        told(0.97, "Telling Windows");
        unlink();
        let wanted = [wish.desktop, wish.menu];
        for (which, _) in wanted.into_iter().enumerate().filter(|(_, on)| *on) {
            if let Some(place) = place(which as i32) {
                link(&place.join("Vesper.lnk"), folder, "")?;
            }
        }
        let exe = folder.join("Vesper.exe").display().to_string();
        let version = version(folder).unwrap_or_default();
        for (name, text) in [
            ("DisplayName", "Vesper"),
            ("DisplayVersion", &version),
            ("DisplayIcon", &exe),
            ("Publisher", "Vesper"),
            ("InstallLocation", &folder.display().to_string()),
            ("UninstallString", &format!("\"{exe}\" --uninstall")),
        ] {
            write_text(ENTRY, name, text)?;
        }
        write_number("EstimatedSize", (package.size() / 1024) as u32);
        write_number("NoModify", 1);
        write_number("NoRepair", 1);
        if wish.starts {
            write_text(RUN, "Vesper", &format!("\"{exe}\" --tray"))?;
        } else {
            unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, w!("Vesper")) };
        }
    }
    told(1., "Ready");
    Ok(())
}
/// Take Vesper away. Clips stay, and settings unless they should go too.
pub fn uninstall(
    folder: &Path,
    settings: bool,
    known: bool,
    told: &dyn Fn(f32, &'static str),
) -> io::Result<()> {
    if !is_ours(folder) {
        return Err(bad("Vesper is not installed here."));
    }
    told(0.1, "Closing Vesper");
    close(folder)?;
    told(0.4, "Removing the program");
    clear(folder)?;
    // Only if nothing of anyone else is in it.
    let _ = fs::remove_dir(folder);
    if known {
        told(0.8, "Telling Windows");
        unlink();
        unsafe {
            RegDeleteTreeW(HKEY_CURRENT_USER, ENTRY);
            RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, w!("Vesper"));
        }
        if settings {
            fs::remove_dir_all(crate::library::settings())?;
        }
    }
    told(1., "Gone");
    Ok(())
}
/// A program cannot remove itself, so a copy in the temporary folder does it.
pub fn step_aside() -> io::Result<()> {
    let own = std::env::current_exe()?;
    let folder = own.parent().ok_or(bad("No folder"))?;
    let name = format!("vesper-uninstall-{}", std::process::id());
    let copy = std::env::temp_dir().join(name);
    fs::create_dir_all(&copy)?;
    let copy = copy.join("Vesper.exe");
    fs::copy(&own, &copy)?;
    std::process::Command::new(copy)
        .arg("--uninstall-from")
        .arg(folder)
        .current_dir(std::env::temp_dir())
        .spawn()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn wish(folder: PathBuf) -> Wish {
        Wish {
            folder,
            desktop: false,
            menu: false,
            starts: false,
            open: false,
            known: false,
        }
    }
    #[test]
    fn a_setup_installs_updates_and_leaves() {
        let root = std::env::temp_dir().join(format!("vesper-setup-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let folder = root.join("package");
        fs::create_dir_all(folder.join("target/release")).unwrap();
        // Bytes that do and do not get smaller.
        let mut seed = 88_172_645_463_325_252_u64;
        let noise: Vec<u8> = (0..3_000_000)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                seed as u8
            })
            .collect();
        for (name, data) in [
            ("Vesper.exe", &b"MZ the program"[..]),
            ("package.json", b"\xef\xbb\xbf{\"version\":\"1.2.3\"}"),
            ("Install.cmd", b"not needed"),
            ("target/release/wgc.exe", &noise),
            ("target/release/empty.txt", b""),
        ] {
            fs::write(folder.join(name), data).unwrap();
        }
        let setup = root.join("VesperSetup.exe");
        pack(&folder, &setup).unwrap();
        let package = Package::open(&setup).unwrap();
        assert_eq!(package.size(), 14 + 22 + 3_000_000);
        assert!(Package::open(&folder.join("Vesper.exe")).is_err());
        // A new folder with a space and an accent.
        let to = root.join("My Prögrams").join("Vesper");
        let parts = std::cell::RefCell::new(vec![]);
        let told = |part: f32, _: &'static str| parts.borrow_mut().push(part);
        install(&package, &wish(to.clone()), &told).unwrap();
        assert!(parts.borrow().windows(2).all(|w| w[0] <= w[1]) && parts.borrow().len() > 5);
        assert_eq!(fs::read(to.join("Vesper.exe")).unwrap(), b"MZ the program");
        assert_eq!(fs::read(to.join("target/release/wgc.exe")).unwrap(), noise);
        assert!(to.join("target/release/empty.txt").is_file());
        assert!(!to.join("Install.cmd").exists() && !to.with_extension("new").exists());
        assert_eq!(version(&to).as_deref(), Some("1.2.3"));
        // An update replaces what is ours and nothing else.
        fs::write(to.join("target/old.dll"), "old").unwrap();
        fs::write(to.join("mine.txt"), "mine").unwrap();
        install(&package, &wish(to.clone()), &told).unwrap();
        assert!(!to.join("target/old.dll").exists() && to.join("mine.txt").is_file());
        uninstall(&to, false, false, &told).unwrap();
        assert!(!to.join("Vesper.exe").exists() && to.join("mine.txt").is_file());
        // Never over someone else's files.
        assert!(fits(&to).is_err() && install(&package, &wish(to.clone()), &told).is_err());
        assert!(uninstall(&to, false, false, &told).is_err());
        assert_eq!(inside("D:/Apps".into()), PathBuf::from("D:/Apps/Vesper"));
        assert_eq!(inside("D:/vesper".into()), PathBuf::from("D:/vesper"));
        // A damaged file changes nothing.
        let mut broken = fs::read(&setup).unwrap();
        broken[200_000] ^= 1;
        fs::write(&setup, broken).unwrap();
        let other = root.join("Other");
        let package = Package::open(&setup).unwrap();
        assert!(install(&package, &wish(other.clone()), &told).is_err());
        assert!(!other.exists() && !other.with_extension("new").exists());
        fs::remove_dir_all(root).unwrap();
    }
}
