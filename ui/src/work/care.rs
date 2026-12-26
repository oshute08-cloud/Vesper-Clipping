//! Looks after a Vesper installation: check, report, back up and restore.
//!
//! Everything stays on this PC. A report leaves out names, folders, window
//! titles and keys, and is a plain text file that can be read before it is
//! shared.
use super::*;
use std::{collections::BTreeMap, ffi::OsString, io::Write, time::SystemTime};
use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};

const LIMIT: usize = 4 << 20;
/// Only values that say how Vesper is set up. Never titles or folders.
const SAFE: [&str; 4] = [
    "capture-priority.json",
    "glass.json",
    "recording.json",
    "ui-scale.txt",
];

fn machine(key: &str, value: &str) -> Option<String> {
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<_>>();
    let mut out = [0u16; 256];
    let mut size = size_of_val(&out) as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            wide(key).as_ptr(),
            wide(value).as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            out.as_mut_ptr().cast(),
            &mut size,
        )
    };
    let text = String::from_utf16_lossy(&out[..(size as usize / 2).min(out.len())]);
    (result == 0).then(|| text.trim_end_matches('\0').to_owned())
}
fn windows_build() -> u32 {
    let key = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    let build = machine(key, "CurrentBuildNumber");
    build.and_then(|b| b.parse().ok()).unwrap_or(0)
}
/// Graphics cards and their drivers.
fn cards() -> Vec<String> {
    let base = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
    let card = |i| {
        let key = format!(r"{base}\{i:04}");
        let name = machine(&key, "DriverDesc")?;
        Some(format!(
            "{name}, driver {}",
            machine(&key, "DriverVersion")?
        ))
    };
    (0..32).filter_map(card).collect()
}

struct Point {
    name: String,
    good: bool,
    detail: String,
}
/// The most important problem comes first.
fn check(clips: &Path) -> Vec<Point> {
    let mut out = vec![];
    let mut add = |name: &str, good, detail| {
        out.push(Point {
            name: name.into(),
            good,
            detail,
        });
    };
    let names = ["wgc", "audio", "enhance", "light", "stream", "read_text"];
    let mut needed: Vec<_> = names.iter().map(|n| tool(&format!("{n}.exe"))).collect();
    needed.push(ffmpeg());
    needed.retain(|p| !p.is_file());
    let missing: Vec<_> = needed
        .iter()
        .filter_map(|p| p.file_name()?.to_str())
        .collect();
    let detail = match missing.is_empty() {
        true => "complete".into(),
        false => format!("Missing: {}", missing.join(", ")),
    };
    add("Program files", missing.is_empty(), detail);
    let build = windows_build();
    // Windows 11 can capture without the yellow border.
    add("Windows", build >= 19041, format!("build {build}"));
    // Capture turns it into ordinary colours, so neither is a problem.
    let hdr = if display::hdr() { "on" } else { "off" };
    add("HDR", true, hdr.into());
    for (name, codec, whose) in coder::codecs() {
        let args = format!(
            "-v error -f lavfi -i color=black:s=1920x1080:r=60 -frames:v 3 -c:v {} -f null -",
            codec.display()
        );
        let ready = run(&ffmpeg(), media::words(&args), 20, HIDDEN).is_ok();
        // Only H.264 is needed. The others are extras for exports.
        let detail = if ready {
            format!("ready, {whose}")
        } else {
            "not available".into()
        };
        let good = ready || name != "H.264";
        add(&format!("{name} encoder"), good, detail);
    }
    if coder::amd() {
        // Shows in a report what the card said to each.
        let hdr = if coder::tall() {
            "ready"
        } else {
            "not available"
        };
        add("HDR exports", true, hdr.into());
        let way = coder::upscaler((1920, 1080), (3840, 2160));
        let detail = match way {
            Some(way) if way.contains("sr1-1") => "ready, AMD 1.1",
            Some(_) => "ready, AMD 1.0",
            None => "not available",
        };
        add("Upscaler", true, detail.into());
    }
    let measure = || -> io::Result<(f64, f64)> {
        use std::os::windows::fs::OpenOptionsExt;
        const DELETE_ON_CLOSE: u32 = 0x0400_0000;
        fs::create_dir_all(clips)?;
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .custom_flags(DELETE_ON_CLOSE)
            .open(clips.join(format!(".vesper-speed-{}", unique())))?;
        let block = vec![0; 8 << 20];
        let start = Instant::now();
        for _ in 0..8 {
            file.write_all(&block)?;
        }
        file.sync_all()?;
        let speed = 64. / start.elapsed().as_secs_f64();
        Ok((free_space(clips)? as f64 / 1e9, speed))
    };
    match measure() {
        Ok((free, speed)) => {
            add("Clip folder", free > 5., format!("{free:.0} GB free"));
            // The highest quality writes about 15 MB each second.
            add("Disk speed", speed > 40., format!("{speed:.0} MB/s"));
        }
        Err(_) => add("Clip folder", false, "cannot be written".into()),
    }
    out
}

