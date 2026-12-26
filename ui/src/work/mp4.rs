//! Reads the index of an MP4 file: its streams and where each packet is.
//! Enough to check a clip without starting another program.
use super::*;
use std::io::{Seek, SeekFrom, Write};

pub struct Packet {
    pub at: u64,
    pub size: u32,
    pub key: bool,
}
#[derive(Default)]
pub struct Stream {
    pub video: bool,
    /// Four letters: avc1, hvc1, av01 or mp4a.
    pub codec: String,
    pub width: u32,
    pub height: u32,
    /// The file asks for a quarter turn, as phones do.
    pub turned: bool,
    pub rate: u32,
    pub channels: u32,
    pub name: String,
    pub scale: i64,
    pub length: i64,
    /// Seconds, after the edit list.
    pub start: f64,
    pub seconds: f64,
    /// Decoded samples before the first one that is played.
    pub lead: i64,
    /// Codec settings, as stored. Equal bytes decode the same way.
    pub config: Vec<u8>,
    /// HDR: PQ or HLG brightness, as the file says.
    pub tall: bool,
    /// The whole description of the format that they are part of.
    pub entry: Vec<u8>,
    /// Packets that share a duration, and whether any is shown out of order.
    pub steps: Vec<(u32, u32)>,
    pub reordered: bool,
    pub packets: Vec<Packet>,
}

struct Cursor<'a>(&'a [u8]);
impl<'a> Cursor<'a> {
    fn take(&mut self, count: usize) -> Done<&'a [u8]> {
        let (now, rest) = self
            .0
            .split_at_checked(count)
            .ok_or(Fail::Bad("Truncated index"))?;
        self.0 = rest;
        Ok(now)
    }
    fn short(&mut self) -> Done<u32> {
        Ok(u32::from(u16::from_be_bytes(
            self.take(2)?.try_into().unwrap(),
        )))
    }
    fn word(&mut self) -> Done<u32> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn long(&mut self) -> Done<u64> {
        Ok(u64::from_be_bytes(self.take(8)?.try_into().unwrap()))
    }
    /// Version-dependent: 64 bits in newer tables.
    fn wide(&mut self, version: u8) -> Done<u64> {
        if version == 1 {
            self.long()
        } else {
            Ok(self.word()?.into())
        }
    }
    fn table(&mut self, size: usize) -> Done<usize> {
        let count = self.word()? as usize;
        require(
            count.saturating_mul(size) <= self.0.len(),
            "Truncated table",
        )?;
        Ok(count)
    }
    fn next(&mut self) -> Done<Option<([u8; 4], Cursor<'a>)>> {
        if self.0.len() < 8 {
            return Ok(None);
        }
        let mut size = u64::from(self.word()?);
        let kind = self.take(4)?.try_into().unwrap();
        let mut head = 8;
        if size == 1 {
            size = self.long()?;
            head = 16;
        } else if size == 0 {
            size = self.0.len() as u64 + head;
        }
        let body = size.checked_sub(head).ok_or(Fail::Bad("Invalid box"))?;
        Ok(Some((kind, Cursor(self.take(body as usize)?))))
    }
    fn find(&self, path: &[&[u8; 4]]) -> Done<Option<Cursor<'a>>> {
        let mut here = Cursor(self.0);
        for name in path {
            loop {
                match here.next()? {
                    None => return Ok(None),
                    Some((kind, body)) if kind == **name => {
                        here = body;
                        break;
                    }
                    Some(_) => {}
                }
            }
        }
        Ok(Some(here))
    }
    fn need(&self, path: &[&[u8; 4]]) -> Done<Cursor<'a>> {
        self.find(path)?.ok_or(Fail::Bad("Missing index box"))
    }
    /// Skip the version and flags of a table.
    fn full(mut self) -> Done<(u8, Cursor<'a>)> {
        let version = self.take(4)?[0];
        Ok((version, self))
    }
}

