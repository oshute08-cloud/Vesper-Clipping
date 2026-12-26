//! Numbers beside the sliders, which can be typed too.
use super::*;
use eframe::egui::text::{CCursor, CCursorRange};
use std::ops::RangeInclusive;

/// Where a slider with these steps rests for this value. A typed value can lie
/// between two steps, and the slider must not take that for a change.
pub(super) fn rest(at: f32, start: f32, step: f64) -> f32 {
    let (at, start) = (f64::from(at), f64::from(start));
    (start + ((at - start) / step).round() * step) as f32
}
fn shown(at: f32, step: f64) -> String {
    if step < 1. {
        format!("{at:.1}")
    } else {
        format!("{at:.0}")
    }
}
/// What was typed, but never more or less than the slider allows.
fn understood(words: &str, range: &RangeInclusive<f32>, step: f64) -> Option<f32> {
    let words = words.trim().trim_end_matches('%').trim_end();
    let value: f32 = words.replace(',', ".").parse().ok()?;
    let fine = if step < 1. { 10. } else { 1. };
    (value.is_finite()).then(|| ((value * fine).round() / fine).clamp(*range.start(), *range.end()))
}
/// Whether a value was typed since the last call.
pub(super) fn entered(ctx: &Context) -> bool {
    let id = Id::new("value-typed");
    ctx.data_mut(|d| d.remove_temp::<bool>(id)).is_some()
}
/// The number of a slider. A click lets the user type another one. Enter or a
/// click elsewhere takes it, and Escape keeps the old one.
pub(super) fn number(
    ui: &mut Ui,
    (name, unit): (&str, &str),
    r: Rect,
    at: f32,
    range: &RangeInclusive<f32>,
    step: f64,
) -> Option<f32> {
    let id = ui.id().with(("typed", name));
    let field = id.with("field");
    let ctx = ui.ctx().clone();
    if let Some(mut words) = ctx.data(|d| d.get_temp::<String>(id)) {
        surface(ui, r, 9, Surface::Well);
        let entry = ui.put(
            r,
            TextEdit::singleline(&mut words)
                .id(field)
                .frame(false)
                .char_limit(8)
                .margin(Margin::symmetric(4, 3))
                .horizontal_align(Align::RIGHT)
                .vertical_align(Align::Center)
                .font(FontId::proportional(15.)),
        );
        if entry.has_focus() {
            ctx.data_mut(|d| d.insert_temp(id, words));
            return None;
        }
        ctx.data_mut(|d| d.remove::<String>(id));
        ctx.request_repaint();
        if !entry.lost_focus() || ctx.input(|i| i.key_pressed(Key::Escape)) {
            return None;
        }
        let value = understood(&words, range, step).filter(|v| *v != at)?;
        ctx.data_mut(|d| d.insert_temp(Id::new("value-typed"), true));
        return Some(value);
    }
    let words = shown(at, step);
    let hit = interaction(ui, r, &format!("Type a value for {name}"))
        .on_hover_cursor(CursorIcon::Text)
        .on_hover_text(format!(
            "Click to type, from {} to {}",
            shown(*range.start(), step),
            shown(*range.end(), step)
        ));
    let over = tween(ui, id.with("over"), hit.hovered() || hit.has_focus());
    ui.painter()
        .rect_filled(r, 9, Color32::from_white_alpha((26. * over) as u8));
    right(
        ui,
        r.right() - 4.,
        r.center().y,
        format!("{words}{unit}"),
        15.,
        WHITE,
    );
    if hit.clicked() {
        // All of it is selected, so typing replaces it.
        let mut state = eframe::egui::text_edit::TextEditState::default();
        let all = CCursorRange::two(CCursor::new(0), CCursor::new(words.chars().count()));
        state.cursor.set_char_range(Some(all));
        state.store(&ctx, field);
        ctx.data_mut(|d| d.insert_temp(id, words));
        ctx.memory_mut(|m| m.request_focus(field));
        ctx.request_repaint();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn typed_values_stay_within_the_slider() {
        let read = |words: &str| understood(words, &(25.0..=200.), 5.);
        assert_eq!(read("137"), Some(137.));
        assert_eq!(read(" 90 % "), Some(90.));
        assert_eq!(read("9999"), Some(200.));
        assert_eq!(read("-4"), Some(25.));
        assert_eq!(read("99.6"), Some(100.));
        for wrong in ["", "fast", "nan", "inf", "1e99", "1 2"] {
            assert_eq!(read(wrong), None, "{wrong}");
        }
        assert_eq!(understood("1,26", &(0.0..=10.), 0.1), Some(1.3));
    }
    #[test]
    fn a_number_is_typed_with_the_keyboard() {
        let ctx = Context::default();
        let r = rect(100., 100., 44., 26.);
        let mut value = 50_f32;
        let frame = |value: &mut f32, events: Vec<Event>| {
            let input = RawInput {
                events,
                screen_rect: Some(rect(0., 0., 400., 300.)),
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    // Between two steps of the slider, which must not move it.
                    let mut mark = rest(*value, 0., 5.);
                    let bar = Slider::new(&mut mark, 0.0..=100.).step_by(5.);
                    assert!(!ui.put(rect(0., 0., 90., 26.), bar).changed());
                    if let Some(v) = number(ui, ("Test", ""), r, *value, &(0.0..=100.), 5.) {
                        *value = v;
                    }
                });
            });
        };
        let press = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let key = |key| Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        for (words, last, wanted) in [
            ("37", Key::Enter, 37.),
            ("640", Key::Enter, 100.),
            ("12", Key::Escape, 100.),
            ("x", Key::Enter, 100.),
        ] {
            frame(&mut value, vec![Event::PointerMoved(r.center())]);
            frame(&mut value, vec![press(r.center(), true)]);
            frame(&mut value, vec![press(r.center(), false)]);
            frame(&mut value, vec![]);
            frame(&mut value, vec![Event::Text(words.into())]);
            frame(&mut value, vec![key(last)]);
            frame(&mut value, vec![]);
            assert_eq!(value, wanted, "{words}");
        }
    }
}