/// Replace what `find` recognises. It gets the text and a position, and gives
/// back how many letters go and what stands there instead.
fn swap(text: &str, find: impl Fn(&[char], usize) -> Option<(usize, String)>) -> String {
    let text: Vec<char> = text.chars().collect();
    let (mut out, mut i) = (String::new(), 0);
    while i < text.len() {
        if let Some((count, new)) = find(&text, i).filter(|f| f.0 > 0) {
            out += &new;
            i += count;
        } else {
            out.push(text[i]);
            i += 1;
        }
    }
    out
}
fn length(text: &[char], from: usize, good: impl Fn(char) -> bool) -> usize {
    let rest = text.get(from..).unwrap_or_default();
    rest.iter().take_while(|c| good(**c)).count()
}
fn wordy(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}
/// Whether a word may begin here.
fn edge(text: &[char], i: usize) -> bool {
    i == 0 || !wordy(text[i - 1])
}
/// Take names, folders, addresses and anything like a key out of a text.
fn scrub(text: &str, names: &[String]) -> String {
    // Windows paths, also escaped ones. The end of a name is kept for its type.
    let text = swap(text, |t, i| {
        let prefix = if t[i..].starts_with(&['\\', '\\', '?', '\\']) {
            4
        } else {
            0
        };
        let at = i + prefix;
        let drive = t.get(at)?.is_ascii_alphabetic()
            && edge(t, at)
            && t.get(at + 1) == Some(&':')
            && matches!(t.get(at + 2), Some('\\' | '/'));
        if !drive {
            return None;
        }
        let count = prefix + length(t, at, |c| !"\"'<>|\r\n".contains(c));
        let whole: String = t[i..i + count].iter().collect();
        let kind = whole.rsplit_once('.').map(|(_, kind)| kind);
        let kind = kind
            .filter(|k| (2..=4).contains(&k.len()) && k.chars().all(|c| c.is_ascii_alphanumeric()));
        let kind = kind.map_or(String::new(), |k| format!(".{k}"));
        Some((count, format!("<path>{kind}")))
    });
    let text = swap(&text, |t, i| {
        let server = length(t, i + 2, |c| !c.is_whitespace() && !"\\\"".contains(c));
        let shared =
            t[i..].starts_with(&['\\', '\\']) && server > 0 && t.get(i + 2 + server) == Some(&'\\');
        let count = length(t, i, |c| !"\"\r\n".contains(c));
        shared.then(|| (count, "<path>".into()))
    });
    let text = swap(&text, |t, i| {
        let scheme = length(t, i, |c| c.is_ascii_alphanumeric());
        let known = scheme > 1
            && edge(t, i)
            && t[i + scheme..].starts_with(&[':', '/', '/'])
            && t.get(i + scheme + 3).is_some_and(|c| !c.is_whitespace());
        let count = length(t, i, |c| !c.is_whitespace() && !"\"'".contains(c));
        known.then(|| (count, "<address>".into()))
    });
    let text = swap(&text, |t, i| {
        let name = length(t, i, |c| wordy(c) || ".+-".contains(c));
        let host = length(t, i + name + 1, |c| wordy(c) || ".-".contains(c));
        let mail = name > 0 && host > 0 && t.get(i + name) == Some(&'@');
        mail.then(|| (name + 1 + host, "<email>".into()))
    });
    let text = swap(&text, |t, i| {
        let inner = length(t, i + 1, |c| c.is_ascii_hexdigit() || ".-".contains(c));
        if t[i] != '{' || inner < 8 || t.get(i + 1 + inner) != Some(&'}') {
            return None;
        }
        let mut count = inner + 2;
        if t[i + count..].starts_with(&['.', '{']) {
            let more = length(t, i + count + 2, |c| c != '}');
            if t.get(i + count + 2 + more) == Some(&'}') {
                count += more + 3;
            }
        }
        Some((count, "<device>".into()))
    });
    let mut text = swap(&text, |t, i| {
        let key = |c| wordy(c) || c == '-';
        let count = length(t, i, key);
        let word = &t[i..i + count];
        let start = i == 0 || !key(t[i - 1]);
        let mixed =
            word.iter().any(char::is_ascii_digit) && word.iter().any(char::is_ascii_alphabetic);
        (start && count >= 20 && mixed).then(|| (count, "<id>".into()))
    });
    for name in names.iter().filter(|n| n.chars().count() > 2) {
        let name: Vec<char> = name.chars().collect();
        let same = |a: char, b: char| a.to_lowercase().eq(b.to_lowercase());
        text = swap(&text, |t, i| {
            let found = t.get(i..i + name.len())?;
            let all = found.iter().zip(&name).all(|(a, b)| same(*a, *b));
            all.then(|| (name.len(), "<name>".into()))
        });
    }
    text
}

