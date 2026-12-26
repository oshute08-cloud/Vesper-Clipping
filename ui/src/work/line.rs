//! A timeline of several clips as the source of an export. Its pictures are
//! read as one video, and the sound of each clip from its own file.
use super::{append::Source, media::*, *};
use strip::Strip;

pub struct Line {
    pub strip: Strip,
    pub sources: Vec<Source>,
    stamps: Vec<Stamp>,
}
impl Line {
    pub fn open(path: &Path, spans: &[[i64; 2]]) -> Done<Self> {
        let mut strip = Strip::open(path).ok_or(Fail::Bad("Unknown timeline"))?;
        require(strip.holds(spans), "A clip of the timeline is missing")?;
        // One that the edit does not show can be gone. Another stands in, so
        // the rest keeps its place.
        let any = strip.parts.iter().find(|p| p.there()).cloned();
        let any = any.ok_or(Fail::Bad("Every clip is missing"))?;
        let mut sources = vec![];
        for part in &mut strip.parts {
            if part.there() {
                let source = append::open(part.file(), Some(strip.fps))?;
                require(source.frames == part.frames, "A clip has changed")?;
                sources.push(source);
            } else {
                (part.poster, part.ready) =
                    (Some(any.file().into()), Some(part.file().to_path_buf()));
                let mut source = append::open(any.file(), Some(strip.fps))?;
                source.frames = part.frames;
                source.tracks.clear();
                sources.push(source);
            }
        }
        let stamps = sources.iter().map(|s| stamp(&s.path));
        Ok(Self {
            stamps: stamps.collect::<Done<_>>()?,
            strip,
            sources,
        })
    }
    pub fn unchanged(&self) -> Done {
        for (source, was) in self.sources.iter().zip(&self.stamps) {
            require(stamp(&source.path)? == *was, "A clip has changed")?;
        }
        Ok(())
    }
    pub fn size(&self) -> u64 {
        self.stamps.iter().map(|s| s.size).sum()
    }
    /// The tracks, like in a recording that has all of them.
    pub fn names(&self) -> Vec<String> {
        (append::names(&self.sources).into_iter())
            .map(Into::into)
            .collect()
    }
    /// Keep the list where nothing changes it, ready for FFmpeg.
    pub fn copy_to(&self, folder: &Path, name: &Path) -> Done<PathBuf> {
        let own = folder.join(name.file_name().ok_or(Fail::Bad("Unknown timeline"))?);
        self.strip.store(&own)?;
        self.strip.prepare(&own)?;
        Ok(own)
    }
    pub fn inputs(&self) -> Args {
        self.sources.iter().flat_map(|s| input(&s.path)).collect()
    }
    /// How loud each track is in the recorded Mix, on average.
    pub fn mix(&self, routes: &[&str]) -> Done<Vec<f64>> {
        let mut all = vec![(0., 0.); routes.len()];
        for source in &self.sources {
            let own: Vec<_> = (routes.iter().copied())
                .filter(|r| source.tracks.contains_key(*r))
                .collect();
            let found = match own.len() {
                0 | 1 => vec![1.; own.len()],
                _ => export::recorded_mix(&source.path, &own)?,
            };
            for (name, weight) in own.iter().zip(found) {
                let at = routes.iter().position(|r| r == name).unwrap();
                all[at].0 += weight * source.frames as f64;
                all[at].1 += source.frames as f64;
            }
        }
        Ok(all
            .iter()
            .map(|(sum, much)| sum / f64::max(*much, 1.))
            .collect())
    }
    /// Entries for FFmpeg's list which copy these pictures.
    pub fn listing(&self, spans: &[[i64; 2]]) -> Done<String> {
        let time = |frame: f64| frame / self.strip.fps as f64;
        let starts = self.strip.starts();
        let mut list = String::new();
        for [a, b] in spans {
            for (part, limits) in self.strip.parts.iter().zip(starts.windows(2)) {
                let (from, to) = ((*a).max(limits[0]), (*b).min(limits[1]));
                if from < to {
                    let name = part.file().to_str().ok_or(Fail::Bad("Unusual path"))?;
                    let name = name.replace('\\', "/").replace('\'', r"'\''");
                    list += &format!(
                        "file '{name}'\ninpoint {:.6}\noutpoint {:.6}\n",
                        time((from - limits[0]) as f64 + 0.25),
                        time((to - limits[0]) as f64 - 0.25)
                    );
                }
            }
        }
        Ok(list)
    }
}
