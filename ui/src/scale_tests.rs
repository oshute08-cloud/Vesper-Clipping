use super::*;
use density::Scale;

fn render(app: &mut App, ctx: &Context, events: Vec<Event>) -> FullOutput {
    let mut input = RawInput {
        screen_rect: Some(rect(0., 0., 2560., 1440.)),
        events,
        ..Default::default()
    };
    input
        .viewports
        .get_mut(&ViewportId::ROOT)
        .unwrap()
        .fullscreen = Some(true);
    ctx.run(input, |ctx| app.draw(ctx))
}

fn click(app: &mut App, ctx: &Context, pos: Pos2) {
    let t = ctx
        .layer_transform_to_global(LayerId::new(Order::Middle, Id::new("page")))
        .unwrap_or_default();
    let pos = t * pos;
    render(app, ctx, vec![Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        render(
            app,
            ctx,
            vec![Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            }],
        );
    }
    render(app, ctx, vec![]);
}

#[test]
fn auto_compacts_only_large_maximized_or_fullscreen_views() {
    let ctx = Context::default();
    for (width, maximized, fullscreen, expected) in [
        (1920., false, false, 1.),
        (1920., true, false, 0.9),
        (1366., false, true, 1.),
        (3840., false, true, 0.9),
        (3840., false, false, 1.),
    ] {
        let mut input = RawInput {
            screen_rect: Some(rect(0., 0., width, width * 9. / 16.)),
            ..Default::default()
        };
        let viewport = input.viewports.get_mut(&ViewportId::ROOT).unwrap();
        viewport.maximized = Some(maximized);
        viewport.fullscreen = Some(fullscreen);
        let _ = ctx.run(input, |ctx| {
            assert_eq!(Scale::Auto.factor(ctx), expected);
            assert_eq!(Scale::Small.factor(ctx), 0.8);
            assert_eq!(Scale::Original.factor(ctx), 1.);
        });
    }
}

#[test]
fn fullscreen_scale_changes_hit_targets_and_survives_restore() {
    let ctx = Context::default();
    let mut app = App::new(&ctx);
    ctx.style_mut(|s| s.animation_time = 0.);
    app.settings = true;
    render(&mut app, &ctx, vec![]);
    assert_eq!(app.ui_scale.factor(&ctx), 0.9);
    for i in [1, 2, 3, 0] {
        click(&mut app, &ctx, pos2(258. + i as f32 * 85., 508.));
        let chosen = Scale::OPTIONS[i].0;
        assert_eq!(app.ui_scale, chosen);
        let snapshot = serde_json::to_vec(&app).unwrap();
        let restored: App = serde_json::from_slice(&snapshot).unwrap();
        assert_eq!(restored.ui_scale, chosen);
        let (size, _) = density::canvas(vec2(2560., 1440.), chosen.factor(&ctx));
        click(&mut app, &ctx, pos2(170., size.y - 156.));
        assert!(!app.settings);
        let right = size.x - 97.;
        click(&mut app, &ctx, pos2(right, 128.));
        assert!(!app.demo.enabled);
        click(&mut app, &ctx, pos2(right, 128.));
        assert!(app.demo.enabled);
        app.settings = true;
        render(&mut app, &ctx, vec![]);
    }
}

#[test]
fn compact_library_paginates_and_opens_the_twelfth_clip() {
    let ctx = Context::default();
    let mut app = App::new(&ctx);
    ctx.style_mut(|s| s.animation_time = 0.);
    app.start -= Duration::from_secs(5);
    for _ in 0..14 {
        app.save();
    }
    app.go(1);
    render(&mut app, &ctx, vec![]);
    click(&mut app, &ctx, pos2(1590., 116.));
    assert_eq!(app.page, 1);
    click(&mut app, &ctx, pos2(1450., 116.));
    assert_eq!(app.page, 0);
    click(&mut app, &ctx, pos2(1510., 720.));
    assert_eq!((app.tab, app.selected), (3, 11));
    click(&mut app, &ctx, pos2(1520., 310.));
    assert!(!app.demo.clips[11].tracks[1]);
}
