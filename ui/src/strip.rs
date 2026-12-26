//! A timeline of several clips that stay where they are.
//!
//! The file only lists the clips. For whoever wants one video, an index is
//! made in memory which points at the pictures inside the originals: Windows
//! reads it through `joined.h`, and FFmpeg through its `concat:` protocol.
//! Nothing is copied. Sound is read from each clip by itself, so it starts
//! exactly with its picture.
use super::*;
use std::{
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};
use work::mp4;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Part {
    /// The original. It is only read.
    pub path: PathBuf,
    /// Its name, size and time, to know it again.
    pub clip: String,
    /// Pictures at the rate of the timeline.
    pub frames: i64,
    /// Its separate sound tracks, without a Mix.
    pub names: Vec<String>,
    /// It has to be converted first, because it is from elsewhere or has
    /// another rate. Then this is where the converted one is or will be.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ready: Option<PathBuf>,
    /// Its first picture, to show until then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub poster: Option<PathBuf>,
}
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Strip {
    pub title: String,
    pub fps: i64,
    /// All of its pictures are higher than wide.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub upright: bool,
    /// And have this many pixels on their short side.
    #[serde(default = "edit::usual_lines", skip_serializing_if = "edit::is_usual")]
    pub lines: u32,
    pub parts: Vec<Part>,
}
impl Part {
    /// The file with the pictures and sounds for the timeline.
    pub fn file(&self) -> &Path {
        self.ready.as_deref().unwrap_or(&self.path)
    }
    pub fn pending(&self) -> bool {
        self.ready.as_ref().is_some_and(|f| !f.is_file())
    }
    /// Its pictures can be read.
    pub fn there(&self) -> bool {
        self.file().is_file()
    }
    pub fn missing(&self) -> bool {
        // A converted one still works without its original.
        !self.file().is_file() && !self.path.is_file()
    }
}
pub fn is(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "strip")
}
impl Strip {
    pub fn open(path: &Path) -> Option<Self> {
        library::read::<Self>(path)
            .filter(|s| is(path) && !s.parts.is_empty() && work::RATES.contains(&s.fps))
    }
    pub fn store(&self, path: &Path) -> io::Result<()> {
        library::store(path, self)
    }
    pub fn frame(&self) -> edit::Frame {
        edit::Frame {
            upright: self.upright,
            lines: self.lines,
        }
    }
    pub fn frames(&self) -> i64 {
        self.parts.iter().map(|p| p.frames).sum()
    }
    /// The first picture of each part, and one after the last.
    pub fn starts(&self) -> Vec<i64> {
        let mut at = 0;
        let mut all = vec![0];
        for part in &self.parts {
            at += part.frames;
            all.push(at);
        }
        all
    }
    /// Every separate track that one of them has, in the usual order.
    pub fn names(&self) -> Vec<String> {
        const ORDER: [&str; 4] = ["Game", "Mic", "Discord", "Media"];
        let has = |n: &&str| self.parts.iter().any(|p| p.names.iter().any(|o| o == n));
        ORDER
            .iter()
            .filter(|n| has(n))
            .map(|n| (*n).into())
            .collect()
    }
    /// Whether the pictures of these ranges are all there.
    pub fn holds(&self, spans: &[[i64; 2]]) -> bool {
        let used = |from: i64, to: i64| spans.iter().any(|[a, b]| *a < to && from < *b);
        (self.parts.iter().zip(self.starts().windows(2)))
            .all(|(p, at)| p.there() || !used(at[0], at[1]))
    }
    /// Clips which are gone, by their place on the timeline.
    pub fn missing(&self) -> Vec<usize> {
        (0..self.parts.len())
            .filter(|i| self.parts[*i].missing())
            .collect()
    }
}

/// A stretch of the joined video: a part of a file, or of `data`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    pub file: i64,
    pub from: u64,
    pub length: u64,
}
/// One video made of others, as an index and the places of its bytes.
pub struct Row {
    /// The index, and headers which are put between the originals.
    pub data: Vec<u8>,
    pub files: Vec<PathBuf>,
    pub pieces: Vec<Piece>,
    pub stream: mp4::Stream,
    /// Every clip decodes with the same headers.
    #[cfg(test)]
    pub alike: bool,
}
#[derive(Clone, Copy, PartialEq)]
pub enum Reader {
    /// Wants one set of headers. Others are put before each keyframe.
    Windows,
    /// Knows several, and reads each file from its start to its end.
    Ffmpeg,
}
const BAD: io::ErrorKind = io::ErrorKind::InvalidData;