/// The index and where it is in the file.
fn index(file: &mut fs::File) -> Done<(u64, Vec<u8>)> {
    let end = file.seek(SeekFrom::End(0))?;
    let mut at = 0;
    while at + 8 <= end {
        file.seek(SeekFrom::Start(at))?;
        let mut head = [0; 16];
        file.read_exact(&mut head[..8])?;
        let mut size = u64::from(u32::from_be_bytes(head[..4].try_into().unwrap()));
        let mut skip = 8;
        if size == 1 {
            file.read_exact(&mut head[8..])?;
            size = u64::from_be_bytes(head[8..].try_into().unwrap());
            skip = 16;
        } else if size == 0 {
            size = end - at;
        }
        require(size >= skip && size <= end - at, "Invalid file layout")?;
        if &head[4..8] == b"moov" {
            require(size < 256 << 20, "Index too large")?;
            let mut data = vec![0; (size - skip) as usize];
            file.read_exact(&mut data)?;
            return Ok((at + skip, data));
        }
        at += size;
    }
    Err(Fail::Bad("No index"))
}

/// The settings box of a sample entry, after its fixed fields.
fn describe(stream: &mut Stream, table: Cursor) -> Done {
    let (_, mut table) = table.full()?;
    require(table.word()? == 1, "Unexpected formats")?;
    let whole = table.0;
    let (kind, mut entry) = table.next()?.ok_or(Fail::Bad("No format"))?;
    stream.entry = whole[..whole.len() - table.0.len()].to_vec();
    stream.codec = String::from_utf8_lossy(&kind).into();
    if stream.video {
        entry.take(24)?;
        stream.width = entry.short()?;
        stream.height = entry.short()?;
        entry.take(50)?;
    } else {
        entry.take(8)?;
        let version = entry.short()?;
        entry.take(6)?;
        stream.channels = entry.short()?;
        entry.take(6)?;
        stream.rate = entry.short()?;
        entry.take(2)?;
        entry.take(if version == 1 { 16 } else { 0 })?;
    }
    if let Some(mut colours) = entry.find(&[b"colr"])?
        && colours.take(4)? == b"nclx"
    {
        colours.short()?;
        stream.tall = matches!(colours.short()?, 16 | 18);
    }
    for name in [b"avcC", b"hvcC", b"av1C", b"esds"] {
        if let Some(found) = entry.find(&[name])? {
            stream.config = found.0.to_vec();
        }
    }
    Ok(())
}

