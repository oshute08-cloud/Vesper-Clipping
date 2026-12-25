//! Menus that grow out of the control that opened them and fold back into it.
use super::*;

/// Seconds until a panel has settled, and until it is gone again.
const OPENING: f32 = 0.38;
const CLOSING: f32 = 0.17;
const ROW: f32 = 40.;
const MOST: usize = 10;

/// A soft spring from 0 to 1 which overshoots by about one percent.
pub fn spring(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    if t >= 1. {
        return 1.;
    }
    let (damp, turn) = (8.2, 5.6);
    1. - (-damp * t).exp() * ((turn * t).cos() + damp / turn * (turn * t).sin())
}
pub fn between(a: Rect, b: Rect, p: f32) -> Rect {
    Rect::from_min_max(a.min + (b.min - a.min) * p, a.max + (b.max - a.max) * p)
}

#[derive(Clone, Copy)]
struct State {
    from: Rect,
    open: bool,
    at: f64,
    /// How far it was open when the last change began.
    held: f32,
    scroll: f32,
}
impl State {
    fn amount(&self, now: f64, still: bool) -> f32 {
        let goal = f32::from(u8::from(self.open));
        if still {
            return goal;
        }
        let t = (now - self.at) as f32;
        if self.open {
            lerp(self.held..=1., spring(t / OPENING))
        } else {
            self.held * (1. - (t / CLOSING).clamp(0., 1.)).powi(2)
        }
    }
}
pub struct Choice {
    pub label: String,
    /// Shown muted at the right.
    pub note: String,
    pub on: bool,
}
impl Choice {
    pub fn new(label: impl Into<String>, note: impl Into<String>, on: bool) -> Self {
        Self {
            label: label.into(),
            note: note.into(),
            on,
        }
    }
}

fn still(ctx: &Context) -> bool {
    ctx.style().animation_time == 0. || optics::Frame::get(ctx).light
}
fn change(ctx: &Context, id: Id, open: bool, from: Option<Rect>) {
    let now = ctx.input(|i| i.time);
    let held = ctx
        .data(|d| d.get_temp::<State>(id))
        .map_or(0., |s| s.amount(now, still(ctx)));
    ctx.data_mut(|d| {
        let old = d.get_temp::<State>(id);
        if let Some(from) = from.or(old.map(|s| s.from)) {
            let scroll = old.filter(|_| held > 0.).map_or(0., |s| s.scroll);
            d.insert_temp(
                id,
                State {
                    from,
                    open,
                    at: now,
                    held,
                    scroll,
                },
            );
        }
    });
    ctx.request_repaint();
}
/// Open the menu `id` from a control, or close it again.
pub fn toggle(ctx: &Context, id: Id, from: Rect) {
    let open = ctx
        .data(|d| d.get_temp::<State>(id))
        .is_some_and(|s| s.open);
    change(ctx, id, !open, Some(from));
}