fn boxed(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = ((body.len() + 8) as u32).to_be_bytes().to_vec();
    out.extend(kind);
    out.extend(body);
    out
}
fn full(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    boxed(kind, &[&[0; 4], body].concat())
}
fn words(all: impl IntoIterator<Item = u32>) -> Vec<u8> {
    all.into_iter().flat_map(u32::to_be_bytes).collect()
}
/// The headers of an H.264 track, each with its length before it.
fn parameters(config: &[u8]) -> Option<Vec<u8>> {
    // Lengths of four bytes, like nearly everything uses.
    if config.first() != Some(&1) || config.get(4)? & 3 != 3 {
        return None;
    }
    let mut out = vec![];
    let mut at = 5;
    for mask in [0x1f, 0xff] {
        let count = config.get(at)? & mask;
        at += 1;
        for _ in 0..count {
            let size = usize::from(u16::from_be_bytes([*config.get(at)?, *config.get(at + 1)?]));
            let unit = config.get(at + 2..at + 2 + size)?;
            out.extend((size as u32).to_be_bytes());
            out.extend(unit);
            at += 2 + size;
        }
    }
    Some(out)
}
/// Whether the pictures of a file can be on a timeline of this rate and shape
/// as they are.
pub fn suits(video: &mp4::Stream, fps: i64, frame: edit::Frame) -> bool {
    video.codec == "avc1"
        && video.recorded()
        && video.frame() == frame
        && !video.reordered
        && video.fps() == Some(fps)
        && video.start == 0.
        && video.packets.first().is_some_and(|p| p.key)
        && matches!(video.config.get(1), Some(66 | 77 | 100))
        && parameters(&video.config).is_some()
}

