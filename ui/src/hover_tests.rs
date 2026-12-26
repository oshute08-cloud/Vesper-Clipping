use super::*;

#[test]
fn library_search_and_header_keep_separate_pointer_targets() {
    for size in [
        vec2(1400., 860.),
        vec2(1040., 871.),
        vec2(1080., 1920.),
        vec2(1920., 1080.),
    ] {
        let ctx = Context::default();
        let mut app = App::new(&ctx);
        app.review = None;
        ctx.style_mut(|s| s.animation_time = 0.105);
        let scale = (size.x / 1400.).min(size.y / 860.);
        let offset = vec2(size.x * 0.5 - 700. * scale, 0.);
        let screen = |x, y| pos2(x, y) * scale + offset;
        let mut time = 0.;
        let mut draw = |app: &mut App, pos, press: Option<bool>| {
            time += 1. / 60.;
            let mut events = vec![Event::PointerMoved(pos)];
            if let Some(pressed) = press {
                events.push(Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                });
            }
            let input = RawInput {
                time: Some(time),
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                events,
                ..Default::default()
            };
            ctx.run(input, |ctx| app.draw(ctx))
        };
        let library = screen(571., 40.);
        draw(&mut app, library, None);
        draw(&mut app, library, Some(true));
        draw(&mut app, library, Some(false));
        assert_eq!(app.tab, 1);
        let home = screen(442., 40.);
        for _ in 0..15 {
            let out = draw(&mut app, home, None);
            assert_eq!(out.platform_output.cursor_icon, CursorIcon::PointingHand);
        }
        let search = screen(442., 118.);
        for pressed in [None, Some(true), Some(false)] {
            let out = draw(&mut app, search, pressed);
            assert_eq!(out.platform_output.cursor_icon, CursorIcon::Text);
        }
        for x in [391., 442., 493.] {
            for frame in 0..10 {
                let out = draw(&mut app, screen(x, 40.), None);
                assert_eq!(out.platform_output.cursor_icon, CursorIcon::PointingHand);
                if frame == 9 {
                    assert!(
                        out.shapes.iter().any(|item| matches!(
                            &item.shape, Shape::Rect(r)
                                if r.rect.contains(home)
                                    && (r.rect.width() - 120. * scale).abs() < 0.1
                                    && r.fill.a() > 0
                                    && r.stroke.color.a() > 0
                        )),
                        "Home hover fill and border should be visible"
                    );
                }
            }
        }
        draw(&mut app, home, Some(true));
        draw(&mut app, home, Some(false));
        assert_eq!(app.tab, 0);
    }
}

#[test]
fn populated_studio_slider_leaves_navigation_interactive() {
    let ctx = Context::default();
    let mut app = App::new(&ctx);
    app.review = None;
    app.start -= Duration::from_secs(4);
    app.save();
    app.go(3);
    ctx.style_mut(|s| s.animation_time = 0.);
    for x in [442., 571., 700., 829., 958.] {
        let mut input = RawInput {
            screen_rect: Some(rect(0., 0., 1400., 860.)),
            events: vec![Event::PointerMoved(pos2(x, 40.))],
            ..Default::default()
        };
        for frame in 0..3 {
            let out = ctx.run(input.take(), |ctx| app.draw(ctx));
            if frame > 0 {
                assert_eq!(out.platform_output.cursor_icon, CursorIcon::PointingHand);
            }
        }
    }
}
