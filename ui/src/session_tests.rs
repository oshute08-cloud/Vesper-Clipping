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
    assert_eq!(reopened.stills.len(), 5);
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