impl Strip {
    /// The pictures of all clips as one video.
    pub fn row(&self, reader: Reader) -> io::Result<Row> {
        struct Own {
            file: usize,
            length: u64,
            video: mp4::Stream,
            still: bool,
        }
        let mut files: Vec<PathBuf> = vec![];
        let mut all = vec![];
        for part in &self.parts {
            // Its first picture stands in until it is converted.
            let still = part.pending();
            let path = match (&part.poster, still) {
                (Some(poster), true) => poster.as_path(),
                _ => part.file(),
            };
            let video = mp4::read(path)
                .ok()
                .and_then(|s| s.into_iter().next())
                .filter(|v| v.video && parameters(&v.config).is_some())
                .filter(|v| still || v.packets.len() as i64 == part.frames)
                .ok_or(BAD)?;
            let file = files.iter().position(|f| f == path).unwrap_or_else(|| {
                files.push(path.to_owned());
                files.len() - 1
            });
            all.push(Own {
                file,
                length: path.metadata()?.len(),
                video,
                still,
            });
        }
        let alike = all.iter().all(|o| o.video.config == all[0].video.config);
        // Each different header once. A description also has the bitrate, which
        // says nothing about how to decode.
        let mut heads: Vec<&[u8]> = vec![];
        let mut entries: Vec<&[u8]> = vec![];
        let kinds: Vec<usize> = (all.iter())
            .map(|o| {
                let config = &o.video.config[..];
                heads.iter().position(|h| *h == config).unwrap_or_else(|| {
                    heads.push(config);
                    entries.push(&o.video.entry);
                    heads.len() - 1
                })
            })
            .collect();
        if reader == Reader::Windows {
            entries.truncate(1);
        }
        let between = reader == Reader::Windows && !alike;
        // Places are counted from the end of the index until its size is known.
        let (mut pieces, mut packets, mut runs) = (vec![], vec![], vec![]);
        let (mut extra, mut end): (Vec<u8>, u64) = (vec![], 0);
        let mut bases: Vec<Option<u64>> = vec![None; files.len()];
        for (own, kind) in all.iter().zip(&kinds) {
            let first = packets.len();
            runs.push((first, *kind));
            let count = self.parts[runs.len() - 1].frames as usize;
            let at_of = |i: usize| &own.video.packets[if own.still { 0 } else { i }];
            if !between {
                let base = *bases[own.file].get_or_insert_with(|| {
                    pieces.push(Piece {
                        file: own.file as i64,
                        from: 0,
                        length: own.length,
                    });
                    end += own.length;
                    end - own.length
                });
                packets.extend((0..count).map(|i| {
                    let p = at_of(i);
                    mp4::Packet {
                        at: base + p.at,
                        size: p.size,
                        key: p.key,
                    }
                }));
                continue;
            }
            let head = parameters(&own.video.config).ok_or(BAD)?;
            let place = extra.len() as u64;
            extra.extend(&head);
            for i in 0..count {
                let p = at_of(i);
                let at = end;
                if p.key {
                    pieces.push(Piece {
                        file: -1,
                        from: place,
                        length: head.len() as u64,
                    });
                    end += head.len() as u64;
                }
                match pieces.last_mut() {
                    // Pictures that follow each other in the file stay one piece.
                    Some(last)
                        if last.file == own.file as i64 && last.from + last.length == p.at =>
                    {
                        last.length += u64::from(p.size);
                    }
                    _ => pieces.push(Piece {
                        file: own.file as i64,
                        from: p.at,
                        length: p.size.into(),
                    }),
                }
                end += u64::from(p.size);
                packets.push(mp4::Packet {
                    at,
                    size: (end - at) as u32,
                    key: p.key,
                });
            }
        }
        let index = |base: u64| self.index(&packets, &runs, &entries, base, end);
        // Its own size does not depend on the places it holds.
        let base = index(0).len() as u64;
        let mut data = index(base);
        for piece in &mut pieces {
            if piece.file < 0 {
                piece.from += base;
            }
        }
        data.extend(&extra);
        pieces.insert(
            0,
            Piece {
                file: -1,
                from: 0,
                length: base,
            },
        );
        for packet in &mut packets {
            packet.at += base;
        }
        let (width, height) = self.size();
        let mut stream = mp4::Stream {
            video: true,
            codec: "avc1".into(),
            width,
            height,
            scale: self.fps * 1000,
            length: packets.len() as i64 * 1000,
            seconds: packets.len() as f64 / self.fps as f64,
            steps: vec![(packets.len() as u32, 1000)],
            packets,
            ..Default::default()
        };
        stream.config.clone_from(&all[0].video.config);
        Ok(Row {
            data,
            files,
            pieces,
            stream,
            #[cfg(test)]
            alike,
        })
    }
    fn size(&self) -> (u32, u32) {
        let (w, h) = self.frame().size();
        (w as u32, h as u32)
    }
    fn index(
        &self,
        packets: &[mp4::Packet],
        runs: &[(usize, usize)],
        entries: &[&[u8]],
        base: u64,
        end: u64,
    ) -> Vec<u8> {
        let count = packets.len() as u32;
        let scale = (self.fps * 1000) as u32;
        let length = count * 1000;
        let matrix = words([0x10000, 0, 0, 0, 0x10000, 0, 0, 0, 0x4000_0000]);
        let entries_box = full(
            b"stsd",
            &[&words([entries.len() as u32])[..], &entries.concat()].concat(),
        );
        let keys: Vec<u32> = (packets.iter().zip(1..))
            .filter(|(p, _)| p.key)
            .map(|(_, i)| i)
            .collect();
        // Every picture is a chunk of its own.
        let chunks: Vec<u32> = runs
            .iter()
            .flat_map(|(first, kind)| {
                let kind = if entries.len() > 1 { *kind } else { 0 };
                [*first as u32 + 1, 1, kind as u32 + 1]
            })
            .collect();
        let places: Vec<u8> = (packets.iter())
            .flat_map(|p| (base + p.at).to_be_bytes())
            .collect();
        let table = [
            entries_box,
            full(b"stts", &words([1, count, 1000])),
            full(b"stss", &words([keys.len() as u32].into_iter().chain(keys))),
            full(
                b"stsc",
                &words([runs.len() as u32].into_iter().chain(chunks)),
            ),
            full(
                b"stsz",
                &words([0, count].into_iter().chain(packets.iter().map(|p| p.size))),
            ),
            full(b"co64", &[words([count]), places].concat()),
        ]
        .concat();
        let place = full(
            b"dref",
            &[words([1]), boxed(b"url ", &[0, 0, 0, 1])].concat(),
        );
        let info = [
            boxed(b"vmhd", &[&[0, 0, 0, 1][..], &[0; 8]].concat()),
            boxed(b"dinf", &place),
            boxed(b"stbl", &table),
        ]
        .concat();
        let media = [
            full(b"mdhd", &words([0, 0, scale, length, 0x55c4_0000])),
            full(
                b"hdlr",
                b"\0\0\0\0vide\0\0\0\0\0\0\0\0\0\0\0\0VideoHandler\0",
            ),
            boxed(b"minf", &info),
        ]
        .concat();
        let (width, height) = self.size();
        let head = boxed(
            b"tkhd",
            &[
                words([3, 0, 0, 1, 0, length, 0, 0, 0, 0]),
                matrix.clone(),
                words([width << 16, height << 16]),
            ]
            .concat(),
        );
        let movie = [
            full(
                b"mvhd",
                &[
                    words([0, 0, scale, length, 0x10000, 0x0100_0000, 0, 0]),
                    matrix,
                    words([0, 0, 0, 0, 0, 0, 2]),
                ]
                .concat(),
            ),
            boxed(b"trak", &[head, boxed(b"mdia", &media)].concat()),
        ]
        .concat();
        let mut out = boxed(b"ftyp", b"isom\0\0\x02\0isomiso2avc1mp41");
        out.extend(boxed(b"moov", &movie));
        // Everything after the index is data.
        out.extend(1u32.to_be_bytes());
        out.extend(b"mdat");
        out.extend((end + 16).to_be_bytes());
        out
    }
    /// Write what `input` tells FFmpeg to open, beside the list.
    pub fn prepare(&self, path: &Path) -> io::Result<()> {
        let row = self.row(Reader::Ffmpeg)?;
        let write = |name: &str, data: &[u8]| {
            let file = path.with_extension(name);
            if std::fs::read(&file).is_ok_and(|old| old == data) {
                return Ok(());
            }
            // Two jobs can ask for it at once.
            let part = path.with_extension(format!("{name}.{}.tmp", std::process::id()));
            std::fs::write(&part, data)?;
            std::fs::rename(part, file)
        };
        write("head", &row.data)?;
        let head = path.with_extension("head");
        let files = row.pieces[1..].iter().map(|p| &row.files[p.file as usize]);
        let mut list = String::new();
        for file in std::iter::once(&head).chain(files) {
            let name = file
                .to_str()
                .filter(|n| !n.contains(['\n', '\r']))
                .ok_or(BAD)?;
            list += &format!("'file:{}'\n", name.replace('\'', "'\\''"));
        }
        write("list", list.as_bytes())
    }
}
/// How FFmpeg opens the pictures of a prepared timeline.
pub fn input(path: &Path) -> Vec<std::ffi::OsString> {
    let mut url = std::ffi::OsString::from("concatf:");
    url.push(path.with_extension("list"));
    let start = ["-protocol_whitelist", "file,concatf", "-f", "mov", "-i"];
    start.map(Into::into).into_iter().chain([url]).collect()
}

