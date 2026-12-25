use super::*;
use std::{
    fs, io,
    path::{Path, PathBuf},
};

// Low byte is the Windows virtual key, high byte is MOD_ALT/CONTROL/SHIFT.
#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Hotkey(pub u16);

impl Default for Hotkey {
    fn default() -> Self {
        Self(0x77)
    }
}

impl Hotkey {
    #[cfg(windows)]
    pub fn available(self) -> bool {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey};
        let hwnd = std::ptr::null_mut();
        unsafe {
            if RegisterHotKey(
                hwnd,
                0x5654,
                u32::from(self.0 >> 8),
                u32::from(self.0 & 255),
            ) == 0
            {
                return false;
            }
            UnregisterHotKey(hwnd, 0x5654) != 0
        }
    }
    fn valid(self) -> bool {
        let mods = self.0 >> 8;
        let vk = self.0 as u8;
        mods <= 7
            && !(vk == 0x73 && mods & 1 != 0)
            && !(matches!(vk, b'1'..=b'5') && mods == 2)
            && (matches!(vk, 0x70..=0x79)
                || (mods & 3 != 0 && (vk.is_ascii_digit() || vk.is_ascii_uppercase())))
    }

    pub fn parse(key: Key, m: Modifiers) -> Option<Self> {
        if m.mac_cmd || (m.command && !m.ctrl) {
            return None;
        }
        let vk = match key.name().as_bytes() {
            [c] if c.is_ascii_alphanumeric() => *c,
            [b'F', b'1'..=b'9'] => 0x70 + key.name().as_bytes()[1] - b'1',
            b"F10" => 0x79,
            _ => return None,
        };
        let code = Self(
            u16::from(vk)
                | (u16::from(m.alt) << 8)
                | (u16::from(m.ctrl) << 9)
                | (u16::from(m.shift) << 10),
        );
        code.valid().then_some(code)
    }

    pub fn label(self) -> String {
        let mut s = String::new();
        for (bit, name) in [(512, "Ctrl+"), (256, "Alt+"), (1024, "Shift+")] {
            if self.0 & bit != 0 {
                s.push_str(name)
            }
        }
        let vk = self.0 as u8;
        if vk >= 0x70 {
            s.push_str(&format!("F{}", vk - 0x6f))
        } else {
            s.push(char::from(vk))
        }
        s
    }

    #[cfg(test)]
    fn path() -> io::Result<PathBuf> {
        Ok(std::env::temp_dir().join(format!("vesper-editor-{}.txt", std::process::id())))
    }
    #[cfg(not(test))]
    fn path() -> io::Result<PathBuf> {
        Ok(
            PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or(io::ErrorKind::NotFound)?)
                .join("Vesper")
                .join("clip-key.txt"),
        )
    }
    fn read(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|v| v.trim().parse().ok())
            .map(Self)
            .filter(|k| k.valid())
            .unwrap_or_default()
    }
    pub fn load() -> Self {
        Self::path().map(|p| Self::read(&p)).unwrap_or_default()
    }
    fn write(self, path: &Path) -> io::Result<()> {
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(path, self.0.to_string())
    }
}

#[derive(Default)]
pub struct Editor {
    pub open: bool,
    message: String,
    /// Zero for the clip shortcut, then the optional ones.
    slot: usize,
}

