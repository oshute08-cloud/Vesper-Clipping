//! Optional shortcuts and sounds around a capture session. All off until the
//! user sets them. work/shortcuts.rs does the work.
use super::hotkey::Hotkey;
use serde::{Deserialize, Serialize};
use std::process::Command;

/// Names in the interface, for the supervisor, and a suggested key.
pub const ACTIONS: [(&str, &str, Hotkey); 5] = [
    ("Short clip", "short", Hotkey(0x175)),
    ("Start or stop recording", "record", Hotkey(0x176)),
    ("Bookmark this moment", "mark", Hotkey(0x177)),
    ("Mute microphone", "mute", Hotkey(0x178)),
    ("Screenshot", "shot", Hotkey(0x174)),
];
pub const LENGTHS: [u32; 4] = [10, 15, 20, 30];
/// Controller buttons, in the order of work/pad.rs.
pub const PADS: [(u8, &str); 4] = [
    (0, "Off"),
    (1, "Both sticks"),
    (2, "View + down"),
    (3, "View + RB"),
];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Extras {
    pub keys: [Option<Hotkey>; 5],
    pub short: u32,
    /// Two controller buttons that save a clip. Zero for none.
    pub pad: u8,
    pub chime: bool,
    /// A note on the screen when something was saved.
    pub notice: bool,
    /// Clips begin where the last one ended.
    pub fresh: bool,
    /// Save the replay when a recording starts.
    pub lead: bool,
    /// Remember keys and buttons for the input overlay.
    pub inputs: bool,
    /// The name of the webcam to record beside clips. Empty for none.
    pub webcam: String,
    /// Remember how bright HDR games are, for HDR exports.
    pub light: bool,
    /// The number of the frame at the playhead, with buttons beside it.
    pub frames: bool,
}
impl Default for Extras {
    fn default() -> Self {
        Self {
            keys: [None; 5],
            short: 15,
            pad: 0,
            chime: false,
            notice: false,
            fresh: false,
            lead: false,
            inputs: false,
            webcam: String::new(),
            light: false,
            frames: true,
        }
    }
}
impl Extras {
    fn file() -> std::path::PathBuf {
        super::library::settings().join("extras.json")
    }
    pub fn load() -> Self {
        let mut read: Self = super::library::read(&Self::file()).unwrap_or_default();
        if !LENGTHS.contains(&read.short) {
            read.short = 15;
        }
        read
    }
    pub fn save(&self) -> bool {
        cfg!(test) || super::library::store(&Self::file(), self).is_ok()
    }
    /// Whether another action, or the clip shortcut, already has this key.
    pub fn taken(&self, slot: usize, key: Hotkey) -> bool {
        self.keys
            .iter()
            .enumerate()
            .any(|(i, k)| i != slot && *k == Some(key))
    }
    /// The next length in the list.
    pub fn configure(&self, command: &mut Command, clip: Hotkey, exe: &str) {
        let keys: Vec<_> = ACTIONS
            .iter()
            .zip(self.keys)
            .filter_map(|((_, name, _), key)| {
                let key = key.filter(|k| *k != clip)?;
                Some(format!("{name}={}", key.0))
            })
            .collect();
        command
            .env("VESPER_KEYS", keys.join(","))
            .env("VESPER_SHORT", self.short.to_string())
            .env("VESPER_PAD", self.pad.to_string())
            .env("VESPER_CHIME", if self.chime { "1" } else { "0" })
            .env("VESPER_NOTICE", if self.notice { "1" } else { "0" })
            .env("VESPER_NO_OVERLAP", if self.fresh { "1" } else { "0" })
            .env("VESPER_LEAD", if self.lead { "1" } else { "0" })
            .env("VESPER_INPUTS", if self.inputs { "1" } else { "0" })
            .env("VESPER_WEBCAM", &self.webcam)
            .env("VESPER_LIGHT", if self.light { "1" } else { "0" })
            .env("VESPER_GAME", game(exe))
            .env("VESPER_NOTES", super::details::notes_file());
    }
}

