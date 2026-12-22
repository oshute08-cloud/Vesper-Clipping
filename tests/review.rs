use std::time::Duration;
use vesper_core::demo::*;
#[test]
fn review_path() {
    let mut d = Demo::default();
    let t = Duration::from_secs;
    assert!(d.save(t(3)).is_err());
    d.target(Source::Siege, true, t(4));
    let mut edit = d.edit(Output::Live);
    edit.scene.camera = true;
    edit.scene.x = 0.6;
    assert!(!d.scene(Output::Live).camera);
    d.apply(edit).unwrap();
    assert!(d.apply(edit).is_err());
    assert!(d.scene(Output::Live).camera);
    let first = d.save(t(8)).unwrap();
    let second = d.save(t(8) + Duration::from_millis(250)).unwrap();
    assert_ne!(first, second);
    assert_eq!(d.clips[0].seconds, 4.25);
    assert!(!d.clips[0].scene.camera);
    d.clips[0].tracks[1] = false;
    assert_eq!(d.queue(0), Some(3.));
    assert_eq!(d.jobs[0].clip, second);
    assert!(!d.jobs[0].tracks[1] && d.clips[1].tracks[1]);
    d.jobs.remove(0);
    assert!(d.jobs.is_empty());
}
#[test]
fn failed_actions_do_not_publish() {
    let mut d = Demo::default();
    let mut edit = d.edit(Output::Capture);
    d.camera_connected = false;
    edit.scene.camera = true;
    assert!(d.apply(edit).is_err());
    assert!(!d.scene(Output::Capture).camera);
    let n = d.clips.len();
    d.target(Source::Siege, true, Duration::ZERO);
    d.low_space = true;
    assert!(d.save(Duration::from_secs(1)).is_err());
    d.low_space = false;
    d.target(Source::Lost, true, Duration::from_secs(2));
    assert!(d.save(Duration::from_secs(3)).is_err());
    assert_eq!(d.clips.len(), n);
}
