//! A single app-drawn window surface. Keep the system controls in native
//! display units, independent of the user's content zoom.
use super::{MUTED, WHITE, interaction, tween};
use eframe::egui::{viewport::ResizeDirection, *};

pub const HEIGHT: f32 = 32.;
const WIDTH: f32 = 46.;

#[cfg(windows)]
pub fn corners(frame: &eframe::Frame, rounded: bool) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Graphics::Dwm::{
        DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DWMWCP_ROUND, DwmSetWindowAttribute,
    };
    if let Ok(handle) = frame.window_handle()
        && let RawWindowHandle::Win32(win) = handle.as_raw()
    {
        let preference = if rounded {
            DWMWCP_ROUND
        } else {
            DWMWCP_DONOTROUND
        };
        // The borrowed HWND and preference remain valid for this synchronous call.
        // Older compositors can ignore this hint without changing the resize region.
        unsafe {
            DwmSetWindowAttribute(
                win.hwnd.get() as _,
                DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                std::ptr::from_ref(&preference).cast(),
                std::mem::size_of_val(&preference) as u32,
            );
        }
    }
}

fn unit(i: &InputState) -> f32 {
    i.viewport().native_pixels_per_point.unwrap_or(1.) / i.pixels_per_point
}

pub fn content(i: &InputState) -> Rect {
    let mut rect = i.screen_rect();
    // Only a windowed native viewport has a caption. Fullscreen occupies
    // every pixel, and offscreen layouts have no window state.
    if i.viewport().fullscreen == Some(false) {
        rect.min.y += HEIGHT * unit(i);
    }
    rect
}

fn border(r: Rect, point: Pos2, edge: f32) -> Option<(ResizeDirection, CursorIcon)> {
    use ResizeDirection::*;
    if !r.contains(point) || r.shrink(edge).contains(point) {
        return None;
    }
    let left = point.x < r.left() + 2. * edge;
    let right = point.x > r.right() - 2. * edge;
    let top = point.y < r.top() + 2. * edge;
    let bottom = point.y > r.bottom() - 2. * edge;
    Some(match (left, right, top, bottom) {
        (true, _, true, _) => (NorthWest, CursorIcon::ResizeNwSe),
        (_, true, true, _) => (NorthEast, CursorIcon::ResizeNeSw),
        (true, _, _, true) => (SouthWest, CursorIcon::ResizeNeSw),
        (_, true, _, true) => (SouthEast, CursorIcon::ResizeNwSe),
        (true, _, _, _) => (West, CursorIcon::ResizeHorizontal),
        (_, true, _, _) => (East, CursorIcon::ResizeHorizontal),
        (_, _, true, _) => (North, CursorIcon::ResizeVertical),
        _ => (South, CursorIcon::ResizeVertical),
    })
}

