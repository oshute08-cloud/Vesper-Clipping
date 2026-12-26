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
    /// Also in lab/replay_keys.h, which registers it.
    pub fn valid(self) -> bool {
        let mods = self.0 >> 8;
        let vk = self.0 as u8;
        let held = mods & 3 != 0;
        mods <= 7
            && self.reserved().is_none()
            && match vk {
                // F1 to F24, Pause, Scroll Lock and Insert.
                0x70..=0x87 | 0x13 | 0x91 | 0x2d => true,
                // Letters, numbers, signs, Page Up and Down, End, Home, Delete.
                b'0'..=b'9' | b'A'..=b'Z' | 0xba..=0xc0 | 0xdb..=0xdf | 0xe2 => held,
                0x21..=0x24 | 0x2e => held,
                _ => false,
            }
    }
    /// What this shortcut already does, for Vesper or Windows.
    fn reserved(self) -> Option<&'static str> {
        let (mods, vk) = (self.0 >> 8, self.0 as u8);
        match (mods, vk) {
            (m, 0x73) if m & 1 != 0 => Some("Alt+F4 closes the window in front."),
            (2, b'1'..=b'5') => Some("Ctrl+1 to Ctrl+5 open the pages of Vesper."),
            (0, 0x7a) => Some("F11 switches Vesper to full screen."),
            (_, 0x7b) => Some("Windows keeps F12 for itself."),
            (m, 0x2e) if m & 3 == 3 => Some("Ctrl+Alt+Delete belongs to Windows."),
            _ => None,
        }
    }

    /// The key as Windows numbers it. Signs depend on the keyboard.
    fn code(key: Key) -> Option<u8> {
        let sign = match key {
            Key::OpenBracket | Key::OpenCurlyBracket => '[',
            Key::CloseBracket | Key::CloseCurlyBracket => ']',
            Key::Semicolon | Key::Colon => ';',
            Key::Quote => '\'',
            Key::Comma => ',',
            Key::Period => '.',
            Key::Slash | Key::Questionmark => '/',
            Key::Backslash | Key::Pipe => '\\',
            Key::Minus => '-',
            Key::Equals | Key::Plus => '=',
            Key::Backtick => '`',
            Key::Insert => return Some(0x2d),
            Key::Delete => return Some(0x2e),
            Key::PageUp => return Some(0x21),
            Key::PageDown => return Some(0x22),
            Key::End => return Some(0x23),
            Key::Home => return Some(0x24),
            _ => {
                return match key.name().as_bytes() {
                    [c] if c.is_ascii_alphanumeric() => Some(*c),
                    [b'F', rest @ ..] => {
                        let n: u8 = std::str::from_utf8(rest).ok()?.parse().ok()?;
                        (1..=24).contains(&n).then_some(0x6f + n)
                    }
                    _ => None,
                };
            }
        };
        #[cfg(windows)]
        {
            use windows_sys::Win32::UI::Input::KeyboardAndMouse::VkKeyScanW;
            let found = unsafe { VkKeyScanW(sign as u16) };
            (found != -1).then_some(found as u8)
        }
        #[cfg(not(windows))]
        {
            let _ = sign;
            None
        }
    }
    fn with(vk: u8, m: Modifiers) -> Self {
        Self(
            u16::from(vk)
                | (u16::from(m.alt) << 8)
                | (u16::from(m.ctrl) << 9)
                | (u16::from(m.shift) << 10),
        )
    }
    pub fn parse(key: Key, m: Modifiers) -> Option<Self> {
        Self::choose(key, m).ok()
    }
    /// The shortcut, or why it cannot be one.
    fn choose(key: Key, m: Modifiers) -> Result<Self, &'static str> {
        const OTHER: &str = "This key is needed for other things. Try another one.";
        if m.mac_cmd || (m.command && !m.ctrl) {
            return Err("The Windows key belongs to Windows.");
        }
        let own = Self::with(Self::code(key).ok_or(OTHER)?, m);
        match own.reserved() {
            Some(why) => Err(why),
            None if own.valid() => Ok(own),
            None => Err("Hold Ctrl or Alt with it. Alone, it would go off while you type."),
        }
    }

    pub fn label(self) -> String {
        let mut s = String::new();
        for (bit, name) in [(512, "Ctrl+"), (256, "Alt+"), (1024, "Shift+")] {
            if self.0 & bit != 0 {
                s.push_str(name)
            }
        }
        let vk = self.0 as u8;
        let name = match vk {
            0x70..=0x87 => format!("F{}", vk - 0x6f),
            0x13 => "Pause".into(),
            0x91 => "Scroll Lock".into(),
            0x2d => "Insert".into(),
            0x2e => "Delete".into(),
            0x21 => "Page Up".into(),
            0x22 => "Page Down".into(),
            0x23 => "End".into(),
            0x24 => "Home".into(),
            b'0'..=b'9' | b'A'..=b'Z' => char::from(vk).into(),
            _ => sign(vk),
        };
        s + &name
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

/// What a key with a sign is labelled on this keyboard.
fn sign(vk: u8) -> String {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MAPVK_VK_TO_CHAR, MapVirtualKeyW};
        // The highest bit marks a key for accents.
        let found = unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_CHAR) } & 0xffff;
        if let Some(c) = char::from_u32(found).filter(|c| !c.is_control()) {
            return c.to_uppercase().collect();
        }
    }
    format!("Key {vk}")
}
/// Pause and Scroll Lock, which the window is not told about.
#[cfg(windows)]
fn silent_key(ctx: &Context) -> Option<Hotkey> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    if !ctx.input(|i| i.focused) {
        return None;
    }
    ctx.request_repaint_after(Duration::from_millis(40));
    let mods = ctx.input(|i| i.modifiers);
    [0x13, 0x91]
        .into_iter()
        .find(|vk| unsafe { GetAsyncKeyState(*vk) } as u16 & 0x8000 != 0)
        .map(|vk| Hotkey::with(vk as u8, mods))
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
        let away = bloom::dialog(ctx, "clip-key", |ui| {
            ui.set_width(394.);
            ui.heading(heading);
            ui.add_space(12.);
            ui.label("Use F1–F24, Insert, Pause or Scroll Lock alone.");
            ui.label("Any letter, number or sign goes with Ctrl or Alt.");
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
        if away {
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
            match Hotkey::choose(key, mods) {
                Ok(found) => next = Some(found),
                Err(why) => self.message = why.into(),
            }
        } else if let Some(found) = silent_key(ctx) {
            next = Some(found);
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
                self.message = format!("Another program uses {} already. Try another.", k.label());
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
            (Key::F13, Modifiers::NONE, "F13"),
            (Key::F24, Modifiers::SHIFT, "Shift+F24"),
            (Key::Insert, Modifiers::NONE, "Insert"),
            (Key::Home, Modifiers::ALT, "Alt+Home"),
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
        // Whatever sign this keyboard has there, it comes back the same.
        let sign = Hotkey::parse(Key::CloseBracket, Modifiers::CTRL);
        if let Some(sign) = sign {
            assert!(sign.valid() && sign.label().starts_with("Ctrl+"));
        }
        let why = |key, mods| Hotkey::choose(key, mods).unwrap_err();
        assert!(why(Key::CloseBracket, Modifiers::NONE).contains("Hold Ctrl"));
        assert!(why(Key::F11, Modifiers::NONE).contains("full screen"));
        assert!(why(Key::Num3, Modifiers::CTRL).contains("pages"));
        assert!(why(Key::Space, Modifiers::CTRL).contains("other things"));
    }
}
