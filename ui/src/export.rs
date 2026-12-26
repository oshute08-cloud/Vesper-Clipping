//! One export at a time, kept on disk so it survives closing to the tray.
use super::*;
use std::path::PathBuf;

#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Order {
    pub title: String,
    pub source: PathBuf,
    pub folder: PathBuf,
    pub bytes: u64,
    pub fps: u32,
    pub frames: i64,
    pub spans: Vec<[i64; 2]>,
    pub sounds: Vec<edit::Sound>,
    /// Pieces with their fades. Empty without any.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<edit::Part>,
    pub copy: bool,
    /// Render a finished video instead of an editable clip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<edit::Look>,
    /// The game the source shows, for the tag of the new video.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub game: String,
    /// A file that gets the path of the finished video.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tell: Option<PathBuf>,
}
#[derive(Default)]
pub struct Queue {
    /// Empty in tests, which never write.
    file: PathBuf,
    waiting: Vec<Order>,
    job: Option<join::Job>,
    /// Capture stopped the running job, which starts again afterwards.
    held: bool,
    note: String,
}
fn outcome(code: i32) -> &'static str {
    match code {
        0 => "Export saved in Library",
        2 => "This export already exists",
        3 => "Not enough free space to export",
        4 => "Could not read or write the clip",
        5 => "Export failed · The clip was not changed",
        6 => "Export cancelled",
        7 => "Too long for this file size",
        _ => "Export unavailable · Check the media tools",
    }
}
impl Queue {
    pub fn load(file: PathBuf) -> Self {
        Self {
            waiting: library::read(&file).unwrap_or_default(),
            file,
            ..Self::default()
        }
    }
    fn store(&mut self) {
        if !self.file.as_os_str().is_empty() && library::store(&self.file, &self.waiting).is_err() {
            self.note = "Could not save the export queue".into();
        }
    }
    pub fn add(&mut self, order: Order) {
        if self.waiting.contains(&order) {
            self.note = "Already in the queue".into();
            return;
        }
        self.waiting.push(order);
        self.note.clear();
        self.store();
    }
    /// Cancel the current export, or the next one while capture holds them.
    pub fn cancel(&mut self) {
        if let Some(job) = &self.job {
            self.held = false;
            job.cancel();
        } else if !self.waiting.is_empty() {
            self.waiting.remove(0);
            self.note = outcome(6).into();
            self.store();
        }
    }
    pub fn tick(&mut self, ctx: &Context, capturing: bool) {
        if let Some(job) = &self.job {
            if let Some(code) = job.code() {
                self.job = None;
                // Interrupted by capture. Keep it for later.
                if !(code == 6 && std::mem::take(&mut self.held)) {
                    let order = self.waiting.remove(0);
                    let gif = order.look.as_ref().is_some_and(|l| l.gif);
                    // Not made where the video has only 30 frames a second.
                    let post = order.look.as_ref().is_some_and(|l| l.post)
                        && work::name_of(&order).is_some_and(|name| {
                            order.folder.join(edit::TIKTOK).join(name).is_file()
                        });
                    self.note = match code {
                        0 if gif => "GIF ready to paste · Also in the GIFs folder",
                        0 if post => "Saved · Copy to post is in the TikTok folder",
                        7 if gif => "A GIF can be 20 seconds long at most",
                        _ => outcome(code),
                    }
                    .into();
                    self.store();
                }
                self.held = false;
            } else if capturing && !self.held {
                self.held = true;
                job.cancel();
            }
        }
        if self.job.is_none()
            && !capturing
            && let Some(order) = self.waiting.first()
        {
            let input = serde_json::to_vec(order).expect("serialize export");
            self.note.clear();
            self.job = Some(join::Job::launch_for(
                &order.game,
                ctx,
                "export",
                vec![],
                input,
                "Preparing export".into(),
                outcome,
            ));
        }
    }
    pub fn busy(&self) -> bool {
        !self.waiting.is_empty()
    }
    pub fn status(&self) -> String {
        let more = match self.waiting.len() {
            0 | 1 => String::new(),
            n => format!("   ·   {} waiting", n - 1),
        };
        match &self.job {
            Some(_) if self.held => format!("Paused while you play{more}"),
            Some(job) => job.status().0 + &more,
            None if self.busy() => format!("Paused while you play{more}"),
            None => self.note.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn order(end: i64) -> Order {
        Order {
            title: "Clip".into(),
            source: r"C:\missing\clip.mp4".into(),
            folder: r"C:\missing".into(),
            bytes: 1,
            fps: 120,
            frames: 500,
            spans: vec![[0, end]],
            sounds: vec![],
            parts: vec![],
            copy: false,
            look: None,
            game: String::new(),
            tell: None,
        }
    }
    #[test]
    fn queue_survives_a_restart_and_waits_for_capture() {
        let dir = std::env::temp_dir().join(format!("vesper-queue-{}", std::process::id()));
        let file = dir.join("exports.json");
        let ctx = Context::default();
        let mut queue = Queue::load(file.clone());
        queue.add(order(10));
        queue.add(order(10));
        queue.add(order(20));
        queue.tick(&ctx, true);
        assert!(queue.job.is_none() && queue.status().starts_with("Paused"));
        let mut queue = Queue::load(file.clone());
        assert_eq!(queue.waiting.len(), 2);
        queue.cancel();
        assert_eq!(Queue::load(file).waiting[0].spans, [[0, 20]]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
