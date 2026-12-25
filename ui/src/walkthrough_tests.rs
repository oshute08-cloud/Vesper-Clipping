use super::*;

#[test]
fn approved_walkthrough_keeps_live_drafts_and_saved_audio_separate() {
    let ctx = Context::default();
    let mut app = App::new(&ctx);
    ctx.style_mut(|s| s.animation_time = 0.);
    app.start -= Duration::from_secs(5);
    let step = |app: &mut App, events| {
        let mut input = RawInput {
            screen_rect: Some(rect(0., 0., 1400., 892.)),
            events,
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&ViewportId::ROOT)
            .unwrap()
            .fullscreen = Some(false);
        let _ = ctx.run(input, |ctx| app.draw(ctx));
    };
    let click = |app: &mut App, x, y| {
        let pos = pos2(x, y + chrome::HEIGHT);
        step(app, vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            step(
                app,
                vec![Event::PointerButton {
                    pos,
                    pressed,
                    button: PointerButton::Primary,
                    modifiers: Modifiers::NONE,
                }],
            );
        }
        step(app, vec![]);
    };
    let before = app.memory();
    click(&mut app, 1180., 295.);
    assert_ne!(app.memory(), before);
    assert_eq!(app.demo.profile.seconds, 120);
    click(&mut app, 958., 40.);
    for apply in [false, true] {
        click(&mut app, 745., 514.);
        click(&mut app, 1190., 260.);
        let x = app.draft.unwrap().scene.x;
        step(
            &mut app,
            vec![Event::Key {
                key: Key::ArrowRight,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        );
        step(
            &mut app,
            vec![Event::Key {
                key: Key::ArrowRight,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        );
        assert!(app.draft.unwrap().scene.x > x);
        click(&mut app, if apply { 1270. } else { 1090. }, 42.);
        assert!(app.draft.is_none());
        assert_eq!(app.demo.scene(Output::Live).camera, apply);
        assert!(!app.demo.scene(Output::Capture).camera);
    }
    for _ in 0..2 {
        for pressed in [true, false] {
            step(
                &mut app,
                vec![Event::Key {
                    key: Key::F8,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                }],
            );
        }
    }
    assert_eq!(app.demo.clips.len(), 2);
    assert!(app.demo.clips.iter().all(|clip| !clip.scene.camera));
    click(&mut app, 571., 40.);
    click(&mut app, 124., 212.);
    click(&mut app, 1197., 306.);
    click(&mut app, 1040., 560.);
    let sample = &app.demo.jobs[0];
    assert_eq!(sample.clip, app.demo.clips[0].id);
    assert_eq!(sample.seconds, 3.);
    assert_eq!(sample.tracks, [true, false, true, true]);
    assert_eq!(app.demo.clips[1].tracks, [true; TRACKS.len()]);
}
