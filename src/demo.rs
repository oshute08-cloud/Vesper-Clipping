//! M1 in-memory demo. No file, device, or network access.
use crate::{Profile, Replay};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Source {
    Waiting,
    Siege,
    Lost,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Output {
    Capture,
    Live,
}
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Scene {
    pub camera: bool,
    pub x: f32,
    pub y: f32,
    pub size: f32,
}
impl Default for Scene {
    fn default() -> Self {
        Self {
            camera: false,
            x: 0.05,
            y: 0.64,
            size: 0.24,
        }
    }
}
#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Draft {
    pub output: Output,
    pub scene: Scene,
    revision: u64,
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Clip {
    pub id: u64,
    pub title: String,
    pub seconds: f32,
    pub tracks: [bool; 3],
    pub scene: Scene,
    pub favorite: bool,
    pub cursor: f32,
    pub art: usize,
}
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Sample {
    pub clip: u64,
    pub tracks: [bool; 3],
    pub seconds: f32,
    pub start: f32,
}
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Demo {
    replay: Replay,
    pub profile: Profile,
    pub source: Source,
    pub enabled: bool,
    pub low_space: bool,
    pub camera_connected: bool,
    pub tracks: [bool; 3],
    pub clips: Vec<Clip>,
    pub jobs: Vec<Sample>,
    scenes: [Scene; 2],
    revisions: [u64; 2],
}
impl Default for Demo {
    fn default() -> Self {
        let clips = [
            "Clubhouse clutch",
            "Ascent ace",
            "Double tap",
            "Oregon 1v3",
            "Match point",
        ]
        .into_iter()
        .enumerate()
        .map(|(i, title)| Clip {
            id: u64::MAX - i as u64,
            title: title.into(),
            seconds: [60., 24., 17., 36., 60.][i],
            tracks: [true; 3],
            scene: Scene::default(),
            favorite: false,
            cursor: 0.,
            art: i,
        })
        .collect();
        Self {
            replay: Replay::default(),
            profile: Profile::default(),
            source: Source::Waiting,
            enabled: true,
            low_space: false,
            camera_connected: true,
            tracks: [true; 3],
            clips,
            jobs: Vec::new(),
            scenes: [Scene::default(); 2],
            revisions: [0; 2],
        }
    }
}
impl Demo {
    pub fn target(&mut self, source: Source, enabled: bool, now: Duration) {
        self.source = source;
        self.enabled = enabled;
        if enabled && source == Source::Siege {
            self.replay.arm(now);
        } else {
            self.replay.disarm();
        }
    }
    pub fn available(&self, now: Duration) -> Duration {
        self.replay.available(now, self.profile)
    }
    pub fn scene(&self, output: Output) -> Scene {
        self.scenes[output as usize]
    }
    pub fn edit(&self, output: Output) -> Draft {
        Draft {
            output,
            scene: self.scene(output),
            revision: self.revisions[output as usize],
        }
    }
    pub fn apply(&mut self, draft: Draft) -> Result<(), &'static str> {
        let i = draft.output as usize;
        if draft.revision != self.revisions[i] {
            return Err("Layout changed. Reopen the editor.");
        }
        let s = draft.scene;
        if s.camera && !self.camera_connected {
            return Err("Camera disconnected");
        }
        if !(0.1..=0.5).contains(&s.size)
            || ![s.x, s.y].iter().all(|v| (0.0..=1.0 - s.size).contains(v))
        {
            return Err("Move camera inside the guide");
        }
        self.scenes[i] = s;
        self.revisions[i] += 1;
        Ok(())
    }
    pub fn save(&mut self, now: Duration) -> Result<u64, &'static str> {
        if self.low_space {
            return Err("Low space · demo save failed");
        }
        let request = self
            .replay
            .save(now, self.profile)
            .ok_or("No history · select Siege and enable replay")?;
        let id = request.id;
        let mut scene = self.scene(Output::Capture);
        scene.camera &= self.camera_connected;
        self.clips.insert(
            0,
            Clip {
                id,
                title: format!("Siege replay #{id:02}"),
                seconds: (request.end - request.start).as_secs_f32(),
                tracks: self.tracks,
                scene,
                favorite: false,
                cursor: 0.,
                art: 0,
            },
        );
        Ok(id)
    }
    pub fn queue(&mut self, index: usize) -> Option<f32> {
        let c = self.clips.get(index)?;
        let seconds = c.seconds.min(3.);
        self.jobs.push(Sample {
            clip: c.id,
            tracks: c.tracks,
            seconds,
            start: c.cursor.min(c.seconds - seconds),
        });
        Some(seconds)
    }
}