type Made = (PathBuf, Strip, Vec<bool>, std::sync::Arc<Row>);
static LAST: std::sync::Mutex<Option<Made>> = std::sync::Mutex::new(None);
/// What Windows plays for a timeline. Kept, because each cut opens it again.
/// Reading every index takes a moment, so ask in the background first.
pub fn row(path: &Path) -> Option<std::sync::Arc<Row>> {
    let strip = Strip::open(path)?;
    let waiting: Vec<_> = strip.parts.iter().map(Part::pending).collect();
    if let Some((of, was, then, row)) = &*LAST.lock().ok()?
        && (of, was, then) == (&path.to_path_buf(), &strip, &waiting)
    {
        return Some(row.clone());
    }
    let row = std::sync::Arc::new(strip.row(Reader::Windows).ok()?);
    *LAST.lock().ok()? = Some((path.into(), strip, waiting, row.clone()));
    Some(row)
}

/// The clip that a timeline begins with, or this one.
pub fn first(path: &Path) -> PathBuf {
    if is(path)
        && let Ok(last) = LAST.lock()
        && let Some((of, strip, ..)) = &*last
        && of == path
    {
        return strip.parts[0].path.clone();
    }
    path.into()
}
/// Whether `row` answers at once.
pub fn known(path: &Path) -> bool {
    LAST.lock()
        .is_ok_and(|l| l.as_ref().is_some_and(|(of, ..)| of == path))
}
/// Every timeline in this folder with when it was last changed, newest first.
pub fn all(folder: &Path) -> Vec<(PathBuf, Strip)> {
    let mut found: Vec<_> = (std::fs::read_dir(folder).into_iter().flatten().flatten())
        .filter_map(|f| Some((f.metadata().ok()?.modified().ok()?, f.path())))
        .filter_map(|(at, path)| Some((at, Strip::open(&path)?, path)))
        .collect();
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    found.into_iter().map(|(_, s, path)| (path, s)).collect()
}
/// The originals that timelines still need.
pub fn used(folder: &Path) -> std::collections::HashSet<PathBuf> {
    let parts = all(folder).into_iter().flat_map(|(_, s)| s.parts);
    parts.map(|p| p.path).collect()
}