/// Draw the menu `id` over the page, if it is open. Call this every frame.
/// Returns the choice that was just picked.
pub fn menu(ui: &mut Ui, id: Id, width: f32, choices: &[Choice]) -> Option<usize> {
    let ctx = ui.ctx().clone();
    let mut state = ctx.data(|d| d.get_temp::<State>(id))?;
    let now = ctx.input(|i| i.time);
    let still = still(&ctx);
    let amount = state.amount(now, still);
    if !state.open && amount <= 0.002 {
        ctx.data_mut(|d| d.remove::<State>(id));
        return None;
    }
    if !still && ((now - state.at) as f32) < OPENING {
        ctx.request_repaint();
    }
    let page = ui.max_rect().shrink(8.);
    let count = choices.len().clamp(1, MOST);
    let size = vec2(width.max(state.from.width()), count as f32 * ROW + 16.);
    // Stay on the side of the page that the control is on.
    let left = if state.from.center().x > page.center().x {
        state.from.right() - size.x
    } else {
        state.from.left()
    };
    let corner = pos2(
        left.min(page.right() - size.x).max(page.left()),
        state.from.top().min(page.bottom() - size.y).max(page.top()),
    );
    let goal = Rect::from_min_size(corner, size);
    let now_at = between(state.from, goal, amount);

    let layer = LayerId::new(Order::Foreground, id.with("bloom"));
    let base = ctx
        .layer_transform_to_global(ui.layer_id())
        .unwrap_or_default();
    ctx.set_transform_layer(layer, base);
    let mut top = ui.new_child(
        UiBuilder::new()
            .id_salt(id)
            .layer_id(layer)
            .max_rect(ui.max_rect()),
    );
    top.set_clip_rect(ui.max_rect());
    if state.open {
        // A press anywhere else only closes the menu.
        let away = top.interact(ui.max_rect(), id.with("away"), Sense::click());
        if away.clicked() || ctx.input(|i| i.key_pressed(Key::Escape)) {
            change(&ctx, id, false, None);
        }
    }
    let radius = lerp(state.from.height() * 0.5..=20., amount.clamp(0., 1.)) as u8;
    top.set_opacity((amount * 5.).clamp(0., 1.));
    surface(&top, now_at, radius, Surface::Panel);
    let shown = ((amount - 0.35) / 0.65).clamp(0., 1.);
    top.set_clip_rect(now_at.shrink(4.));

    let over = ctx
        .pointer_hover_pos()
        .map(|p| base.inverse() * p)
        .is_some_and(|p| goal.contains(p));
    let extent = (choices.len() as f32 - count as f32) * ROW;
    if over && state.open {
        let wheel = ctx.input_mut(|i| std::mem::take(&mut i.smooth_scroll_delta.y));
        let scroll = (state.scroll - wheel / base.scaling).clamp(0., extent.max(0.));
        if scroll != state.scroll {
            state.scroll = scroll;
            ctx.data_mut(|d| d.insert_temp(id, state));
        }
    }
    let place = |i: usize| {
        rect(
            goal.left() + 8.,
            goal.top() + 8. + i as f32 * ROW - state.scroll,
            goal.width() - 16.,
            ROW,
        )
    };
    let rows = |i: usize| place(i).intersects(goal.shrink(2.));
    let mut hits = vec![];
    for (i, choice) in choices.iter().enumerate().filter(|(i, _)| rows(*i)) {
        let hit = top.interact(place(i), id.with(i), Sense::click());
        hit.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, &choice.label));
        hits.push((i, hit.on_hover_cursor(CursorIcon::PointingHand)));
    }
    // One highlight glides between the rows instead of blinking.
    let under = hits.iter().find(|(_, r)| r.hovered() || r.has_focus());
    let lit = tween(&top, id.with("lit"), under.is_some());
    if let Some((i, _)) = under {
        ctx.data_mut(|d| d.insert_temp(id.with("row"), *i));
    }
    if let Some(i) = ctx.data(|d| d.get_temp::<usize>(id.with("row"))) {
        let y = i as f32 * ROW;
        let y = if still || lit < 0.05 {
            ctx.animate_value_with_time(id.with("glide"), y, 0.)
        } else {
            ctx.animate_value_with_time(id.with("glide"), y, 0.11)
        };
        let r = place(0).translate(vec2(0., y));
        top.painter()
            .rect_filled(r, 14, Color32::from_white_alpha((22. * lit * shown) as u8));
    }
    let mut picked = None;
    for (i, hit) in &hits {
        let choice = &choices[*i];
        // Later rows arrive a moment after earlier ones.
        let step = (i.saturating_sub((state.scroll / ROW) as usize) as f32 * 0.05).min(0.4);
        let seen = ((shown - step) / (1. - step)).clamp(0., 1.);
        let r = place(*i).translate(vec2(0., -9. * (1. - seen)));
        let ink = |c: Color32| c.gamma_multiply(seen);
        let p = top.painter();
        if choice.on {
            let c = r.left_center() + vec2(18., 0.);
            p.line(
                vec![c + vec2(-5., 0.), c + vec2(-1.5, 4.), c + vec2(5.5, -4.5)],
                Stroke::new(1.8_f32, ink(WHITE)),
            );
        }
        let color = if choice.on || hit.hovered() {
            WHITE
        } else {
            Color32::from_gray(214)
        };
        text(
            &top,
            r.left() + 36.,
            r.center().y,
            short(&choice.label, ((r.width() - 84.) / 8.6) as usize),
            17.,
            ink(color),
        );
        right(
            &top,
            r.right() - 14.,
            r.center().y,
            &choice.note,
            15.,
            ink(MUTED),
        );
        if hit.clicked() && state.open {
            picked = Some(*i);
        }
    }
    if extent > 0. {
        let track = goal.height() - 28.;
        let size = track * count as f32 / choices.len() as f32;
        let y = goal.top() + 14. + (track - size) * state.scroll / extent;
        top.painter().rect_filled(
            rect(goal.right() - 8., y, 3., size),
            1,
            Color32::from_white_alpha((70. * shown) as u8),
        );
    }
    if picked.is_some() {
        change(&ctx, id, false, None);
    }
    picked
}
fn short(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.into()
    } else {
        s.chars().take(n.saturating_sub(1)).collect::<String>() + "…"
    }
}

