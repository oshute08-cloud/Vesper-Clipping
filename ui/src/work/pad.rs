//! Saves a clip with a controller. Two buttons together, so nothing happens
//! by accident while playing. Games see the buttons too. Only looks at the
//! controllers while someone asked for it.
use super::*;
use windows_sys::Win32::{Foundation::ERROR_SUCCESS, UI::Input::XboxController::*};

/// The buttons for each choice in Settings, from one.
const PAIRS: [XINPUT_GAMEPAD_BUTTON_FLAGS; 3] = [
    XINPUT_GAMEPAD_LEFT_THUMB | XINPUT_GAMEPAD_RIGHT_THUMB,
    XINPUT_GAMEPAD_BACK | XINPUT_GAMEPAD_DPAD_DOWN,
    XINPUT_GAMEPAD_BACK | XINPUT_GAMEPAD_RIGHT_SHOULDER,
];
const LOOK: Duration = Duration::from_millis(30);
/// Asking for a controller that is not there takes Windows much longer.
const SEARCH: Duration = Duration::from_secs(3);

/// Tells once for each time both buttons are held.
#[derive(Default)]
struct Hold(bool);
impl Hold {
    fn pressed(
        &mut self,
        buttons: XINPUT_GAMEPAD_BUTTON_FLAGS,
        pair: XINPUT_GAMEPAD_BUTTON_FLAGS,
    ) -> bool {
        let both = buttons & pair == pair;
        both && !std::mem::replace(&mut self.0, both) || {
            self.0 = both;
            false
        }
    }
}
/// Watch every controller until `done`.
pub fn watch(choice: usize, done: &session::Gate, act: impl Fn()) {
    let Some(pair) = choice.checked_sub(1).and_then(|i| PAIRS.get(i)) else {
        return;
    };
    let mut holds: [Hold; 4] = Default::default();
    let mut here = [false; 4];
    let mut search = Instant::now();
    while !done.wait(if here.contains(&true) {
        LOOK
    } else {
        SEARCH / 6
    }) {
        let all = Instant::now() >= search;
        if all {
            search = Instant::now() + SEARCH;
        }
        for i in 0..4 {
            if !here[i] && !all {
                continue;
            }
            let mut state: XINPUT_STATE = unsafe { std::mem::zeroed() };
            here[i] = unsafe { XInputGetState(i as u32, &mut state) } == ERROR_SUCCESS;
            let buttons = if here[i] { state.Gamepad.wButtons } else { 0 };
            if holds[i].pressed(buttons, *pair) {
                act();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn both_buttons_count_once_until_they_are_let_go() {
        let pair = PAIRS[0];
        let mut hold = Hold::default();
        let steps = [
            (0, false),
            (XINPUT_GAMEPAD_LEFT_THUMB, false),
            (pair, true),
            (pair | XINPUT_GAMEPAD_A, false),
            (XINPUT_GAMEPAD_RIGHT_THUMB, false),
            (pair, true),
            (0, false),
        ];
        for (i, (buttons, told)) in steps.into_iter().enumerate() {
            assert_eq!(hold.pressed(buttons, pair), told, "step {i}");
        }
    }
    #[test]
    fn watching_ends_at_once_and_off_never_begins() {
        let done = session::Gate::default();
        watch(0, &done, || panic!("nobody asked"));
        thread::scope(|scope| {
            scope.spawn(|| watch(1, &done, || {}));
            thread::sleep(Duration::from_millis(60));
            done.open();
        });
    }
}
