//! Remembers what was pressed during capture, for the input overlay. It only
//! looks at the keys which the overlay shows, and only while the game is in
//! front: nothing that is typed anywhere else is ever read or kept.
use super::*;
use crate::inputs::{self, KEYS, NOTHING, PAD, Step, Track};
use std::collections::VecDeque;
use windows_sys::Win32::{
    Foundation::ERROR_SUCCESS,
    UI::{
        Input::{KeyboardAndMouse::*, XboxController::*},
        WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId},
    },
};

const LOOK: Duration = Duration::from_millis(8);
/// Asking for a controller that is not there takes Windows much longer.
const SEARCH: Duration = Duration::from_secs(3);
/// The device in use must rest this long before another one is shown.
const REST: Duration = Duration::from_millis(300);
/// The longest replay is two minutes. A save can wait behind another one.
const KEEP: i64 = 300;

/// What the devices say at one moment.
#[derive(Clone, Copy, Default)]
struct Seen {
    keys: u32,
    buttons: u32,
    axes: [i8; 6],
}
impl Seen {
    fn busy(&self, who: u8) -> bool {
        match who {
            PAD => self.buttons != 0 || self.axes != [0; 6],
            _ => self.keys != 0,
        }
    }
}
/// Decides which device to show.
struct Choice {
    who: u8,
    since: Instant,
}
impl Choice {
    fn next(&mut self, seen: &Seen, now: Instant) -> u8 {
        let other = if self.who == PAD { KEYS } else { PAD };
        if seen.busy(self.who) {
            self.since = now;
        } else if seen.busy(other) && now - self.since >= REST {
            (self.who, self.since) = (other, now);
        }
        self.who
    }
}

/// Holds the steps of the last minutes, with their times in ticks.
#[derive(Default)]
pub struct Pressed(Mutex<VecDeque<(i64, Step)>>);
impl Pressed {
    /// Look at the devices until `done`. `game` gives the process of the game,
    /// or zero while there is none.
    pub fn watch(&self, done: &session::Gate, game: impl Fn() -> u32) {
        let codes: Vec<u32> = codes();
        let mut choice = Choice {
            who: KEYS,
            since: Instant::now(),
        };
        let mut pads = Pads::default();
        while !done.wait(LOOK) {
            let mut step = Step::default();
            if in_front(game()) {
                let (buttons, axes) = pads.look();
                let seen = Seen {
                    keys: held(&codes),
                    buttons,
                    axes,
                };
                step.who = choice.next(&seen, Instant::now());
                if step.who == PAD {
                    (step.held, step.axes) = (seen.buttons, seen.axes);
                } else {
                    step.held = seen.keys;
                }
            }
            self.add(ticks(), step);
        }
    }
    fn add(&self, at: i64, step: Step) {
        let mut steps = self.0.lock().unwrap();
        if steps
            .back()
            .map_or(step.who == NOTHING, |(_, s)| *s == step)
        {
            return;
        }
        steps.push_back((at, step));
        let old = at - KEEP * frequency();
        // The newest old one still says what was held after it.
        while steps.get(1).is_some_and(|(t, _)| *t < old) {
            steps.pop_front();
        }
    }
    /// What was pressed between two times, in ticks.
    fn between(&self, clip: &Path, from: i64, to: i64) -> Track {
        let steps = self.0.lock().unwrap();
        let after = |at: i64| {
            let passed = i128::from(at - from) * 1000;
            passed.div_euclid(i128::from(frequency())) as i64
        };
        let all = Track {
            clip: clip.into(),
            steps: (steps.iter())
                .map(|(at, step)| Step {
                    at: after(*at),
                    ..*step
                })
                .collect(),
        };
        let mut part = Track {
            clip: clip.into(),
            steps: vec![],
        };
        part.append(&all, [0, after(to)], 0);
        part
    }
    /// Keep the inputs of a saved clip. The clip is already safe, so a
    /// failure here is not reported.
    pub fn save(&self, notes: &Path, clip: &Path, from: i64, to: i64) {
        if let Some(file) = inputs::file(notes, clip) {
            let _ = self.between(clip, from, to).store(&file);
        }
    }
}

fn in_front(process: u32) -> bool {
    let mut owner = 0;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut owner) };
    process != 0 && owner == process
}
/// Windows' numbers for the keys and buttons, in the order of their bits.
fn codes() -> Vec<u32> {
    let keys = inputs::BOARD.iter().map(|k| inputs::code(k.0));
    let mouse = [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON, VK_XBUTTON1, VK_XBUTTON2];
    keys.chain(mouse.map(u32::from)).collect()
}
fn held(codes: &[u32]) -> u32 {
    let down = |code: u32| unsafe { GetAsyncKeyState(code as i32) } < 0;
    (codes.iter().enumerate())
        .filter(|(_, code)| **code != 0 && down(**code))
        .fold(0, |all, (bit, _)| all | 1 << bit)
}