/// A button that shows the current choice and opens its menu.
pub fn picker(
    ui: &mut Ui,
    r: Rect,
    label: &str,
    lit: bool,
    width: f32,
    choices: &[Choice],
) -> Option<usize> {
    let id = ui.id().with(("picker", r.min.x as i32, r.min.y as i32));
    let long = ((r.width() - 48.) / 8.6) as usize;
    if button(ui, r, format!("{}    ", short(label, long)), lit) {
        toggle(ui.ctx(), id, r);
    }
    let c = r.right_center() - vec2(20., 0.);
    ui.painter().line(
        vec![c + vec2(-4.5, -2.), c + vec2(0., 2.5), c + vec2(4.5, -2.)],
        Stroke::new(1.6_f32, MUTED),
    );
    menu(ui, id, width, choices)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn springs_start_end_and_barely_overshoot() {
        assert!(spring(0.).abs() < 1e-6 && spring(1.) == 1.);
        let peak = (0..100).map(|i| spring(i as f32 / 100.)).fold(0., f32::max);
        assert!(peak > 1. && peak < 1.03, "{peak}");
        assert!((spring(0.999) - 1.).abs() < 0.01);
    }
    #[test]
    fn a_choice_is_picked_once_and_the_menu_folds_away() {
        let ctx = Context::default();
        ctx.style_mut(|s| s.animation_time = 0.);
        let from = rect(600., 100., 200., 40.);
        let frame = |events: Vec<Event>| {
            let mut picked = None;
            let input = RawInput {
                screen_rect: Some(rect(0., 0., 1400., 860.)),
                events,
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                    let list: Vec<_> = (0..14)
                        .map(|i| Choice::new(format!("Game {i}"), "", i == 0))
                        .collect();
                    picked = picker(ui, from, "All", false, 240., &list);
                });
            });
            picked
        };
        let press = |at: Pos2, pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let click = |at: Pos2| {
            frame(vec![Event::PointerMoved(at)]);
            frame(vec![press(at, true)]);
            let picked = frame(vec![press(at, false)]);
            frame(vec![]);
            picked
        };
        assert_eq!(click(pos2(700., 120.)), None);
        // The menu lies over its button. The third row starts 88 points down.
        assert_eq!(click(pos2(700., 210.)), Some(2));
        assert_eq!(click(pos2(700., 210.)), None);
        click(pos2(700., 120.));
        assert_eq!(click(pos2(200., 700.)), None);
        assert_eq!(click(pos2(700., 210.)), None);
    }
}