fn track(track: &Cursor, movie: i64) -> Done<Option<Stream>> {
    let media = track.need(&[b"mdia"])?;
    let (_, mut kind) = media.need(&[b"hdlr"])?.full()?;
    kind.take(4)?;
    let mut stream = Stream {
        video: match kind.take(4)? {
            b"vide" => true,
            b"soun" => false,
            _ => return Ok(None),
        },
        ..Default::default()
    };
    if let Some(head) = track.find(&[b"tkhd"])? {
        let (version, mut head) = head.full()?;
        head.take(if version == 1 { 48 } else { 36 })?;
        let first = head.word()?;
        head.take(12)?;
        stream.turned = first == 0 && head.word()? == 0;
    }
    kind.take(12)?;
    let name = kind.0.split(|v| *v == 0).next().unwrap_or_default();
    stream.name = String::from_utf8_lossy(name).into();
    let (version, mut head) = media.need(&[b"mdhd"])?.full()?;
    head.take(if version == 1 { 16 } else { 8 })?;
    stream.scale = head.word()?.into();
    require(stream.scale > 0, "No time scale")?;
    stream.length = head.wide(version)? as i64;
    stream.seconds = stream.length as f64 / stream.scale as f64;
    if let Some(edits) = track.find(&[b"edts", b"elst"])? {
        let (version, mut edits) = edits.full()?;
        let mut shown = 0;
        for i in 0..edits.table(12)? {
            let length = edits.wide(version)? as i64;
            let from = if version == 1 {
                edits.long()? as i64
            } else {
                i64::from(edits.word()? as i32)
            };
            edits.take(4)?;
            if from < 0 {
                require(i == 0, "Unexpected pause")?;
                stream.start = length as f64 / movie as f64;
            } else {
                if shown == 0 {
                    stream.lead = from;
                }
                shown += length;
            }
        }
        if shown > 0 {
            stream.seconds = stream.seconds.min(shown as f64 / movie as f64);
        }
    }
    let table = media.need(&[b"minf", b"stbl"])?;
    describe(&mut stream, table.need(&[b"stsd"])?)?;
    let (_, mut times) = table.need(&[b"stts"])?.full()?;
    let mut total = 0;
    for _ in 0..times.table(8)? {
        let step = (times.word()?, times.word()?);
        total += u64::from(step.0);
        stream.steps.push(step);
    }
    let played: u64 = stream
        .steps
        .iter()
        .map(|s| u64::from(s.0) * u64::from(s.1))
        .sum();
    stream.seconds = stream.seconds.min(played as f64 / stream.scale as f64);
    if let Some(offsets) = table.find(&[b"ctts"])? {
        let (_, mut offsets) = offsets.full()?;
        for _ in 0..offsets.table(8)? {
            offsets.word()?;
            stream.reordered |= offsets.word()? != 0;
        }
    }
    let (_, mut sizes) = table.need(&[b"stsz"])?.full()?;
    let same = sizes.word()?;
    let count = if same == 0 {
        sizes.table(4)?
    } else {
        sizes.word()? as usize
    };
    require(count as u64 == total && count < 1 << 26, "Uneven index")?;
    let (wide, mut chunks) = match table.find(&[b"stco"])? {
        Some(found) => (false, found.full()?.1),
        None => (true, table.need(&[b"co64"])?.full()?.1),
    };
    let chunk_count = chunks.table(if wide { 8 } else { 4 })?;
    let (_, mut runs) = table.need(&[b"stsc"])?.full()?;
    let run_count = runs.table(12)?;
    let mut spans = Vec::with_capacity(run_count);
    for _ in 0..run_count {
        spans.push((runs.word()? as usize, runs.word()? as usize));
        runs.word()?;
    }
    stream.packets.reserve(count);
    let mut span = 0;
    for chunk in 1..=chunk_count {
        let mut at = chunks.wide(u8::from(wide))?;
        while spans.get(span + 1).is_some_and(|next| next.0 <= chunk) {
            span += 1;
        }
        let held = spans.get(span).ok_or(Fail::Bad("Uneven index"))?.1;
        for _ in 0..held {
            require(stream.packets.len() < count, "Uneven index")?;
            let size = if same == 0 { sizes.word()? } else { same };
            stream.packets.push(Packet {
                at,
                size,
                key: true,
            });
            at += u64::from(size);
        }
    }
    require(stream.packets.len() == count, "Uneven index")?;
    if let Some(keys) = table.find(&[b"stss"])? {
        let (_, mut keys) = keys.full()?;
        for packet in &mut stream.packets {
            packet.key = false;
        }
        for _ in 0..keys.table(4)? {
            let packet = (keys.word()? as usize)
                .checked_sub(1)
                .and_then(|i| stream.packets.get_mut(i));
            packet.ok_or(Fail::Bad("Uneven index"))?.key = true;
        }
    }
    Ok(Some(stream))
}

/// How wide the picture of a file is for its height, as it is shown. Reads
/// nothing but the index.
pub fn shape(path: &Path) -> Option<f32> {
    let (_, data) = index(&mut fs::File::open(path).ok()?).ok()?;
    let mut rest = Cursor(&data);
    while let Some((kind, body)) = rest.next().ok()? {
        if &kind != b"trak" {
            continue;
        }
        let (version, mut head) = body.need(&[b"tkhd"]).ok()?.full().ok()?;
        head.take(if version == 1 { 48 } else { 36 }).ok()?;
        let first = head.word().ok()?;
        head.take(32).ok()?;
        // Sixteen bits each before and after the point. Sound has no size.
        let (w, h) = (head.word().ok()? as f32, head.word().ok()? as f32);
        if w > 0. && h > 0. {
            return Some(if first == 0 { h / w } else { w / h });
        }
    }
    None
}