/// The controllers that are there.
#[derive(Default)]
struct Pads {
    here: [bool; 4],
    search: Option<Instant>,
}
impl Pads {
    /// The first controller that is being used.
    fn look(&mut self) -> (u32, [i8; 6]) {
        let all = self.search.is_none_or(|at| at.elapsed() >= SEARCH);
        if all {
            self.search = Some(Instant::now());
        }
        let mut found = (0, [0; 6]);
        for (i, here) in self.here.iter_mut().enumerate() {
            if !*here && !all {
                continue;
            }
            let mut state: XINPUT_STATE = unsafe { std::mem::zeroed() };
            *here = unsafe { XInputGetState(i as u32, &mut state) } == ERROR_SUCCESS;
            if *here && found == (0, [0; 6]) {
                found = read(&state.Gamepad);
            }
        }
        found
    }
}
/// Small movements around the middle are only wear. Steps of four percent
/// keep a resting thumb from filling the list.
fn read(pad: &XINPUT_GAMEPAD) -> (u32, [i8; 6]) {
    let trigger = |v: u8| {
        if v < 24 {
            0
        } else {
            (u32::from(v) * 25 / 255 * 4) as i8
        }
    };
    let stick = |x: i16, y: i16| {
        let (x, y) = (f32::from(x) / 32767., f32::from(y) / 32767.);
        let far = x.hypot(y);
        let part = ((far - 0.2) / 0.8).clamp(0., 1.) / far.max(0.001);
        [x, y].map(|v| ((v * part * 25.).round() * 4.).clamp(-100., 100.) as i8)
    };
    let ([lx, ly], [rx, ry]) = (
        stick(pad.sThumbLX, pad.sThumbLY),
        stick(pad.sThumbRX, pad.sThumbRY),
    );
    let triggers = [pad.bLeftTrigger, pad.bRightTrigger].map(trigger);
    (
        u32::from(pad.wButtons),
        [triggers[0], triggers[1], lx, ly, rx, ry],
    )
}

/// Remove the inputs of clips that have been gone for a month. A drive that
/// is not connected says nothing about its clips.
pub fn tidy(notes: &Path) {
    let old = Duration::from_secs(30 * 86400);
    for entry in fs::read_dir(inputs::folder(notes))
        .into_iter()
        .flatten()
        .flatten()
    {
        let aged = (entry.metadata().and_then(|m| m.modified()))
            .is_ok_and(|t| t.elapsed().is_ok_and(|a| a > old));
        let path = entry.path();
        if !aged || path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let clip = Track::open(&path).map(|t| t.clip);
        if clip.is_some_and(|c| !c.exists() && c.parent().is_some_and(Path::is_dir)) {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn keys(held: u32) -> Step {
        Step {
            who: KEYS,
            held,
            ..Step::default()
        }
    }
    #[test]
    fn the_device_in_use_is_shown() {
        let start = Instant::now();
        let mut choice = Choice {
            who: KEYS,
            since: start,
        };
        let at = |ms: u64| start + Duration::from_millis(ms);
        let (typing, playing) = (
            Seen {
                keys: 1,
                ..Seen::default()
            },
            Seen {
                buttons: 1,
                ..Seen::default()
            },
        );
        assert_eq!(choice.next(&typing, at(100)), KEYS);
        // Not at once, and not while both are used.
        assert_eq!(choice.next(&playing, at(200)), KEYS);
        assert_eq!(choice.next(&playing, at(400)), PAD);
        let both = Seen { keys: 1, ..playing };
        assert_eq!(choice.next(&both, at(2000)), PAD);
        assert_eq!(choice.next(&Seen::default(), at(9000)), PAD);
        assert_eq!(choice.next(&typing, at(9001)), KEYS);
    }
    #[test]
    fn sticks_rest_in_the_middle_and_reach_the_edge() {
        let mut pad: XINPUT_GAMEPAD = unsafe { std::mem::zeroed() };
        (pad.sThumbLX, pad.sThumbLY) = (4000, -3000);
        (pad.sThumbRX, pad.bLeftTrigger) = (-32768, 255);
        pad.bRightTrigger = 12;
        pad.wButtons = XINPUT_GAMEPAD_A;
        assert_eq!(read(&pad), (1 << 12, [100, 0, 0, 0, -100, 0]));
    }
    #[test]
    fn a_clip_gets_its_own_part() {
        let pressed = Pressed::default();
        let second = frequency();
        // Nothing is worth a line until a game is in front.
        pressed.add(0, Step::default());
        for (at, step) in [(10, keys(1)), (12, keys(1)), (14, keys(3)), (20, keys(0))] {
            pressed.add(at * second, step);
        }
        assert_eq!(pressed.0.lock().unwrap().len(), 3);
        let part = pressed.between(Path::new("C:/a.mp4"), 13 * second, 18 * second);
        let steps: Vec<_> = part.steps.iter().map(|s| (s.at, s.held)).collect();
        assert_eq!(steps, [(0, 1), (1000, 3)]);
        // Old ones go, but what is still held stays known.
        pressed.add((KEEP + 30) * second, keys(4));
        assert_eq!(pressed.0.lock().unwrap().len(), 2);
    }
    #[test]
    fn every_key_has_a_number() {
        let codes = codes();
        assert_eq!(codes.len(), inputs::BOARD.len() + 5);
        assert!(codes.iter().all(|c| (1..256).contains(c)), "{codes:?}");
        let mut own = codes.clone();
        own.sort_unstable();
        own.dedup();
        assert_eq!(own.len(), codes.len());
    }
    #[test]
    fn nothing_is_read_without_a_game() {
        let (pressed, done) = (Pressed::default(), session::Gate::default());
        thread::scope(|scope| {
            scope.spawn(|| pressed.watch(&done, || 0));
            thread::sleep(Duration::from_millis(80));
            done.open();
        });
        assert!(pressed.0.lock().unwrap().is_empty());
    }
    /// What a look at everything costs. Run by hand.
    #[test]
    #[ignore]
    fn cost_of_looking() {
        let (codes, mut pads) = (codes(), Pads::default());
        pads.look();
        let began = Instant::now();
        for _ in 0..2000 {
            std::hint::black_box((held(&codes), pads.look()));
        }
        println!("{:.1} us", began.elapsed().as_secs_f64() * 1e6 / 2000.);
    }
}
