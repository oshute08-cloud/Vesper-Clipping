//! Which clip a finished video was made from, and with which edit. So it can
//! be opened again and changed. The video itself stays as it is: what is
//! exported next becomes another one.
use super::*;

/// Kept for each export, in a file of its own beside the edits.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Origin {
    /// The name of the finished video.
    pub video: String,
    /// The clip, and its name, size and time.
    pub source: PathBuf,
    pub clip: String,
    pub edit: Edit,
    /// Name, size and time of a clip that got its changes under its own name.
    /// Another file with that name has nothing to do with this.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub own: String,
}
pub enum Found {
    Here(Box<Origin>),
    /// Known, but its clip is not there any more.
    Gone,
    /// Not made by Studio, or before origins were kept.
    Unknown,
}
/// The name of the file with changes made to a finished video since.
pub fn key(video: &str) -> String {
    format!("changes to {video}")
}
fn place(home: &Path, video: &str) -> PathBuf {
    home.join(file_name(&format!("origin of {video}")))
}
pub fn remember(home: &Path, origin: &Origin) {
    if !home.as_os_str().is_empty() {
        // Without it the video only opens as it is.
        let _ = library::store(&place(home, &origin.video), origin);
    }
}
/// The clip is its own recording again.
pub fn forget(home: &Path, clip: &Path) {
    let video = clip.file_name().unwrap_or_default().to_string_lossy();
    let _ = std::fs::remove_file(place(home, &video));
    let _ = std::fs::remove_file(home.join(file_name(&key(&video))));
}
/// What the exporter is asked for. `songs` have an end where their files do.
pub fn order(
    (path, title, bytes): (&Path, &str, u64),
    clip: &Clip,
    edit: &Edit,
    songs: Vec<edit::Song>,
    folder: &Path,
) -> export::Order {
    let copy = edit.copy && !edit.share;
    let keys = copy.then_some(&clip.keys[..]);
    export::Order {
        title: title.to_owned(),
        source: path.to_owned(),
        folder: folder.to_owned(),
        bytes,
        fps: clip.fps,
        frames: clip.frames,
        spans: keys.map_or_else(|| edit.cuts(), |keys| edit.copied(keys)),
        sounds: edit.sounds.clone(),
        parts: edit.parts(keys),
        copy,
        look: edit.share.then(|| edit::Look {
            songs,
            ..edit.look.clone()
        }),
        game: String::new(),
        tell: None,
        later: false,
        save: None,
    }
}
/// The clip with this name, size and time. A copy can have another time.
fn located(origin: &Origin, beside: &Path) -> Option<PathBuf> {
    let name = origin.source.file_name()?;
    let start = origin.clip.rsplit_once(':')?.0;
    [origin.source.clone(), beside.join(name)]
        .into_iter()
        .find(|p| {
            identity(p).is_some_and(|(id, _)| id.rsplit_once(':').map(|v| v.0) == Some(start))
        })
}
/// What was remembered about this video.
pub fn kept(home: &Path, video: &Path) -> Option<Origin> {
    let name = video.file_name()?.to_str()?;
    let same = |own: &str| identity(video).is_some_and(|(id, _)| id == own);
    library::read::<Origin>(&place(home, name))
        .filter(|o| o.video == name && (o.own.is_empty() || same(&o.own)))
}
/// Where a finished video comes from.
pub fn find(home: &Path, video: &Path) -> Found {
    let (Some(name), Some(folder)) = (video.file_name().and_then(|n| n.to_str()), video.parent())
    else {
        return Found::Unknown;
    };
    if home.as_os_str().is_empty() {
        return Found::Unknown;
    }
    let kept = kept(home, video);
    let made = ["Edit-", "Share-", "Vertical-"];
    if kept.is_none() && !made.iter().any(|s| name.starts_with(s)) {
        return Found::Unknown;
    }
    let Some(mut origin) = kept else {
        return match guess(home, name, folder) {
            Some(origin) => {
                remember(home, &origin);
                Found::Here(Box::new(origin))
            }
            None => Found::Unknown,
        };
    };
    match located(&origin, folder) {
        Some(source) => {
            origin.source = source;
            Found::Here(Box::new(origin))
        }
        None => Found::Gone,
    }
}
/// Videos from before origins were kept. The name of a video tells whether it
/// was made with an edit, so try those which are saved.
fn guess(home: &Path, video: &str, folder: &Path) -> Option<Origin> {
    let mut edits: Vec<_> = (std::fs::read_dir(home).ok()?.flatten())
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| {
            let saved = library::read::<Saved>(&e.path())?;
            let name = saved.clip.rsplitn(3, ':').nth(2)?;
            let source = folder.join(name);
            let (id, bytes) = identity(&source).filter(|(id, _)| *id == saved.clip)?;
            let when = e.metadata().ok()?.modified().ok()?;
            Some((when, source, id, bytes, saved.edit.upgraded()))
        })
        .collect();
    edits.sort_by_key(|e| std::cmp::Reverse(e.0));
    edits.truncate(24);
    for (_, source, id, bytes, edit) in edits {
        let Some(clip) = inspect(&source).filter(|c| edit.fits(c.frames, &c.names)) else {
            continue;
        };
        let made = |edit: &Edit| {
            let songs = edit.look.songs.clone();
            let order = order((&source, "", bytes), &clip, edit, songs, folder);
            work::name_of(&order).is_some_and(|name| name == video)
        };
        // Often only the format was changed since, for another export.
        if let Some(edit) = formats(&edit).find(made) {
            return Some(Origin {
                video: video.to_owned(),
                source,
                clip: id,
                edit,
                own: String::new(),
            });
        }
    }
    None
}
/// The edit as it is, then in every other format.
fn formats(edit: &Edit) -> impl Iterator<Item = Edit> {
    const SHAPES: [&str; 4] = ["wide", "tall", "square", "portrait"];
    let mut all = vec![edit.clone()];
    let own = edit.clone();
    let mut other = edit.clone();
    other.share = !edit.share;
    all.push(other);
    let rest = (0..SHAPES.len() * 2 * 4 * 3 * 5 * 3).map(move |n| {
        let mut e = own.clone();
        e.share = true;
        let l = &mut e.look;
        let mut n = n;
        let mut next = |count: usize| {
            let at = n % count;
            n /= count;
            at
        };
        l.shape = SHAPES[next(4)].into();
        l.blurred = next(2) == 1;
        l.height = [1080, 720, 1440, 2160][next(4)];
        l.rate = [60, 30, 120][next(3)];
        l.megabytes = [0, 10, 20, 50, 100][next(5)];
        (l.hdr, l.av1) = [(false, false), (true, false), (false, true)][next(3)];
        e
    });
    all.into_iter().chain(rest)
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Tells which finished videos can be opened with their edit. VESPER_EDITS
    /// is a copy of the studio folder, and VESPER_VIDEOS the clip folder.
    #[test]
    #[ignore = "Needs real edits and videos"]
    fn earlier_videos_find_their_edits() {
        let folder = |name| PathBuf::from(std::env::var_os(name).unwrap());
        let (home, videos) = (folder("VESPER_EDITS"), folder("VESPER_VIDEOS"));
        for video in std::fs::read_dir(videos).unwrap().flatten() {
            let start = std::time::Instant::now();
            let name = video.file_name().to_string_lossy().into_owned();
            if !["Edit-", "Share-", "Vertical-"]
                .iter()
                .any(|s| name.starts_with(s))
            {
                continue;
            }
            let found = match find(&home, &video.path()) {
                Found::Here(o) => format!("{} with {} pieces", o.clip, o.edit.spans.len()),
                Found::Gone => "its clip is gone".into(),
                Found::Unknown => "no edit fits".into(),
            };
            println!("FOUND {name}: {found}, {} ms", start.elapsed().as_millis());
        }
    }
}