/// The video and sound streams of a file, in order.
pub fn read(path: &Path) -> Done<Vec<Stream>> {
    let (_, data) = index(&mut fs::File::open(path)?)?;
    let movie = Cursor(&data);
    let (version, mut head) = movie.need(&[b"mvhd"])?.full()?;
    head.take(if version == 1 { 16 } else { 8 })?;
    let scale = i64::from(head.word()?).max(1);
    let mut streams = vec![];
    let mut rest = Cursor(&data);
    while let Some((kind, body)) = rest.next()? {
        if &kind == b"trak" {
            streams.extend(track(&body, scale)?);
        }
    }
    Ok(streams)
}

impl Stream {
    /// It has the size of a recording, in either direction.
    pub fn recorded(&self) -> bool {
        !self.turned
            && edit::LINES.contains(&self.lines())
            && self.width.max(self.height) == self.lines() * 16 / 9
    }
    /// Pixels on its short side.
    pub fn lines(&self) -> u32 {
        self.width.min(self.height)
    }
    /// The picture of a recording that suits this video best.
    pub fn frame(&self) -> edit::Frame {
        let lines = if self.recorded() { self.lines() } else { 1080 };
        edit::Frame {
            upright: self.upright(),
            lines,
        }
    }
    /// Clearly higher than wide, as it is shown. `Canvas::of` in lab/framing.h
    /// draws the same line.
    pub fn upright(&self) -> bool {
        let (w, h) = match self.turned {
            true => (self.height, self.width),
            false => (self.width, self.height),
        };
        w * 5 < h * 4
    }
    /// Frames per second, when every frame lasts equally long.
    pub fn fps(&self) -> Option<i64> {
        let step = i64::from(self.steps.first()?.1);
        (step > 0 && self.scale % step == 0 && self.steps.iter().all(|s| i64::from(s.1) == step))
            .then(|| self.scale / step)
    }
}

/// The frames of a video each second, when they all last equally long.
fn pace(stream: &Stream) -> Option<i64> {
    let step = i64::from(stream.steps.first()?.1);
    let even = stream.steps.iter().all(|s| i64::from(s.1) == step);
    (even && step > 0 && stream.scale % step == 0).then(|| stream.scale / step)
}