/// Reads the joined video like a file, for our own code.
pub struct Joined {
    row: Row,
    files: Vec<std::fs::File>,
    /// Where each piece starts, and the end.
    starts: Vec<u64>,
    at: u64,
}
impl Joined {
    pub fn new(row: Row) -> io::Result<Self> {
        let files = (row.files.iter())
            .map(std::fs::File::open)
            .collect::<io::Result<_>>()?;
        let mut at = 0;
        let mut starts = vec![0];
        for piece in &row.pieces {
            at += piece.length;
            starts.push(at);
        }
        Ok(Self {
            row,
            files,
            starts,
            at: 0,
        })
    }
}
impl Read for Joined {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let i = self.starts.partition_point(|s| *s <= self.at) - 1;
        let Some(piece) = self.row.pieces.get(i).copied() else {
            return Ok(0);
        };
        let skip = self.at - self.starts[i];
        let count = ((piece.length - skip) as usize).min(out.len());
        let from = piece.from + skip;
        let got = match self.files.get_mut(piece.file as usize) {
            Some(file) => {
                file.seek(SeekFrom::Start(from))?;
                file.read(&mut out[..count])?
            }
            None => {
                let from = from as usize;
                out[..count].copy_from_slice(&self.row.data[from..from + count]);
                count
            }
        };
        self.at += got as u64;
        Ok(got)
    }
}
impl Seek for Joined {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let end = *self.starts.last().unwrap() as i64;
        let at = match to {
            SeekFrom::Start(at) => at as i64,
            SeekFrom::End(by) => end + by,
            SeekFrom::Current(by) => self.at as i64 + by,
        };
        self.at = u64::try_from(at).map_err(|_| io::ErrorKind::InvalidInput)?;
        Ok(self.at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    fn ffmpeg(args: &str, files: &[&Path]) -> Vec<u8> {
        let mut files = files.iter();
        let args = args.split_whitespace().map(|a| match a {
            "@" => files.next().unwrap().as_os_str().to_owned(),
            a => a.into(),
        });
        let out = Command::new(recorder::root().join(".tools/ffmpeg.exe"))
            .args(["-v", "error", "-y"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    }
    fn part(path: &Path) -> Part {
        let video = mp4::read(path).unwrap().swap_remove(0);
        let frame = video.frame();
        assert!(suits(&video, 60, frame));
        let turned = edit::Frame {
            upright: !frame.upright,
            ..frame
        };
        let finer = edit::Frame {
            lines: 1440,
            ..frame
        };
        assert!(!suits(&video, 60, turned) && !suits(&video, 60, finer));
        Part {
            path: path.into(),
            clip: String::new(),
            frames: video.packets.len() as i64,
            names: vec!["Game".into()],
            ready: None,
            poster: None,
        }
    }
    /// The pictures of the joined video are those of each clip, in every way
    /// of reading it, also when the clips have different headers.
    #[test]
    fn the_joined_video_has_the_pictures_of_every_clip() {
        if !recorder::root().join(".tools/ffmpeg.exe").is_file() {
            eprintln!("Skipped: FFmpeg is not in .tools");
            return;
        }
        let dir = std::env::temp_dir().join(format!("vesper-strip-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let make = |name: &str, picture: &str, more: &str| {
            let path = dir.join(name);
            ffmpeg(
                &format!(
                    "-f lavfi -i testsrc2=s=1920x1080:r=60 -vf {picture} -frames:v 30 -c:v libx264 -preset \
                     ultrafast -pix_fmt yuv420p -bf 0 -g 12 -profile:v high {more} \
                     -video_track_timescale 60000 @"
                ),
                &[&path],
            );
            path
        };
        let one = make("it's one.mp4", "null", "");
        let two = make("two.mp4", "negate", "");
        let odd = make("odd.mp4", "hflip", "-refs 4 -x264-params cabac=1:ref=4");
        let hash = |args: &str, files: &[&Path]| {
            let text = ffmpeg(&format!("{args} -map 0:v -f framemd5 -"), files);
            let text = String::from_utf8(text).unwrap();
            let lines = text.lines().filter(|l| !l.starts_with('#'));
            lines
                .map(|l| l.rsplit(' ').next().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        let high = make("high.mp4", "transpose=1", "");
        let up = make(
            "up.mp4",
            "transpose=2",
            "-refs 4 -x264-params cabac=1:ref=4",
        );
        for (files, alike, upright) in [
            (vec![&one, &two, &one], true, false),
            (vec![&one, &odd, &two], false, false),
            (vec![&high, &up, &high], false, true),
        ] {
            let strip = Strip {
                title: String::new(),
                fps: 60,
                upright,
                lines: 1080,
                parts: files.iter().map(|f| part(f)).collect(),
            };
            let wanted: Vec<_> = files.iter().flat_map(|f| hash("-i @", &[f])).collect();
            assert_eq!((strip.frames(), wanted.len()), (90, 90));
            // FFmpeg, from the start and after a jump into the second clip.
            let list = dir.join("a.strip");
            strip.prepare(&list).unwrap();
            let input = input(&list);
            let url = Path::new(input.last().unwrap());
            let read = "-protocol_whitelist file,concatf -f mov -i @";
            assert_eq!(hash(read, &[url]), wanted);
            let later = hash(&format!("-ss {:.4} {read}", 41.5 / 60.), &[url]);
            assert_eq!(later, wanted[42..]);
            // What Windows gets, written to a file.
            for reader in [Reader::Windows, Reader::Ffmpeg] {
                let row = strip.row(reader).unwrap();
                assert_eq!(row.alike, alike);
                let whole = dir.join("whole.mp4");
                let mut joined = Joined::new(row).unwrap();
                io::copy(&mut joined, &mut std::fs::File::create(&whole).unwrap()).unwrap();
                assert_eq!(hash("-i @", &[&whole]), wanted);
                let back = mp4::read(&whole);
                if let Err(why) = back {
                    assert!(!alike, "{why:?}");
                }
            }
        }
        // A clip that is not ready shows its first picture all the time.
        let poster = make("poster.mp4", "negate", "-frames:v 1");
        let mut parts = vec![part(&one), part(&two)];
        parts[1].ready = Some(dir.join("not there.mp4"));
        parts[1].poster = Some(poster);
        let strip = Strip {
            title: String::new(),
            fps: 60,
            upright: false,
            lines: 1080,
            parts,
        };
        assert!(!strip.holds(&[[0, 60]]) && strip.holds(&[[0, 30]]) && strip.missing().is_empty());
        let whole = dir.join("whole.mp4");
        let mut joined = Joined::new(strip.row(Reader::Windows).unwrap()).unwrap();
        io::copy(&mut joined, &mut std::fs::File::create(&whole).unwrap()).unwrap();
        let shown = hash("-i @", &[&whole]);
        assert_eq!(shown.len(), 60);
        assert!(shown[30..].iter().all(|h| *h == shown[30]) && shown[29] != shown[30]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