fn capture(folder: &Path, lines: &mut Vec<String>) {
    let read = |name| -> Option<serde_json::Value> { library::read(&folder.join(name)) };
    let summary = read("replay.json");
    if let Some(data) = summary.as_ref().and_then(|d| d.as_object()) {
        let kept: serde_json::Map<_, _> = data
            .iter()
            .filter(|(_, v)| v.is_number() || v.is_boolean())
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        lines.push(serde_json::Value::from(kept).to_string());
        let clips = data.get("clips").and_then(|c| c.as_array());
        for clip in clips.into_iter().flatten().take(10) {
            let kept: serde_json::Map<_, _> = ["packets", "grid_errors", "expected_packet_count"]
                .iter()
                .filter_map(|k| Some((k.to_string(), clip.get(k)?.clone())))
                .collect();
            lines.push(serde_json::Value::from(kept).to_string());
        }
    } else {
        lines.push("No summary was written".into());
    }
    if let Ok(events) = fs::read(folder.join("events")) {
        let known = [
            "live", "saved", "failed", "error", "ended", "part", "replay", "air",
        ];
        let events = String::from_utf8_lossy(&events);
        let wanted: Vec<String> = events
            .lines()
            .filter(|line| known.iter().any(|k| line.starts_with(k)))
            .map(|line| line.chars().take(80).collect())
            .collect();
        lines.extend(wanted[wanted.len().saturating_sub(20)..].iter().cloned());
    }
    if let Some(air) = read("air.state") {
        let fields = [
            "state",
            "reason",
            "reconnects",
            "dropped",
            "repeated",
            "kilobits",
        ];
        let kept: serde_json::Map<_, _> = fields
            .iter()
            .map(|k| (k.to_string(), air[k].clone()))
            .collect();
        lines.push(format!("stream {}", serde_json::Value::from(kept)));
    }
}
fn report(clips: &Path, target: &Path) -> Done {
    let threads = thread::available_parallelism().map_or(0, |n| n.get());
    let mut lines = vec![
        format!("Vesper {} diagnostics", env!("CARGO_PKG_VERSION")),
        library::date(SystemTime::now()).replace("   ", " "),
        "Names, folders, titles, addresses and keys were left out.".into(),
        String::new(),
        "[This PC]".into(),
        format!("Windows build {}", windows_build()),
        std::env::var("PROCESSOR_IDENTIFIER").unwrap_or_default(),
        format!("{threads} threads"),
    ];
    lines.extend(cards());
    lines.extend([String::new(), "[Check]".into()]);
    for point in check(clips) {
        let mark = if point.good { "OK  " } else { "FAIL" };
        lines.push(format!("{mark}  {}: {}", point.name, point.detail));
    }
    checkpoint()?;
    lines.extend([String::new(), "[Settings]".into()]);
    for name in SAFE {
        let text = fs::read_to_string(library::settings().join(name));
        let text: String = text.map_or("default".into(), |t| t.chars().take(400).collect());
        lines.push(format!("{name}: {text}"));
    }
    let runs = fs::read_dir(recorder::root().join("runs"));
    let mut sessions: Vec<_> = runs
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("window-"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    sessions.sort();
    for (i, (_, folder)) in sessions.iter().rev().take(5).enumerate() {
        lines.extend([String::new(), format!("[Capture {}]", i + 1)]);
        capture(folder, &mut lines);
    }
    let names = ["USERNAME", "COMPUTERNAME", "USERDOMAIN"];
    let names: Vec<_> = names.iter().filter_map(|n| std::env::var(n).ok()).collect();
    let text = scrub(&lines.join("\n"), &names) + "\n";
    Ok(fs::File::create_new(target)?.write_all(text.as_bytes())?)
}

/// Pack small files into a zip.
fn pack(files: &BTreeMap<String, Vec<u8>>) -> Vec<u8> {
    let (mut out, mut index) = (vec![], vec![]);
    for (name, data) in files {
        let small = miniz_oxide::deflate::compress_to_vec(data, 6);
        let at = out.len() as u32;
        let mut about = vec![];
        // Needs version 2.0. UTF-8 name, deflated, and no date (1 Jan 1980).
        for v in [20, 0x800, 8, 0, 0x21u16] {
            about.extend(v.to_le_bytes());
        }
        for v in [crc32fast::hash(data), small.len() as u32, data.len() as u32] {
            about.extend(v.to_le_bytes());
        }
        about.extend((name.len() as u16).to_le_bytes());
        about.extend([0; 2]);
        out.extend(b"PK\x03\x04");
        out.extend(&about);
        out.extend(name.as_bytes());
        out.extend(small);
        index.extend(b"PK\x01\x02\x14\x00");
        index.extend(about);
        index.extend([0; 10]);
        index.extend(at.to_le_bytes());
        index.extend(name.as_bytes());
    }
    let (at, size, count) = (out.len() as u32, index.len() as u32, files.len() as u16);
    out.extend(index);
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend([count.to_le_bytes(), count.to_le_bytes()].concat());
    out.extend([size.to_le_bytes(), at.to_le_bytes()].concat());
    out.extend([0; 2]);
    out
}
/// Read a backup. Refuses anything a backup would not hold.
fn unpack(zip: &[u8]) -> Done<BTreeMap<String, Vec<u8>>> {
    const DAMAGED: Fail = Fail::Bad("Damaged backup");
    let short = |at: usize| -> Done<usize> {
        let bytes = zip.get(at..at + 2).ok_or(DAMAGED)?;
        Ok(u16::from_le_bytes(bytes.try_into().unwrap()).into())
    };
    let long = |at: usize| Ok::<_, Fail>(short(at)? | short(at + 2)? << 16);
    let end = zip.windows(4).rposition(|w| w == b"PK\x05\x06");
    let end = end.ok_or(DAMAGED)?;
    let (count, mut at) = (short(end + 10)?, long(end + 16)?);
    require((1..=5000).contains(&count), "Unexpected backup size")?;
    let mut out = BTreeMap::new();
    for _ in 0..count {
        require(zip.get(at..at + 4) == Some(b"PK\x01\x02"), "Damaged backup")?;
        let (method, crc) = (short(at + 10)?, long(at + 16)?);
        let (packed, size) = (long(at + 20)?, long(at + 24)?);
        let (letters, extra, note) = (short(at + 28)?, short(at + 30)?, short(at + 32)?);
        let start = long(at + 42)?;
        let name = zip.get(at + 46..at + 46 + letters).ok_or(DAMAGED)?;
        let name = std::str::from_utf8(name).map_err(|_| DAMAGED)?;
        require(
            allowed(name) && size <= LIMIT,
            "Unexpected file in the backup",
        )?;
        let from = start + 30 + short(start + 26)? + short(start + 28)?;
        let data = zip.get(from..from + packed).ok_or(DAMAGED)?;
        let data = match method {
            0 => data.to_vec(),
            8 => miniz_oxide::inflate::decompress_to_vec_with_limit(data, size)
                .map_err(|_| DAMAGED)?,
            _ => return Err(DAMAGED),
        };
        let whole = data.len() == size && crc32fast::hash(&data) as usize == crc;
        require(whole, "Damaged backup")?;
        if name.ends_with(".json") {
            serde_json::from_slice::<serde::de::IgnoredAny>(&data)?;
        }
        out.insert(name.to_owned(), data);
        at += 46 + letters + extra + note;
    }
    Ok(out)
}
/// Plain names only, at most in the studio folder.
fn allowed(name: &str) -> bool {
    let stem = if let Some(line) = name.strip_prefix("studio/timelines/") {
        line.strip_suffix(".strip")
    } else {
        let name = name.strip_prefix("studio/").unwrap_or(name);
        name.strip_suffix(".json")
            .or_else(|| name.strip_suffix(".txt"))
    };
    stem.is_some_and(|stem| {
        (1..=120).contains(&stem.chars().count())
            && stem.chars().all(|c| wordy(c) || ".-".contains(c))
    })
}
/// Every setting and edit. Stream keys stay in Windows.
fn files(settings: &Path) -> Done<BTreeMap<String, Vec<u8>>> {
    let mut out = BTreeMap::new();
    for prefix in ["", "studio/", "studio/timelines/"] {
        let folder = settings.join(prefix);
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
            let about = entry.metadata()?;
            if about.is_file() && allowed(&name) && about.len() <= LIMIT as u64 {
                out.insert(name, fs::read(entry.path())?);
            }
        }
    }
    Ok(out)
}
fn dated(folder: &Path, start: &str, end: &str) -> io::Result<PathBuf> {
    fs::create_dir_all(folder)?;
    let day = library::date(SystemTime::now())
        .replace("   ", " ")
        .replace(':', "");
    Ok(folder.join(format!("{start} {day}{end}")))
}
fn backup(settings: &Path, folder: &Path, start: &str) -> Done<Option<PathBuf>> {
    let found = files(settings)?;
    if found.is_empty() {
        return Ok(None);
    }
    let target = dated(folder, start, ".zip")?;
    let temp = media::Passing(folder.join(format!(".vesper-backup-{}", unique())));
    fs::write(&temp.0, pack(&found))?;
    media::finish(&temp.0, &target)?;
    Ok(Some(target))
}
/// Put a backup's settings back. The current ones are backed up first.
fn restore(settings: &Path, source: &Path, keep: &Path) -> Done {
    require(
        fs::metadata(source)?.len() < 1 << 28,
        "Unexpected backup size",
    )?;
    let good = unpack(&fs::read(source)?)?;
    backup(settings, keep, "Before restore")?;
    for (name, data) in good {
        let target = settings.join(name);
        fs::create_dir_all(target.parent().unwrap())?;
        let mut temp = target.clone().into_os_string();
        temp.push(".restore");
        fs::write(&temp, data)?;
        fs::rename(&temp, &target)?;
    }
    Ok(())
}