pub fn show(ui: &Ui, content: Rect) {
    let ctx = ui.ctx();
    let window = ui.max_rect();
    if content.top() <= window.top() {
        return;
    }
    let (maximized, dip) = ctx.input(|i| (i.viewport().maximized == Some(true), unit(i)));
    let edge = if maximized { 0. } else { 4. * dip };
    let width = WIDTH * dip;
    let right = window.right() - edge;
    let caption = Rect::from_min_max(
        window.min + Vec2::splat(edge),
        pos2(right - 3. * width, content.top()),
    );
    // Keep the blank drag area out of the keyboard tab order.
    let drag = ui.interact(caption, ui.id().with("caption"), Sense::CLICK | Sense::DRAG);
    if drag.double_clicked() {
        ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
    } else if drag.drag_started_by(PointerButton::Primary) {
        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
    }
    let middle = if maximized { "Restore" } else { "Maximise" };
    for (i, label) in ["Minimise", middle, "Close to tray"]
        .into_iter()
        .enumerate()
    {
        let rect = Rect::from_min_size(
            caption.right_top() + vec2(i as f32 * width, 0.),
            vec2(width, caption.height()),
        );
        let hit = interaction(ui, rect, label);
        let hover = tween(ui, hit.id.with("light"), hit.hovered() || hit.has_focus());
        let p = ui.painter();
        let fill = if i == 2 {
            Color32::from_rgb(194, 43, 54)
        } else {
            Color32::from_white_alpha(30)
        };
        p.rect_filled(rect.shrink(dip), 5, fill.gamma_multiply(hover));
        let stroke = Stroke::new(1.35 * dip, if hover > 0. { WHITE } else { MUTED });
        let c = rect.center();
        let icon = Rect::from_center_size(c, Vec2::splat(12. * dip));
        match i {
            0 => {
                p.line_segment([icon.left_center(), icon.right_center()], stroke);
            }
            1 if maximized => {
                let shift = vec2(3., -3.) * dip;
                let front =
                    Rect::from_min_max(icon.min + vec2(0., -shift.y), icon.max - vec2(shift.x, 0.));
                let back = front.translate(shift);
                p.add(Shape::line(
                    vec![
                        pos2(back.left(), front.top()),
                        back.left_top(),
                        back.right_top(),
                        back.right_bottom(),
                        pos2(front.right(), back.bottom()),
                    ],
                    stroke,
                ));
                p.rect_stroke(front, 1, stroke, StrokeKind::Middle);
            }
            1 => {
                p.rect_stroke(icon, 1, stroke, StrokeKind::Middle);
            }
            _ => {
                p.line_segment([icon.left_top(), icon.right_bottom()], stroke);
                p.line_segment([icon.right_top(), icon.left_bottom()], stroke);
            }
        }
        if hit.clicked() {
            ctx.send_viewport_cmd(match i {
                0 => ViewportCommand::Minimized(true),
                1 => ViewportCommand::Maximized(!maximized),
                // The existing on_exit path snapshots the session for the tray.
                _ => ViewportCommand::Close,
            });
        }
    }
    if !maximized
        && let Some(point) = ctx.pointer_hover_pos()
        && let Some((direction, cursor)) = border(window, point, edge)
    {
        ctx.set_cursor_icon(cursor);
        if ctx.input(|i| i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(ViewportCommand::BeginResize(direction));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{App, density::Scale, rect};

    fn frame(
        ctx: &Context,
        app: &mut App,
        pos: Pos2,
        down: Option<bool>,
        maximized: bool,
    ) -> Vec<ViewportCommand> {
        let mut input = RawInput {
            screen_rect: Some(rect(0., 0., 1400., 892.)),
            events: vec![Event::PointerMoved(pos)],
            ..Default::default()
        };
        if let Some(pressed) = down {
            input.events.push(Event::PointerButton {
                pos,
                pressed,
                button: PointerButton::Primary,
                modifiers: Modifiers::NONE,
            });
        }
        let v = input.viewports.get_mut(&ViewportId::ROOT).unwrap();
        v.maximized = Some(maximized);
        v.fullscreen = Some(false);
        ctx.run(input, |ctx| app.draw(ctx)).viewport_output[&ViewportId::ROOT]
            .commands
            .clone()
    }

    #[test]
    fn caption_commands_work_at_half_scale_and_preserve_the_session() {
        for (x, maximized, command) in [
            (1281., false, ViewportCommand::Minimized(true)),
            (1327., false, ViewportCommand::Maximized(true)),
            (1331., true, ViewportCommand::Maximized(false)),
            (1373., false, ViewportCommand::Close),
        ] {
            let ctx = Context::default();
            let mut app = App::new(&ctx);
            app.ui_scale = Scale::Percent50;
            let pos = pos2(x, 18.);
            frame(&ctx, &mut app, pos, None, maximized);
            frame(&ctx, &mut app, pos, Some(true), maximized);
            assert!(
                frame(&ctx, &mut app, pos, Some(false), maximized).contains(&command),
                "{command:?}"
            );
            assert!(!app.quit);
        }
    }

    #[test]
    fn title_drag_double_click_and_corner_resize_are_separate() {
        let ctx = Context::default();
        let mut app = App::new(&ctx);
        let p = pos2(550., 16.);
        frame(&ctx, &mut app, p, None, false);
        for n in 0..2 {
            frame(&ctx, &mut app, p, Some(true), false);
            let out = frame(&ctx, &mut app, p, Some(false), false);
            assert_eq!(out.contains(&ViewportCommand::Maximized(true)), n == 1);
        }
        frame(&ctx, &mut app, p, Some(true), false);
        let out = frame(&ctx, &mut app, p + vec2(24., 0.), None, false);
        assert!(out.contains(&ViewportCommand::StartDrag));
        frame(&ctx, &mut app, p, Some(false), false);
        let corner = pos2(1398., 890.);
        frame(&ctx, &mut app, corner, None, false);
        let out = frame(&ctx, &mut app, corner, Some(true), false);
        assert!(out.contains(&ViewportCommand::BeginResize(ResizeDirection::SouthEast)));
        assert_eq!(app.tab, 0);
    }
}
