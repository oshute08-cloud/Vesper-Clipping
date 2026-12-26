//! Which encoder FFmpeg uses. All commands are written for NVIDIA's, which is
//! the best one here. Without it, exports try AMD's own encoder. Whatever that
//! refuses, and everything live, goes through Windows with the nearest
//! settings it has.
use super::*;
use std::{
    collections::HashMap,
    ffi::OsString,
    sync::{OnceLock, atomic::AtomicBool},
};

/// Whether Windows has this file of a graphics driver.
fn driver(name: &str) -> bool {
    let folder = std::env::var_os("WINDIR").map_or("C:/Windows".into(), PathBuf::from);
    folder.join("System32").join(name).is_file()
}

/// Whether this PC has NVIDIA's encoder. `VESPER_ENCODER=windows` goes
/// without it, for checks.
pub fn nvenc() -> bool {
    static HAS: OnceLock<bool> = OnceLock::new();
    *HAS.get_or_init(|| {
        std::env::var("VESPER_ENCODER").map_or(true, |v| v != "windows")
            && driver("nvEncodeAPI64.dll")
            && !replaced(hardware::maker())
    })
}
/// NVIDIA's files can stay behind when its card made way for another one.
fn replaced(maker: hardware::Maker) -> bool {
    matches!(maker, hardware::Maker::Amd | hardware::Maker::Intel)
}
/// Who encodes a recording here, as the capture program found by trying.
pub fn who_records() -> Records {
    let ask = || {
        let mut child = Command::new(tool("wgc.exe"))
            .arg("--encoder")
            .creation_flags(HIDDEN)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        save::guarded(&mut child, Duration::from_secs(10), |child| {
            let mut text = String::new();
            io::Read::read_to_string(child.stdout.as_mut().unwrap(), &mut text)?;
            child.wait()?;
            Ok(text)
        })
        .ok()
    };
    Records::of(&ask().unwrap_or_default())
}
#[derive(Clone, Debug, PartialEq)]
pub enum Records {
    Nvidia,
    /// With the version of AMD's library.
    Amd(String),
    /// With the reason, if there is one.
    Windows(String),
}
impl Records {
    fn of(text: &str) -> Self {
        let (who, more) = text.trim().split_once(' ').unwrap_or((text.trim(), ""));
        match who {
            "NVIDIA" => Self::Nvidia,
            "AMD" => Self::Amd(more.into()),
            _ => Self::Windows(more.into()),
        }
    }
    /// For the card with this PC's parts.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Nvidia => "NVIDIA's own encoder",
            Self::Amd(_) => "AMD's own encoder",
            Self::Windows(_) => "the card's encoder, through Windows",
        }
    }
    /// For the list of the PC check.
    pub fn told(&self) -> String {
        match self {
            Self::Nvidia => self.name().into(),
            Self::Amd(version) => format!("{}, AMF {version}", self.name()),
            Self::Windows(why) if why.is_empty() || why == "Not an AMD card" => {
                "through Windows".into()
            }
            Self::Windows(why) => format!("through Windows. {why}"),
        }
    }
}
/// Set once AMD's part let a job down. Then the rest goes without it.
static AVOIDED: AtomicBool = AtomicBool::new(false);
static USED: AtomicBool = AtomicBool::new(false);
/// Whether AMD's driver is here, and its card is the one to use.
pub fn amd() -> bool {
    static HAS: OnceLock<bool> = OnceLock::new();
    !AVOIDED.load(Ordering::Relaxed)
        && *HAS.get_or_init(|| {
            !nvenc() && std::env::var_os("VESPER_ENCODER").is_none() && driver("amfrt64.dll")
        })
}
/// How FFmpeg reads a video on the graphics card, before its input. What the
/// card cannot read goes the usual way.
pub fn reader() -> &'static str {
    match () {
        _ if nvenc() => "-hwaccel cuda",
        _ if amd() => "-hwaccel d3d11va",
        _ => "",
    }
}
/// What the switch for better upscaling is called on this PC.
pub fn upscaling() -> &'static str {
    if amd() {
        "AMD upscaling"
    } else {
        "RTX upscaling"
    }
}
/// True once, when a failed job used AMD's part and should go without it.
pub fn give_up_amd() -> bool {
    USED.load(Ordering::Relaxed) && !AVOIDED.swap(true, Ordering::Relaxed)
}
/// Cards differ in what they can do, so try it once with a few pictures.
fn tried(what: &str, command: impl FnOnce() -> String) -> bool {
    static KNOWN: Mutex<Option<HashMap<String, bool>>> = Mutex::new(None);
    if !amd() {
        return false;
    }
    let mut known = KNOWN.lock().unwrap();
    let known = known.get_or_insert_default();
    if let Some(answer) = known.get(what) {
        return *answer;
    }
    let args = media::words(&format!("-v error -nostdin {} -f null -", command()));
    let answer = run(&ffmpeg(), args, 15, HIDDEN | BELOW_NORMAL).is_ok();
    known.insert(what.into(), answer);
    answer
}
/// Whether AMD's encoder makes this kind of video here.
fn amf(kind: &str, ten: bool) -> bool {
    let name = format!("{kind}{}", if ten { " 10" } else { "" });
    tried(&name, || {
        let form = match (kind, ten) {
            ("hevc", true) => "p010le -profile:v main10",
            (_, true) => "p010le",
            _ => "yuv420p",
        };
        let quality = steady_quality(kind, 20.);
        format!(
            "-f lavfi -i color=gray:s=1920x1080:r=60 -frames:v 4 -c:v {kind}_amf \
             -usage transcoding -quality quality {quality} -pix_fmt {form}"
        )
    })
}
/// Whether this PC can encode HDR. Windows' own encoder has no ten bits.
pub fn tall() -> bool {
    nvenc() || amf("hevc", true)
}
/// FFmpeg filters that enlarge a picture with AMD's upscaler, if it can.
pub fn upscaler((w, h): (i64, i64), (width, height): (i64, i64)) -> Option<String> {
    if w.min(h) < 128 || width < w || height < h {
        return None;
    }
    // The newer one wants RGB, so its way there and back is spelled out.
    let ways = [
        format!(
            "scale=in_color_matrix=bt709:in_range=tv,format=rgba,\
             sr_amf=w={width}:h={height}:algorithm=sr1-1,hwdownload,format=rgba,\
             scale=out_color_matrix=bt709:out_range=tv,format=yuv420p"
        ),
        format!(
            "format=nv12,sr_amf=w={width}:h={height}:algorithm=sr1-0,hwdownload,format=nv12,\
             format=yuv420p"
        ),
    ];
    let good = ways.into_iter().find(|way| {
        tried(&format!("{w}x{h} {way}"), || {
            format!("-f lavfi -i color=gray:s={w}x{h}:r=60 -frames:v 3 -vf {way}")
        })
    })?;
    USED.store(true, Ordering::Relaxed);
    Some(good)
}
/// NVIDIA's quality number as fixed quantisers, which every AMD card has.
fn steady_quality(kind: &str, cq: f64) -> String {
    // AV1 counts to 255 here and to 63 there.
    let (i, p, b) = match kind {
        "av1" => (cq * 4., cq * 4. + 6., cq * 4. + 14.),
        _ => (cq, cq + 1., cq + 3.),
    };
    let own = match kind {
        // It has no frames of this kind.
        "hevc" => String::new(),
        _ => format!(" -qp_b {b:.0}"),
    };
    format!("-rc cqp -qp_i {i:.0} -qp_p {p:.0}{own}")
}
/// The same command for the encoder of this PC.
pub fn suited<T: From<&'static str> + From<String> + AsRef<OsStr>>(args: Vec<T>) -> Vec<T> {
    if nvenc() {
        return args;
    }
    if let Some((kind, ten)) = offline(&args)
        && amf(kind, ten)
    {
        USED.store(true, Ordering::Relaxed);
        return for_amd(args);
    }
    translated(args)
}
/// The same command for Windows' encoder, also where AMD's own is used
/// otherwise. For pictures that go between recorded ones.
pub fn recorded<T: From<&'static str> + From<String> + AsRef<OsStr>>(args: Vec<T>) -> Vec<T> {
    if nvenc() { args } else { translated(args) }
}
/// The kind of video, and whether it has ten bits. None for anything live.
fn offline<T: AsRef<OsStr>>(args: &[T]) -> Option<(&'static str, bool)> {
    let text: Vec<_> = (args.iter())
        .map(|a| a.as_ref().to_str().unwrap_or(""))
        .collect();
    let has = |a: &str, b: &str| text.windows(2).any(|p| p == [a, b]);
    let live =
        has("-rc", "cbr") || has("-tune", "ull") || text.iter().any(|a| a.ends_with("hwupload"));
    let kind = ["h264", "hevc", "av1"]
        .into_iter()
        .find(|k| text.iter().any(|a| a.strip_suffix("_nvenc") == Some(k)))?;
    let ten = has("-profile:v", "main10") || has("-highbitdepth", "1");
    (!live).then_some((kind, ten))
}
fn for_amd<T: From<&'static str> + From<String> + AsRef<OsStr>>(args: Vec<T>) -> Vec<T> {
    let text = |v: &T| v.as_ref().to_str().unwrap_or("").to_owned();
    let value = |name: &str| {
        let at = args.iter().position(|a| text(a) == name)?;
        args.get(at + 1).map(text)
    };
    let quality = value("-cq").and_then(|v| v.parse::<f64>().ok());
    // Its own names for these come with the encoder. The rest it lacks.
    const OWN: [&str; 13] = [
        "-delay",
        "-preset",
        "-tune",
        "-multipass",
        "-rc",
        "-cq",
        "-spatial-aq",
        "-rc-lookahead",
        "-surfaces",
        "-highbitdepth",
        "-level",
        "-forced-idr",
        "-b_ref_mode",
    ];
    // The slower presets are for videos that are finished.
    let pace = match value("-preset").as_deref() {
        Some("p1" | "p2" | "p3" | "p4") => "balanced",
        _ => "quality",
    };
    let forced = value("-forced-idr").is_some();
    let ten = value("-highbitdepth").is_some();
    let mut out: Vec<T> = Vec::with_capacity(args.len() + 12);
    let mut skip = false;
    for arg in args {
        if std::mem::take(&mut skip) {
            continue;
        }
        let name = text(&arg);
        if OWN.contains(&name.as_str())
            || quality.is_some() && ["-b:v", "-maxrate", "-bufsize"].contains(&&*name)
        {
            skip = true;
            continue;
        }
        let Some(kind) = name.strip_suffix("_nvenc") else {
            out.push(arg);
            continue;
        };
        let mut own = format!("{kind}_amf -usage transcoding -quality {pace} ");
        own += &match quality {
            Some(cq) => steady_quality(kind, cq),
            None => "-rc vbr_peak".into(),
        };
        if forced {
            own += " -forced_idr 1";
        }
        if ten {
            own += " -pix_fmt p010le";
        }
        if kind == "hevc" {
            // Players look for these inside the video. HLG and wide colours.
            own += " -bsf:v hevc_metadata=colour_primaries=9:transfer_characteristics=18:\
                    matrix_coefficients=9:video_full_range_flag=0";
        }
        out.extend(own.split(' ').map(|w| T::from(w.to_owned())));
    }
    out
}
fn translated<T: From<&'static str> + From<String> + AsRef<OsStr>>(args: Vec<T>) -> Vec<T> {
    let text = |v: &T| v.as_ref().to_str().unwrap_or("").to_owned();
    if !args.iter().any(|a| text(a).ends_with("_nvenc")) {
        return args;
    }
    // Options that only NVIDIA's encoder has. Each has a value.
    const OWN: [&str; 13] = [
        "-delay",
        "-preset",
        "-tune",
        "-multipass",
        "-rc",
        "-cq",
        "-spatial-aq",
        "-rc-lookahead",
        "-forced-idr",
        "-surfaces",
        "-highbitdepth",
        "-bufsize",
        "-level",
    ];
    let value = |name: &str| {
        let at = args.iter().position(|a| text(a) == name)?;
        args.get(at + 1).map(text)
    };
    let quality = value("-cq").and_then(|v| v.parse::<f64>().ok());
    // The cards take pictures in one form only. Those already there have it.
    let plain = !args.iter().any(|a| text(a).ends_with("hwupload"));
    let steady = value("-rc").is_some_and(|v| v == "cbr");
    let mut out: Vec<T> = Vec::with_capacity(args.len());
    let (mut skip, mut found) = (false, false);
    for arg in args {
        if std::mem::take(&mut skip) {
            continue;
        }
        let name = text(&arg);
        // Before the encoder it tells what comes in.
        if OWN.contains(&name.as_str())
            || found && name == "-pix_fmt"
            || quality.is_some() && ["-b:v", "-maxrate"].contains(&&*name)
        {
            skip = true;
            continue;
        }
        let Some(kind) = name.strip_suffix("_nvenc") else {
            // It only knows profiles by their number.
            out.push(if name == "high" { "100".into() } else { arg });
            continue;
        };
        found = true;
        out.push(format!("{kind}_mf").into());
        out.extend(["-hw_encoding", "1", "-rate_control"].map(T::from));
        match quality {
            Some(cq) => {
                // Measured on game clips: 80 looks like 21 there, 87 like 17.
                let percent = (100. - (cq - 10.) * 1.8).clamp(40., 100.);
                out.extend(["quality", "-quality"].map(T::from));
                out.push(format!("{percent:.0}").into());
            }
            None => out.push(if steady { "cbr" } else { "pc_vbr" }.into()),
        }
        if plain {
            out.extend(["-pix_fmt", "nv12"].map(T::from));
        }
    }
    out
}
/// Codecs for the PC check: a name, what FFmpeg calls its encoder, and whose
/// it is.
pub fn codecs() -> [(&'static str, OsString, &'static str); 3] {
    [("H.264", "h264"), ("HEVC", "hevc"), ("AV1", "av1")].map(|(name, kind)| {
        let (end, whose) = match () {
            _ if nvenc() => ("nvenc", "NVIDIA"),
            _ if amf(kind, false) => ("amf", "AMD"),
            _ => ("mf", "Windows"),
        };
        (name, format!("{kind}_{end}").into(), whose)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_card_decides_whose_encoder_records() {
        use hardware::Maker;
        assert!(replaced(Maker::Amd) && replaced(Maker::Intel));
        assert!(!replaced(Maker::Nvidia) && !replaced(Maker::Other));
        let amd = Records::of("AMD 1.4.36\r\n");
        assert_eq!(amd, Records::Amd("1.4.36".into()));
        assert_eq!(amd.told(), "AMD's own encoder, AMF 1.4.36");
        assert_eq!(Records::of("NVIDIA\n"), Records::Nvidia);
        let windows = Records::of("WINDOWS AMF is not installed");
        assert_eq!(windows.told(), "through Windows. AMF is not installed");
        assert_eq!(Records::of("").told(), "through Windows");
    }
    #[test]
    fn amd_gets_its_own_words_for_exports_only() {
        let split =
            |text: &str| -> Vec<String> { text.split_whitespace().map(Into::into).collect() };
        let amd = |text: &str| for_amd(split(text)).join(" ");
        assert_eq!(
            amd(
                "-i a.mp4 -map [v] -c:v h264_nvenc -profile:v high -bf 2 -preset p5 -tune hq \
                 -g 120 -spatial-aq 1 -rc vbr -cq 21 -b:v 0 -maxrate 40M -bufsize 80M out.mp4"
            ),
            "-i a.mp4 -map [v] -c:v h264_amf -usage transcoding -quality quality -rc cqp \
             -qp_i 21 -qp_p 22 -qp_b 24 -profile:v high -bf 2 -g 120 out.mp4"
        );
        // A size limit stays one, and ten bits do too.
        assert_eq!(
            amd(
                "-c:v av1_nvenc -highbitdepth 1 -preset p5 -rc vbr -multipass fullres -b:v 900k \
                 -maxrate 1350k -bufsize 1800k"
            ),
            "-c:v av1_amf -usage transcoding -quality quality -rc vbr_peak -pix_fmt p010le \
             -b:v 900k -maxrate 1350k -bufsize 1800k"
        );
        let tall = amd(
            "-c:v hevc_nvenc -profile:v main10 -pix_fmt p010le -preset p5 -rc vbr -cq 20 -b:v 0",
        );
        assert!(tall.contains("-qp_i 20 -qp_p 21 -bsf:v hevc_metadata=") && !tall.contains("qp_b"));
        assert!(tall.ends_with("-profile:v main10 -pix_fmt p010le"));
        assert!(amd("-c:v h264_nvenc -preset p3 -forced-idr 1 -cq 17").contains("balanced"));
        // Recording, streams and the webcam never come here.
        let kind = |text: &str| offline(&split(text));
        assert_eq!(kind("-c:v h264_nvenc -cq 21"), Some(("h264", false)));
        assert_eq!(
            kind("-c:v hevc_nvenc -profile:v main10"),
            Some(("hevc", true))
        );
        assert_eq!(kind("-c:v av1_nvenc -highbitdepth 1"), Some(("av1", true)));
        for live in [
            "-vf hwupload -c:v h264_nvenc -preset p4",
            "-c:v h264_nvenc -rc cbr -b:v 6000k",
            "-c:v h264_nvenc -preset p3 -tune ull",
            "-c:v libx264 -preset fast",
        ] {
            assert_eq!(kind(live), None, "{live}");
        }
    }
    fn told(text: &str) -> String {
        let args: Vec<String> = text.split(' ').map(Into::into).collect();
        translated(args).join(" ")
    }
    #[test]
    fn commands_keep_their_meaning_without_nvenc() {
        assert_eq!(
            told(
                "-map [v] -c:v h264_nvenc -preset p5 -rc vbr -cq 21 -b:v 0 -maxrate 40M \
                  -bufsize 80M -bf 0 -g 120 out.mp4"
                    .replace("                  ", "")
                    .as_str()
            ),
            "-map [v] -c:v h264_mf -hw_encoding 1 -rate_control quality -quality 80 -pix_fmt nv12 -bf 0 -g 120 out.mp4"
        );
        // A size limit stays one.
        let small = told(
            "-c:v av1_nvenc -highbitdepth 1 -multipass fullres -b:v 900k -maxrate 1350k -bufsize 1800k",
        );
        assert_eq!(
            small,
            "-c:v av1_mf -hw_encoding 1 -rate_control pc_vbr -pix_fmt nv12 -b:v 900k -maxrate 1350k"
        );
        let live = told("-vf hwupload -c:v h264_nvenc -profile:v high -rc cbr -b:v 6000k");
        assert!(live.ends_with("-rate_control cbr -profile:v 100 -b:v 6000k"));
        let raw = told("-pix_fmt rgba -i pipe:0 -c:v h264_nvenc -cq 21 -pix_fmt yuv420p out.mp4");
        assert!(raw.starts_with("-pix_fmt rgba -i") && raw.ends_with("80 -pix_fmt nv12 out.mp4"));
        // Commands without an encoder have options of the same name.
        let other = "-c:v libx264 -preset fast -level 4.1 -i a_nvenc.mp4";
        assert_eq!(told(other), other);
    }
}