pub fn main(args: &[OsString]) -> Done {
    let [task, clips] = args else {
        return Err(Fail::Bad("Unknown task"));
    };
    let clips = Path::new(clips);
    let (folder, settings) = (clips.join("Vesper backups"), library::settings());
    match task.to_str() {
        Some("check") => {
            media::say("Checking this PC");
            let points = check(clips);
            checkpoint()?;
            match points.iter().find(|p| !p.good) {
                Some(p) => {
                    media::say(&format!("Needs attention: {} {}", p.name, p.detail));
                    Err(Fail::Bad("Needs attention"))
                }
                None => {
                    media::say("Ready to capture");
                    Ok(())
                }
            }
        }
        Some("report") => {
            media::say("Writing the report");
            let target = dated(&folder, "Vesper diagnostics", ".txt")?;
            report(clips, &target)?;
            media::say(&target.to_string_lossy());
            Ok(())
        }
        Some("backup") => {
            let target = backup(&settings, &folder, "Vesper settings")?;
            media::say(&target.ok_or(Fail::Exists)?.to_string_lossy());
            Ok(())
        }
        Some("restore") => {
            let known = |p: &PathBuf| {
                let name = p.file_name().unwrap_or_default().to_string_lossy();
                name.starts_with("Vesper settings ") && name.ends_with(".zip")
            };
            let entries = fs::read_dir(&folder).into_iter().flatten().flatten();
            // Code 2 means that there is none.
            let last = entries.map(|e| e.path()).filter(known).max();
            restore(&settings, &last.ok_or(Fail::Exists)?, &folder)
        }
        _ => Err(Fail::Bad("Unknown task")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reports_leave_people_out() {
        let text = [
            r"saved C:\Users\Somebody Else\Videos\My diary.mp4",
            r#""D:\\Games\\a b\\x.exe" kept"#,
            r"at \\?\E:\Secret\thing",
            "rtmps://live.example.com/app/abc",
            "me@example.com",
            r"\\server\share\thing",
            "key live_1234567_AbCdEfGhIjKlMnOpQr",
            "id {0.0.1.00000000}.{aaaa-bbbb}",
            "by TeStPerson now",
            "packets 876",
        ];
        let out = scrub(&text.join("\n"), &["testperson".into(), "PC".into()]);
        for word in [
            "Somebody", "diary", "Games", "Secret", "example", "server", "live_123", "aaaa",
            "person",
        ] {
            let (all, word) = (out.to_lowercase(), word.to_lowercase());
            assert!(!all.contains(&word), "{word} in {out}");
        }
        assert!(out.contains("packets 876") && out.contains("\" kept"));
        assert!(out.contains("<path>.mp4") && out.contains("<path>.exe"));
        assert!(out.contains("<address>\n<email>\n<path>\nkey <id>\nid <device>\nby <name> now"));
    }
    #[test]
    fn backups_return_and_unsafe_ones_change_nothing() {
        let dir = media::Scratch::new(&std::env::temp_dir(), "care-test").unwrap();
        let (settings, keep) = (dir.0.join("settings"), dir.0.join("keep"));
        let line = settings.join("studio/timelines/17.strip");
        fs::create_dir_all(line.parent().unwrap()).unwrap();
        fs::write(&line, "{}").unwrap();
        let file = settings.join("recording.json");
        fs::write(&file, r#"{"fps":120}"#).unwrap();
        fs::write(settings.join("studio/a.json"), "[1]").unwrap();
        fs::write(settings.join("huge.bin"), "x").unwrap();
        let saved = backup(&settings, &keep, "Vesper settings")
            .unwrap()
            .unwrap();
        fs::write(&file, r#"{"fps":30}"#).unwrap();
        fs::remove_file(&line).unwrap();
        restore(&settings, &saved, &keep).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), r#"{"fps":120}"#);
        assert_eq!(fs::read_to_string(&line).unwrap(), "{}");
        // The settings that were replaced are safe too.
        let before = fs::read_dir(&keep).unwrap().flatten().map(|e| e.path());
        let before = before.filter(|p| *p != saved).collect::<Vec<_>>();
        let packed = unpack(&fs::read(&before[0]).unwrap()).unwrap();
        assert_eq!(packed["recording.json"], br#"{"fps":30}"#);
        assert_eq!(packed.len(), 2);

        let bad = dir.0.join("bad.zip");
        for (name, data) in [
            ("../evil.json", "1"),
            ("C:/evil.json", "1"),
            ("run.exe", "1"),
            ("recording.json", "{broken"),
            ("studio/../../x.json", "1"),
            ("studio/timelines/x.exe", "1"),
            ("studio/converted/x.strip", "1"),
        ] {
            let mut files = BTreeMap::from([("glass.json".to_string(), b"1".to_vec())]);
            files.insert(name.into(), data.into());
            fs::write(&bad, pack(&files)).unwrap();
            assert!(restore(&settings, &bad, &keep).is_err(), "{name}");
        }
        let mut zip = fs::read(&saved).unwrap();
        for i in 0..zip.len() {
            zip[i] ^= 0x55;
            // Any answer is fine, but never a crash.
            let _ = unpack(&zip);
            let _ = unpack(&zip[..i]);
            zip[i] ^= 0x55;
        }
        assert!(!settings.join("glass.json").exists());
    }
}
