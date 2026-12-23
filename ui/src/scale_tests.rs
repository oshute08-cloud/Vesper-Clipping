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
fn half_scale_uses_the_available_width_and_keeps_native_window_controls() {
    for dpi in [1., 1.25, 1.5] {
        let ctx = Context::default();
        let mut density = density::Density::default();
        let physical = vec2(960., 622.) * dpi;
        for step in 0..6 {
            let mut input = RawInput {
                time: Some(step as f64 / 20.),
                screen_rect: Some(Rect::from_min_size(
                    Pos2::ZERO,
                    physical / (ctx.zoom_factor() * dpi),
                )),
                ..Default::default()
            };
            let viewport = input.viewports.get_mut(&ViewportId::ROOT).unwrap();
            viewport.native_pixels_per_point = Some(dpi);
            viewport.fullscreen = Some(false);
            let _ = ctx.run(input, |ctx| {
                let factor = Scale::Percent50.factor(ctx);
                density.fit(ctx, factor);
                if step == 5 {
                    let area = ctx.input(chrome::content);
                    let (size, scale) = density::canvas(area.size(), factor);
                    assert!(density.ready());
                    assert!((area.top() * ctx.pixels_per_point() - 32. * dpi).abs() < 0.01);
                    assert!((size.x - 2800.).abs() < 0.01);
                    assert!((scale - 1.).abs() < 0.001);
                }
            });
        }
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
    for i in (1..Scale::OPTIONS.len()).chain([0]) {
        click(&mut app, &ctx, pos2(247. + i as f32 * 62., 508.));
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
