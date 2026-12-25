use super::*;
use std::{os::windows::process::CommandExt, process::Command, thread};

#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
struct Input {
    id: String,
    name: String,
}

#[derive(Default, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct Mix {
    input: Option<Input>,
    // None preserves the automatic balance beside a game.
    #[serde(deserialize_with = "per_track")]
    gains: [Option<u16>; TRACKS.len()],
}

impl Mix {
    pub fn load() -> Self {
        library::read::<Self>(&library::settings().join("mix.json"))
            .filter(|m| {
                m.gains.iter().flatten().all(|v| *v <= 200)
                    && m.input
                        .as_ref()
                        .is_none_or(|d| !d.id.is_empty() && !d.id.contains('\0'))
            })
            .unwrap_or_default()
    }

    pub fn configure(&self, cmd: &mut Command) {
        cmd.env_remove("VESPER_MIC_ID").env_remove("VESPER_MIX");
        if let Some(input) = &self.input {
            cmd.env("VESPER_MIC_ID", &input.id);
        }
        cmd.env(
            "VESPER_MIX",
            self.gains
                .map(|n| n.map_or_else(|| "auto".into(), |v| v.to_string()))
                .join(","),
        );
    }
}

fn devices() -> Option<Vec<Input>> {
    let output = Command::new(recorder::root().join("target/release/audio.exe"))
        .creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
        .arg("--inputs")
        .output()
        .ok()?;
    if !output.status.success() || output.stdout.len() % 2 != 0 {
        return None;
    }
    let words = output
        .stdout
        .as_chunks::<2>()
        .0
        .iter()
        .map(|v| u16::from_le_bytes(*v))
        .collect::<Vec<_>>();
    let data = String::from_utf16(&words).ok()?;
    let mut parts = data.split_terminator('\0');
    let mut result = Vec::new();
    while let Some(id) = parts.next() {
        result.push(Input {
            id: id.into(),
            name: parts.next()?.into(),
        });
    }
    Some(result)
}

#[derive(Default)]
pub(super) struct Editor {
    pub open: bool,
    dirty: bool,
    pending: Option<thread::JoinHandle<Option<Vec<Input>>>>,
    inputs: Option<Vec<Input>>,
}

impl Editor {
    pub fn refresh(&mut self) {
        self.open = true;
        if self.pending.is_none() {
            self.pending = Some(thread::spawn(devices));
        }
    }

    pub fn show(&mut self, ui: &mut Ui, area: Rect, mix: &mut Mix, game: bool) -> bool {
        if let Some(worker) = &self.pending {
            if worker.is_finished() {
                self.inputs = self.pending.take().unwrap().join().ok().flatten();
            } else {
                ui.ctx().request_repaint_after(Duration::from_millis(100));
            }
        }
        let old = mix.clone();
        let mut dragging = false;
        let x = area.left() + 24.;
        let end = area.right() - 24.;
        let y = area.top() + 22.;
        let ui = &mut bloom::unfold(ui, "mixer", area);
        text(ui, x, y + 20., "Audio mixer", 24., WHITE);
        if button(ui, rect(end - 126., y, 126., 40.), "Done", true) {
            self.open = false;
        }
        if button(ui, rect(end - 278., y, 140., 40.), "Refresh", false) {
            self.refresh();
        }
        let label = mix.input.as_ref().map_or("Windows default", |d| &d.name);
        text(ui, x, y + 82., "Microphone", 18., MUTED);
        if button(
            ui,
            rect(x + 150., y + 60., end - x - 150., 44.),
            format!("{}    ›", recorder::short(label, 48)),
            false,
        ) && self.pending.is_none()
        {
            let devices = self.inputs.as_deref().unwrap_or_default();
            let next = match &mix.input {
                None => devices.first(),
                Some(current) => devices
                    .iter()
                    .position(|d| d.id == current.id)
                    .and_then(|i| devices.get(i + 1)),
            };
            mix.input = next.cloned();
        }
        let (hint, color) = if self.pending.is_some() {
            ("Finding microphones…", MUTED)
        } else if self.inputs.is_none() {
            (
                "Cannot list inputs. Check the audio helper and refresh.",
                Color32::LIGHT_RED,
            )
        } else if let Some(d) = &mix.input
            && !self.inputs.as_ref().unwrap().iter().any(|v| v.id == d.id)
        {
            (
                "Selected input offline. Vesper will wait for this microphone.",
                Color32::LIGHT_RED,
            )
        } else if self.inputs.as_ref().unwrap().is_empty() {
            ("No active recording inputs found.", Color32::LIGHT_RED)
        } else {
            (
                "Click to cycle inputs. Enable Mic below to record it.",
                MUTED,
            )
        };
        text(ui, x, y + 130., hint, 17., color);
        for (i, name) in TRACKS.iter().enumerate() {
            let top = y + 153. + i as f32 * 46.;
            let gain = &mut mix.gains[i];
            let value = gain.unwrap_or(if game && i >= 2 { 50 } else { 100 });
            text(ui, x, top + 20., *name, 19., WHITE);
            let track = rect(x + 120., top + 5., end - x - 412., 30.);
            let response = ui
                .interact(track, ui.id().with(("mix", i)), Sense::click_and_drag())
                .on_hover_cursor(CursorIcon::PointingHand);
            if response.is_pointer_button_down_on()
                && let Some(pos) = response.interact_pointer_pos()
            {
                dragging = true;
                *gain = Some(
                    (((pos.x - track.left()) / track.width()).clamp(0., 1.) * 40.).round() as u16
                        * 5,
                );
            }
            let center = track.center().y;
            let fill = track.width() * value as f32 / 200.;
            ui.painter()
                .rect_filled(rect(track.left(), center - 2., track.width(), 4.), 2, LINE);
            ui.painter()
                .rect_filled(rect(track.left(), center - 2., fill, 4.), 2, WHITE);
            ui.painter()
                .circle_filled(pos2(track.left() + fill, center), 7., WHITE);
            if button(ui, rect(end - 266., top, 42., 40.), "−", false) {
                *gain = Some(value.saturating_sub(5));
            }
            right(ui, end - 143., top + 20., format!("{value}%"), 18., WHITE);
            if button(ui, rect(end - 127., top, 42., 40.), "+", false) {
                *gain = Some((value + 5).min(200));
            }
            if button(ui, rect(end - 76., top, 76., 40.), "Auto", gain.is_none()) {
                *gain = None;
            }
        }
        text(
            ui,
            x,
            y + 345.,
            "Levels affect Mix in new clips. Separate tracks keep their original volume.",
            17.,
            MUTED,
        );
        self.dirty |= old != *mix;
        if self.dirty && !dragging {
            self.dirty = false;
            return library::store(&library::settings().join("mix.json"), mix).is_ok();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn levels_from_before_media_keep_the_microphone() {
        let old = r#"{"input":{"id":"a","name":"Desk mic"},"gains":[80,null,40]}"#;
        let mix: Mix = serde_json::from_str(old).unwrap();
        assert_eq!(mix.gains, [Some(80), None, Some(40), None]);
        assert_eq!(mix.input.unwrap().name, "Desk mic");
    }
}
