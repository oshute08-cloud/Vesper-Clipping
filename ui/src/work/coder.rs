//! Which encoder FFmpeg uses. All commands are written for NVIDIA's, which is
//! the best one here. Other graphics cards are used through Windows, with the
//! nearest settings it has.
use super::*;
use std::{ffi::OsString, sync::OnceLock};

/// Whether this PC has NVIDIA's encoder. `VESPER_ENCODER=windows` goes
/// without it, for checks.
pub fn nvenc() -> bool {
    static HAS: OnceLock<bool> = OnceLock::new();
    *HAS.get_or_init(|| {
        let folder = std::env::var_os("WINDIR").map_or("C:/Windows".into(), PathBuf::from);
        std::env::var("VESPER_ENCODER").map_or(true, |v| v != "windows")
            && folder.join("System32/nvEncodeAPI64.dll").is_file()
    })
}
/// The same command for the encoder of this PC.
pub fn suited<T: From<&'static str> + From<String> + AsRef<OsStr>>(args: Vec<T>) -> Vec<T> {
    if nvenc() { args } else { translated(args) }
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
/// Codecs for the PC check: a name, and what FFmpeg calls its encoder.
pub fn codecs() -> [(&'static str, OsString); 3] {
    [("H.264", "h264"), ("HEVC", "hevc"), ("AV1", "av1")].map(|(name, kind)| {
        (
            name,
            format!("{kind}_{}", if nvenc() { "nvenc" } else { "mf" }).into(),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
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
