use super::*;

fn draw(ctx: &Context, app: &mut App, event: Option<Event>, modifiers: Modifiers) {
    let input = RawInput {
        screen_rect: Some(rect(0., 0., 1400., 860.)),
        modifiers,
        events: event.into_iter().collect(),
        ..Default::default()
    };
    let _ = ctx.run(input, |ctx| app.draw(ctx));
}

fn press(ctx: &Context, app: &mut App, key: Key, modifiers: Modifiers) {
    for pressed in [true, false] {
        draw(
            ctx,
            app,
            Some(Event::Key {
                key,
                modifiers,
                physical_key: None,
                pressed,
                repeat: false,
            }),
            modifiers,
        );
    }
}

fn setup() -> (Context, App) {
    let ctx = Context::default();
    let mut app = App::new(&ctx);
    app.start -= Duration::from_secs(5);
    app.review = None;
    draw(&ctx, &mut app, None, Modifiers::NONE);
    (ctx, app)
}

#[test]
fn windows_button_coordinates_follow_scale_and_letterboxing() {
    let (ctx, mut app) = setup();
    ctx.enable_accesskit();
    app.go(2);
    ctx.style_mut(|s| s.animation_time = 0.);
    for size in [
        vec2(1040., 871.),
        vec2(1080., 1920.),
        vec2(1920., 1080.),
        vec2(2560., 1440.),
    ] {
        for dpi in [1., 1.25, 1.5] {
            let mut input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size / dpi)),
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&ViewportId::ROOT)
                .unwrap()
                .native_pixels_per_point = Some(dpi);
            let out = ctx.run(input, |ctx| app.draw(ctx));
            let tree = out.platform_output.accesskit_update.unwrap();
            let mut buttons = 0;
            let mut settings = false;
            for (id, node) in &tree.nodes {
                if node.role() != accesskit::Role::Button {
                    continue;
                }
                let mut cursor = id;
                let mut bounds = node.bounds().unwrap();
                while let Some((parent, group)) = tree
                    .nodes
                    .iter()
                    .find(|(_, n)| n.children().contains(cursor))
                {
                    if let Some(t) = group.transform() {
                        bounds = t.transform_rect_bbox(bounds);
                    }
                    cursor = parent;
                }
                assert!(
                    bounds.x0 >= 0.
                        && bounds.y0 >= 0.
                        && bounds.x1 <= size.x as f64
                        && bounds.y1 <= size.y as f64,
                    "{bounds:?}"
                );
                if node.label() == Some("Settings") {
                    let scale = (size.x / 1400.).min(size.y / 860.);
                    // A tall window gives its height to the page, so the
                    // header stays at the top.
                    let expected = vec2(size.x * 0.5 + 611.5 * scale, 40. * scale);
                    assert!(((bounds.x0 + bounds.x1) * 0.5 - expected.x as f64).abs() < 1.);
                    assert!(((bounds.y0 + bounds.y1) * 0.5 - expected.y as f64).abs() < 1.);
                    settings = true;
                }
                buttons += 1;
            }
            assert!(settings && buttons >= 18);
        }
    }
}

#[test]
fn tab_and_space_navigate_without_a_pointer() {
    let (ctx, mut app) = setup();
    // Customise comes before the tabs in the header.
    press(&ctx, &mut app, Key::Tab, Modifiers::NONE);
    for i in 0..5 {
        press(&ctx, &mut app, Key::Tab, Modifiers::NONE);
        press(&ctx, &mut app, Key::Space, Modifiers::NONE);
        assert_eq!(app.tab, i);
    }
    press(&ctx, &mut app, Key::Tab, Modifiers::NONE);
    press(&ctx, &mut app, Key::Enter, Modifiers::NONE);
    assert!(app.settings);
    press(&ctx, &mut app, Key::Escape, Modifiers::NONE);
    assert!(!app.settings);
}

#[test]
fn modal_blocks_shortcuts_and_escape_preserves_session() {
    let (ctx, mut app) = setup();
    app.settings = true;
    app.recording = true;
    app.confirm_stop = true;
    for _ in 0..3 {
        draw(&ctx, &mut app, None, Modifiers::NONE);
    }
    press(&ctx, &mut app, Key::F8, Modifiers::NONE);
    press(&ctx, &mut app, Key::Num4, Modifiers::CTRL);
    assert!(app.demo.clips.is_empty());
    assert!(app.confirm_stop && app.settings && app.recording);
    assert_eq!(app.tab, 0);
    press(&ctx, &mut app, Key::Escape, Modifiers::NONE);
    assert!(app.recording && app.settings && !app.quit && !app.confirm_stop);
    press(&ctx, &mut app, Key::F8, Modifiers::NONE);
    assert_eq!(app.demo.clips.len(), 1);
}

#[test]
fn keyboard_confirms_stop_only_after_focus_moves() {
    let (ctx, mut app) = setup();
    app.settings = true;
    app.recording = true;
    app.confirm_stop = true;
    for _ in 0..3 {
        draw(&ctx, &mut app, None, Modifiers::NONE);
    }
    press(&ctx, &mut app, Key::Tab, Modifiers::NONE);
    press(&ctx, &mut app, Key::Enter, Modifiers::NONE);
    assert!(!app.recording && !app.confirm_stop && app.quit);
}

#[test]
fn keyboard_only_save_edit_queue_and_cancel() {
    let (ctx, mut app) = setup();
    press(&ctx, &mut app, Key::F8, Modifiers::NONE);
    press(&ctx, &mut app, Key::F8, Modifiers::NONE);
    assert_eq!(app.demo.clips.len(), 2);
    press(&ctx, &mut app, Key::Num2, Modifiers::CTRL);
    assert_eq!(app.tab, 1);
    // Header, search, favourites, then the newest tile.
    for _ in 0..10 {
        press(&ctx, &mut app, Key::Tab, Modifiers::NONE);
    }
    press(&ctx, &mut app, Key::Enter, Modifiers::NONE);
    assert_eq!(app.tab, 3);
    assert_eq!(app.selected, 0);
    // The Library tile is gone. Tab starts from the Studio header.
    for _ in 0..12 {
        press(&ctx, &mut app, Key::Tab, Modifiers::NONE);
    }
    press(&ctx, &mut app, Key::Space, Modifiers::NONE);
    assert_eq!(app.demo.clips[0].tracks, [true, false, true, true]);
    for _ in 0..3 {
        press(&ctx, &mut app, Key::Tab, Modifiers::NONE);
    }
    press(&ctx, &mut app, Key::Space, Modifiers::NONE);
    assert_eq!(app.demo.jobs.len(), 1);
    assert_eq!(app.demo.jobs[0].seconds, 3.);
    assert!(!app.demo.jobs[0].tracks[1]);
    press(&ctx, &mut app, Key::Tab, Modifiers::NONE);
    press(&ctx, &mut app, Key::Space, Modifiers::NONE);
    assert!(app.demo.jobs.is_empty());
}