/// Rewrite the clock of a finished video so that TikTok reads it as 30 frames
/// a second and keeps every frame. Only sixteen bytes of the index change:
/// the units and the length in the headers of the movie and of its video. The
/// pictures and the sound stay as they are, but players that trust the frame
/// times show this file in slow motion. Returns the rate it really has, or
/// None when it has no more than 30 frames a second anyway.
///
/// The way comes from the community, not from TikTok, and may stop working.
pub fn disguise(path: &Path) -> Done<Option<i64>> {
    let before = read(path)?;
    let video = before.iter().find(|s| s.video);
    let video = video.ok_or(Fail::Bad("No video"))?;
    let rate = pace(video).ok_or(Fail::Bad("Uneven frames"))?;
    let slower = rate / 30;
    if slower < 2 {
        return Ok(None);
    }
    require(slower * 30 == rate, "Unusual frame rate")?;
    let mut file = fs::OpenOptions::new().read(true).write(true).open(path)?;
    let (base, data) = index(&mut file)?;
    let all = Cursor(&data);
    let mut heads = vec![all.need(&[b"mvhd"])?];
    let mut boxes = Cursor(&data);
    while let Some((kind, body)) = boxes.next()? {
        if &kind == b"trak" {
            let (_, mut about) = body.need(&[b"mdia", b"hdlr"])?.full()?;
            about.take(4)?;
            if about.take(4)? == b"vide" {
                heads.push(body.need(&[b"mdia", b"mdhd"])?);
            }
        }
    }
    require(heads.len() == 2, "Unexpected tracks")?;
    for head in heads {
        let (version, mut head) = head.full()?;
        head.take(if version == 1 { 16 } else { 8 })?;
        let at = base + (head.0.as_ptr() as usize - data.as_ptr() as usize) as u64;
        let (scale, length) = (head.word()?, head.wide(version)?);
        let slower = slower as u32;
        require(scale % slower == 0, "The clock cannot be divided")?;
        let mut bytes = (scale / slower).to_be_bytes().to_vec();
        let length = length.div_ceil(slower.into());
        if version == 1 {
            bytes.extend(length.to_be_bytes());
        } else {
            bytes.extend((length as u32).to_be_bytes());
        }
        file.seek(SeekFrom::Start(at))?;
        file.write_all(&bytes)?;
    }
    file.sync_all()?;
    // Everything else has to be as it was.
    let after = read(path)?;
    let same = |a: &Stream, b: &Stream| {
        let place = |s: &Stream| s.packets.iter().map(|p| (p.at, p.size)).collect::<Vec<_>>();
        a.steps == b.steps && place(a) == place(b) && (b.video || a.scale == b.scale)
    };
    require(
        after.len() == before.len() && before.iter().zip(&after).all(|(a, b)| same(a, b)),
        "The copy is damaged",
    )?;
    let now = after.iter().find(|s| s.video).and_then(pace);
    require(now == Some(30), "The copy is damaged")?;
    Ok(Some(rate))
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Compare with FFmpeg's own reader. `VESPER_TEST_CLIPS` is a folder.
    #[test]
    #[ignore]
    fn agrees_with_ffprobe() {
        let folder = std::env::var_os("VESPER_TEST_CLIPS").unwrap();
        let mut count = 0;
        for entry in fs::read_dir(folder).unwrap().flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|e| e != "mp4") {
                continue;
            }
            let fields = "stream=codec_type,codec_tag_string,width,height,channels,sample_rate,\
                          start_time,duration,duration_ts,time_base:stream_tags=handler_name:\
                          packet=stream_index,pos,size,flags,pts,dts";
            let mut args = vec!["-v", "error"];
            args.extend(LOCAL);
            args.extend(["-show_entries", fields, "-of", "json"]);
            let out = Command::new(ffprobe())
                .args(args)
                .arg(&path)
                .output()
                .unwrap();
            let theirs: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            let ours = read(&path).unwrap();
            let streams = theirs["streams"].as_array().unwrap();
            assert_eq!(streams.len(), ours.len(), "{path:?}");
            let number = |v: &serde_json::Value| match v {
                serde_json::Value::String(s) => s.parse::<f64>().unwrap(),
                v => v.as_f64().unwrap_or(0.),
            };
            for (i, (a, b)) in streams.iter().zip(&ours).enumerate() {
                assert_eq!(a["codec_type"] == "video", b.video);
                assert_eq!(a["codec_tag_string"], b.codec.as_str());
                assert_eq!(a["tags"]["handler_name"], b.name.as_str());
                assert_eq!(number(&a["width"]) as u32, b.width);
                assert_eq!(number(&a["sample_rate"]) as u32, b.rate);
                assert_eq!(number(&a["channels"]) as u32, b.channels);
                assert_eq!(a["time_base"], format!("1/{}", b.scale));
                assert!((number(&a["start_time"]) - b.start).abs() < 0.002);
                let length = number(&a["duration"]);
                assert!(
                    (length - b.seconds).abs() < 0.003,
                    "{path:?} {length} {}",
                    b.seconds
                );
                let packets: Vec<_> = theirs["packets"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|p| p["stream_index"] == i)
                    .collect();
                assert_eq!(packets.len(), b.packets.len(), "{path:?}");
                for (p, q) in packets.iter().zip(&b.packets) {
                    assert_eq!(number(&p["pos"]) as u64, q.at);
                    assert_eq!(number(&p["size"]) as u32, q.size);
                    assert_eq!(p["flags"].as_str().unwrap().contains('K'), q.key);
                }
                let moved = b.video && packets.iter().any(|p| p["pts"] != p["dts"]);
                assert_eq!(moved, b.reordered, "{path:?}");
            }
            count += 1;
        }
        println!("{count} files");
        assert!(count > 0);
    }
}