impl Editor {
    pub fn begin(&mut self) {
        self.begin_for(0);
    }
    pub fn begin_for(&mut self, slot: usize) {
        self.slot = slot;
        self.open = true;
        self.message.clear();
    }
    #[cfg(windows)]
    pub fn show(&mut self, ctx: &Context, clip: &mut Hotkey, extras: &mut extras::Extras) {
        let mut next = None;
        let mut clear = false;
        let slot = self.slot;
        let extra = slot.checked_sub(1);
        let (heading, now, usual) = match extra {
            None => ("Press a new clip shortcut", Some(*clip), Hotkey::default()),
            Some(i) => (extras::ACTIONS[i].0, extras.keys[i], extras::ACTIONS[i].2),
        };
        let modal = Modal::new(Id::new("clip-key"))
            .frame(
                Frame::popup(&ctx.style())
                    .corner_radius(18)
                    .inner_margin(24)
                    .fill(Color32::from_gray(25)),
            )
            .show(ctx, |ui| {
                ui.set_width(394.);
                ui.heading(heading);
                ui.add_space(12.);
                ui.label("Use F1–F10, or hold Ctrl or Alt with a letter or number.");
                ui.label("You can also add Shift. Press Esc to cancel.");
                ui.add_space(12.);
                let now = now.map_or("None".into(), Hotkey::label);
                ui.label(format!("Current shortcut    {now}"));
                if !self.message.is_empty() {
                    ui.colored_label(Color32::LIGHT_RED, &self.message);
                }
                ui.add_space(16.);
                ui.horizontal(|ui| {
                    let label = if slot == 0 {
                        "Reset to F8".into()
                    } else {
                        format!("Use {}", usual.label())
                    };
                    if ui.button(label).clicked() {
                        next = Some(usual);
                    }
                    if slot > 0 && ui.button("Turn off").clicked() {
                        clear = true;
                    }
                    if ui.button("Cancel").clicked() {
                        self.open = false;
                    }
                });
            });
        if modal.should_close() {
            self.open = false;
        }
        if !self.open {
            return;
        }
        if let Some((key, mods)) = ctx.input(|i| {
            i.events.iter().find_map(|event| match event {
                Event::Key {
                    key,
                    modifiers,
                    pressed: true,
                    repeat: false,
                    ..
                } => Some((*key, *modifiers)),
                _ => None,
            })
        }) {
            if key == Key::Escape {
                self.open = false;
                return;
            }
            next = Hotkey::parse(key, mods);
            if next.is_none() {
                self.message = "Unsupported or reserved shortcut. Try another.".into()
            }
        }
        if let (true, Some(i)) = (clear, extra) {
            extras.keys[i] = None;
            extras.save();
            self.open = false;
            return;
        }
        if let Some(k) = next {
            #[cfg(windows)]
            if !k.available() {
                self.message = format!("{} is unavailable. Try another shortcut.", k.label());
                return;
            }
            if extras.taken(extra.unwrap_or(usize::MAX), k) || (slot > 0 && k == *clip) {
                self.message = format!("{} already does something else.", k.label());
                return;
            }
            let saved = if let Some(i) = extra {
                extras.keys[i] = Some(k);
                extras.save()
            } else {
                Hotkey::path().and_then(|p| k.write(&p)).is_ok()
            };
            if saved {
                if slot == 0 {
                    *clip = k;
                }
                self.open = false;
            } else {
                self.message = "Could not save this shortcut on this PC.".into()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[cfg(windows)]
    #[ignore = "Requires a Windows desktop with Ctrl+Shift+F7 available"]
    fn editor_cancels_then_persists_without_triggering_save() {
        let ctx = Context::default();
        let mut app = App::new(&ctx);
        app.settings = true;
        app.start -= Duration::from_secs(6);
        let press = |app: &mut App, key, modifiers| {
            for pressed in [true, false] {
                let input = RawInput {
                    screen_rect: Some(rect(0., 0., 1400., 860.)),
                    events: vec![Event::Key {
                        key,
                        modifiers,
                        pressed,
                        repeat: false,
                        physical_key: None,
                    }],
                    modifiers,
                    ..Default::default()
                };
                let _ = ctx.run(input, |ctx| app.draw(ctx));
            }
        };
        app.recorder.editor.begin();
        press(&mut app, Key::A, Modifiers::NONE);
        assert!(app.binding());
        press(&mut app, Key::Escape, Modifiers::NONE);
        assert!(!app.binding() && app.settings);
        assert_eq!(app.shortcut(), Hotkey::default());
        app.recorder.editor.begin();
        let mods = Modifiers::CTRL | Modifiers::SHIFT;
        press(&mut app, Key::F7, mods);
        assert!(!app.binding(), "{}", app.recorder.editor.message);
        assert_eq!(Hotkey::load().label(), "Ctrl+Shift+F7");
        fs::remove_file(Hotkey::path().unwrap()).unwrap();
        press(&mut app, Key::F8, Modifiers::NONE);
        assert!(app.demo.clips.is_empty());
        press(&mut app, Key::F7, mods);
        assert_eq!(app.demo.clips.len(), 1);
    }
    #[test]
    fn shortcuts_roundtrip_and_ignore_reserved_keys() {
        let path = std::env::temp_dir().join(format!("vesper-key-{}.txt", std::process::id()));
        for (key, mods, label) in [
            (Key::F8, Modifiers::NONE, "F8"),
            (Key::F10, Modifiers::ALT, "Alt+F10"),
            (Key::K, Modifiers::CTRL | Modifiers::SHIFT, "Ctrl+Shift+K"),
            (Key::Num7, Modifiers::CTRL, "Ctrl+7"),
        ] {
            let k = Hotkey::parse(key, mods).unwrap();
            assert_eq!(k.label(), label);
            k.write(&path).unwrap();
            assert_eq!(Hotkey::read(&path), k);
        }
        fs::write(&path, "65535").unwrap();
        assert_eq!(Hotkey::read(&path), Hotkey::default());
        fs::remove_file(path).unwrap();
        for (key, mods) in [
            (Key::F11, Modifiers::NONE),
            (Key::A, Modifiers::NONE),
            (Key::F4, Modifiers::ALT),
            (Key::Num1, Modifiers::CTRL),
        ] {
            assert!(Hotkey::parse(key, mods).is_none());
        }
    }
}
