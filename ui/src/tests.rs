use super::*;
fn input(app: &mut App, ctx: &Context, size: Vec2, events: Vec<Event>) {
    let raw = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
        events,
        ..Default::default()
    };
    let _ = ctx.run(raw, |ctx| app.draw(ctx));
}
fn key(app: &mut App, ctx: &Context, size: Vec2, key: Key, modifiers: Modifiers) {
    for pressed in [true, false] {
        input(
            app,
            ctx,
            size,
            vec![Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            }],
        );
    }
}
fn click(app: &mut App, ctx: &Context, size: Vec2, x: f32, y: f32) {
    let scale = (size.x / 1400.).min(size.y / 860.);
    let pos = Pos2::ZERO + size * 0.5 + vec2(x - 700., y - 430.) * scale;
    input(app, ctx, size, vec![Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        input(
            app,
            ctx,
            size,
            vec![Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            }],
        );
    }
}
#[test]
fn review_at_display_sizes() {
    let ctx = Context::default();
    let mut a = App::new(&ctx);
    a.review = None;
    a.start -= Duration::from_secs(4);
    for physical in [vec2(1920., 1080.), vec2(2560., 1440.)] {
        for dpi in [1., 1.25, 1.5] {
            let size = physical / dpi;
            a.go(0);
            input(&mut a, &ctx, size, vec![]);
            let count = a.demo.clips.len();
            for _ in 0..2 {
                key(&mut a, &ctx, size, Key::F8, Modifiers::NONE);
            }
            assert_eq!(a.demo.clips.len(), count + 2);
            key(&mut a, &ctx, size, Key::Num2, Modifiers::CTRL);
            assert_eq!(a.tab, 1);
            click(&mut a, &ctx, size, 124., 212.);
            assert_eq!(a.tab, 3);
            click(&mut a, &ctx, size, 1197., 306.);
            assert!(!a.demo.clips[0].tracks[1]);
            click(&mut a, &ctx, size, 1040., 560.);
            assert_eq!(a.demo.jobs.last().unwrap().clip, a.demo.clips[0].id);
            click(&mut a, &ctx, size, 961., 42.);
            assert_eq!(a.tab, 4);
            click(&mut a, &ctx, size, 749., 512.);
            assert_eq!(a.draft.unwrap().output, Output::Live);
            key(&mut a, &ctx, size, Key::Escape, Modifiers::NONE);
            assert!(a.draft.is_none());
        }
    }
    let size = vec2(1400., 860.);
    input(&mut a, &ctx, size, vec![]);
    click(&mut a, &ctx, size, 1311., 40.);
    assert!(a.settings);
    // Settings grows out of its button first.
    for _ in 0..40 {
        input(&mut a, &ctx, size, vec![]);
    }
    click(&mut a, &ctx, size, 150., 739.);
    assert!(a.quit);
}