/// A readable game name from its program file.
pub fn game(exe: &str) -> String {
    let stem = exe.rsplit_once('.').map_or(exe, |(stem, _)| stem);
    let low = stem.to_lowercase();
    for (start, name) in [
        ("rocketleague", "Rocket League"),
        ("rainbowsix", "Rainbow Six Siege"),
        ("valorant", "VALORANT"),
        ("cs2", "Counter-Strike 2"),
        ("fortniteclient", "Fortnite"),
        ("r5apex", "Apex Legends"),
        ("gta5", "Grand Theft Auto V"),
        ("league of legends", "League of Legends"),
        ("overwatch", "Overwatch"),
        ("robloxplayer", "Roblox"),
        ("javaw", "Minecraft"),
        ("minecraft", "Minecraft"),
        ("dota2", "Dota 2"),
        ("eldenring", "Elden Ring"),
        ("cod", "Call of Duty"),
        ("modernwarfare", "Call of Duty"),
        ("blackops", "Call of Duty"),
        ("pal", "Palworld"),
        ("marvel", "Marvel Rivals"),
        ("discovery", "THE FINALS"),
        ("tslgame", "PUBG"),
        ("escapefromtarkov", "Escape from Tarkov"),
        ("rustclient", "Rust"),
        ("deadbydaylight", "Dead by Daylight"),
        ("helldivers2", "HELLDIVERS 2"),
        ("sotgame", "Sea of Thieves"),
        ("cyberpunk2077", "Cyberpunk 2077"),
        ("witcher3", "The Witcher 3"),
        ("rdr2", "Red Dead Redemption 2"),
        ("destiny2", "Destiny 2"),
        ("forzahorizon", "Forza Horizon"),
        ("bf6", "Battlefield 6"),
        ("bf2042", "Battlefield 2042"),
        ("haloinfinite", "Halo Infinite"),
        ("genshinimpact", "Genshin Impact"),
        ("fivem", "FiveM"),
        ("among us", "Among Us"),
        ("aces", "War Thunder"),
    ] {
        // Short names must match the whole word, so "Palia" is not Palworld.
        let whole = |rest: &str| start.len() > 4 || !rest.starts_with(|c: char| c.is_alphabetic());
        if low.strip_prefix(start).is_some_and(whole) {
            return name.into();
        }
    }
    let mut stem = stem;
    for end in ["-Win64-Shipping", "-WinGDK-Shipping", "_x64", "_Win64"] {
        stem = stem.strip_suffix(end).unwrap_or(stem);
    }
    let mut out = String::new();
    let mut last = ' ';
    for c in stem.chars() {
        if c == '_' || c == '-' {
            out.push(' ');
        } else {
            if c.is_uppercase() && last.is_lowercase() {
                out.push(' ');
            }
            out.push(c);
        }
        last = c;
    }
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut letters = out.chars();
    letters.next().map_or(String::new(), |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn games_get_readable_names() {
        for (exe, name) in [
            ("RocketLeague.exe", "Rocket League"),
            ("RainbowSix_DX11.exe", "Rainbow Six Siege"),
            ("HollowKnight.exe", "Hollow Knight"),
            ("Pal-Win64-Shipping.exe", "Palworld"),
            ("Palia.exe", "Palia"),
            ("cod.exe", "Call of Duty"),
            ("gta5_enhanced.exe", "Grand Theft Auto V"),
            ("balatro.exe", "Balatro"),
            ("", ""),
        ] {
            assert_eq!(game(exe), name);
        }
    }
    #[test]
    fn keys_reach_the_session_without_the_clip_key() {
        let mut extras = Extras::default();
        extras.keys[0] = Some(ACTIONS[0].2);
        extras.keys[2] = Some(Hotkey(0x77));
        assert!(extras.taken(1, ACTIONS[0].2) && !extras.taken(0, ACTIONS[0].2));
        let mut command = Command::new("x");
        extras.configure(&mut command, Hotkey(0x77), "RocketLeague.exe");
        let value = |name: &str| {
            command
                .get_envs()
                .find(|(k, _)| *k == name)
                .and_then(|(_, v)| Some(v?.to_str()?.to_owned()))
        };
        assert_eq!(value("VESPER_KEYS").unwrap(), "short=373");
        assert_eq!(value("VESPER_GAME").unwrap(), "Rocket League");
        assert_eq!(value("VESPER_SHORT").unwrap(), "15");
        extras.short = 20;
        assert_eq!(extras.short, 20);
    }
}
