use super::*;

#[test]
fn restore_preserves_session_and_recreates_renderer() {
    let ctx = Context::default();
    let mut app = App::new(&ctx);
    app.start -= Duration::from_secs(4);
    app.save();
    app.demo.clips[0].cursor = 1.25;
    app.demo.clips[0].tracks[1] = false;
    app.demo.queue(0);
    app.go(3);
    app.playing = true;
    app.fps = 3;
    app.query = "Siege".into();
    app.live_tracks[2] = false;
    let mut draft = app.demo.edit(Output::Live);
    draft.scene.camera = true;
    app.draft = Some(draft);
    let data = serde_json::to_vec(&app).unwrap();
    let mut reopened = App::new(&ctx)
        .restore(&data, Duration::from_secs(12))
        .unwrap();
    assert_eq!((reopened.tab, reopened.fps), (3, 3));
    assert_eq!(reopened.query, "Siege");
    assert!(!reopened.live_tracks[2]);
    assert!(!reopened.playing);
    assert_eq!(reopened.demo.clips.len(), 1);
    assert_eq!(reopened.demo.clips[0].title, "Siege replay #01");
    assert_eq!(reopened.demo.clips[reopened.selected].cursor, 1.25);
    assert_eq!(reopened.demo.jobs[0].clip, 1);
    assert!(!reopened.demo.jobs[0].tracks[1]);
    reopened.demo.apply(reopened.draft.unwrap()).unwrap();
    assert!(reopened.demo.scene(Output::Live).camera);
    assert!(!reopened.demo.scene(Output::Capture).camera);
    reopened.save();
    assert_eq!(reopened.demo.clips[0].id, 2);
    assert!(reopened.demo.clips[0].seconds >= 12.);
}

#[test]
fn invalid_snapshot_does_not_silently_reset() {
    assert!(
        App::new(&Context::default())
            .restore(b"{", Duration::ZERO)
            .is_err()
    );
}

#[test]
fn empty_session_navigates_rapidly_and_settles() {
    let ctx = Context::default();
    let mut app = App::new(&ctx);
    app.review = None;
    app.toggle();
    ctx.style_mut(|s| s.animation_time = 0.105);
    let draw = |app: &mut App, t| {
        let raw = RawInput {
            time: Some(t),
            screen_rect: Some(rect(0., 0., 1400., 860.)),
            ..Default::default()
        };
        ctx.run(raw, |ctx| app.draw(ctx))
    };
    let initial = draw(&mut app, 0.);
    for n in 1..=100 {
        app.go(n % 5);
        let output = draw(&mut app, n as f64 * 0.025);
        assert!(output.shapes.len() < 5 * initial.shapes.len());
    }
    assert!(app.demo.clips.is_empty());
    assert!(app.demo.jobs.is_empty());
    for time in [2.8, 2.9, 3.] {
        draw(&mut app, time);
    }
    let idle = draw(&mut app, 3.1);
    assert_eq!(
        idle.viewport_output[&ViewportId::ROOT].repaint_delay,
        Duration::MAX
    );
    assert_eq!(app.motion.indicator(3.1), 0.);
}
