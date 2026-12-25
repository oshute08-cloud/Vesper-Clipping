//! Settings most people never need: encoder, sound and start-up details.
use super::*;
use std::{path::PathBuf, process::Command};

#[derive(Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Advanced {
    /// NVENC preset: 1, 3 or 5. Higher ones look better and cost GPU time.
    pub effort: u8,
    /// The quality to stop at. 0 always uses the whole bitrate.
    pub quality: u8,
    /// Spend more bits where the eye looks: dark and flat areas.
    pub adaptive: bool,
    /// Kilobits per second for each stereo sound track.
    pub sound: u16,
    /// Microphone clean-up: off, light or strong.
    pub clean: u8,
    /// Show the pointer while the desktop is recorded.
    pub cursor: bool,
    /// Start replay when Vesper starts.
    pub begin: bool,
}
impl Default for Advanced {
    fn default() -> Self {
        Self {
            effort: 1,
            quality: 20,
            adaptive: false,
            sound: 192,
            clean: 0,
            cursor: true,
            begin: false,
        }
    }
}
pub const EFFORTS: [(u8, &str); 3] = [(1, "Fastest"), (3, "Balanced"), (5, "Quality")];
pub const QUALITIES: [(u8, &str); 4] = [
    (24, "Smaller files"),
    (20, "Standard"),
    (17, "Higher"),
    (0, "Constant bitrate"),
];
pub const SOUNDS: [(u16, &str); 4] = [
    (128, "128 kbps"),
    (192, "192 kbps"),
    (256, "256 kbps"),
    (320, "320 kbps"),
];
pub const CLEANS: [(u8, &str); 3] = [(0, "Off"), (1, "Light"), (2, "Strong")];

impl Advanced {
    fn file() -> PathBuf {
        library::settings().join("advanced.json")
    }
    pub fn load() -> Self {
        library::read(&Self::file())
            .filter(Self::valid)
            .unwrap_or_default()
    }
    pub fn valid(&self) -> bool {
        EFFORTS.iter().any(|v| v.0 == self.effort)
            && QUALITIES.iter().any(|v| v.0 == self.quality)
            && SOUNDS.iter().any(|v| v.0 == self.sound)
            && CLEANS.iter().any(|v| v.0 == self.clean)
    }
    pub fn store(&self) -> bool {
        library::store(&Self::file(), self).is_ok()
    }
    /// Pass everything to a capture session.
    pub fn configure(&self, command: &mut Command) {
        let flag = |on: bool| if on { "1" } else { "0" };
        command
            .env("VESPER_EFFORT", self.effort.to_string())
            .env("VESPER_QUALITY", self.quality.to_string())
            .env("VESPER_ADAPTIVE", flag(self.adaptive))
            .env("VESPER_SOUND", self.sound.to_string())
            .env("VESPER_CLEAN", self.clean.to_string())
            .env("VESPER_CURSOR", flag(self.cursor));
    }
}

/// Starting with Windows. One value under the user's own Run key, which
/// Windows also lists in Task Manager.
pub mod startup {
    use windows_sys::{Win32::System::Registry::*, core::w};
    const KEY: *const u16 = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
    const NAME: *const u16 = w!("Vesper");

    fn line() -> Option<Vec<u16>> {
        let exe = std::env::current_exe().ok()?;
        let line = format!("\"{}\" --tray", exe.display());
        Some(line.encode_utf16().chain([0]).collect())
    }
    pub fn enabled() -> bool {
        let mut size = 0;
        unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                KEY,
                NAME,
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut size,
            ) == 0
        }
    }
    pub fn set(on: bool) -> bool {
        unsafe {
            if !on {
                return RegDeleteKeyValueW(HKEY_CURRENT_USER, KEY, NAME) == 0;
            }
            line().is_some_and(|line| {
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    KEY,
                    NAME,
                    REG_SZ,
                    line.as_ptr().cast(),
                    (line.len() * 2) as u32,
                ) == 0
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unknown_values_return_to_the_defaults() {
        let read = |text: &str| serde_json::from_str::<Advanced>(text).unwrap();
        assert!(read("{}") == Advanced::default() && read("{}").valid());
        assert!(!read(r#"{"effort":7}"#).valid() && !read(r#"{"sound":9999}"#).valid());
        let mut command = Command::new("x");
        read(r#"{"effort":5,"quality":0}"#).configure(&mut command);
        let value = |name: &str| {
            let found = command.get_envs().find(|(k, _)| *k == name);
            found.unwrap().1.unwrap().to_str().unwrap().to_owned()
        };
        assert_eq!(
            (value("VESPER_EFFORT"), value("VESPER_QUALITY")),
            ("5".into(), "0".into())
        );
        assert_eq!(value("VESPER_CURSOR"), "1");
    }
}
