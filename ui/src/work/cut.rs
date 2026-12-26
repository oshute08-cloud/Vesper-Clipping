//! Cuts a recording on any frame while keeping almost all of its own packets.
//! A cut that starts between keyframes needs a new keyframe. Only the frames
//! from there to the next recorded keyframe are encoded again. Everything
//! after it is copied byte for byte and costs no encoding.
use super::{media::*, *};
use std::{
    collections::HashMap,
    io::{Seek, SeekFrom, Write},
    process::ChildStdin,
    sync::atomic::AtomicUsize,
};

const START: [u8; 4] = [0, 0, 0, 1];
/// Keeps two neighbouring keyframes apart.
const DELIMITER: [u8; 6] = [0, 0, 0, 1, 9, 0xf0];
const HEADS: usize = 3;
const OTHER: Fail = Fail::Bad("The recording needs a full encode");

struct Bits {
    data: Vec<u8>,
    at: usize,
}
impl Bits {
    fn new(data: &[u8]) -> Self {
        // Remove the bytes that keep start codes out of the data.
        let mut plain: Vec<u8> = Vec::with_capacity(data.len());
        let mut zeros = 0;
        for byte in data {
            if zeros == 2 && *byte == 3 {
                zeros = 0;
                continue;
            }
            zeros = if *byte == 0 { (zeros + 1).min(2) } else { 0 };
            plain.push(*byte);
        }
        Self { data: plain, at: 0 }
    }
    fn take(&mut self, count: u32) -> Done<u32> {
        let mut value = 0;
        for _ in 0..count {
            let byte = self.data.get(self.at >> 3).ok_or(OTHER)?;
            value = value << 1 | u32::from(byte >> (7 - self.at % 8) & 1);
            self.at += 1;
        }
        Ok(value)
    }
    fn golomb(&mut self) -> Done<u32> {
        let mut zeros = 0;
        while self.take(1)? == 0 {
            zeros += 1;
            if zeros > 31 {
                return Err(OTHER);
            }
        }
        Ok(((1u64 << zeros) - 1) as u32 + self.take(zeros)?)
    }
}
/// Everything a decoder needs to read pictures. Leaves out display hints.
fn picture_rules(sps: &[u8]) -> Done<Vec<u32>> {
    let mut bits = Bits::new(sps.get(1..).ok_or(OTHER)?);
    let mut rules = vec![bits.take(8)?, bits.take(8)?, bits.take(8)?, bits.golomb()?];
    // Chroma, two depths, bypass and scaling lists.
    for _ in 0..3 {
        rules.push(bits.golomb()?);
    }
    rules.extend([bits.take(1)?, bits.take(1)?]);
    if rules[0] != 100 || rules[4] != 1 || rules[8] != 0 {
        return Err(OTHER);
    }
    rules.push(bits.golomb()?);
    let order = bits.golomb()?;
    rules.push(order);
    match order {
        0 => rules.push(bits.golomb()?),
        1 => return Err(OTHER),
        _ => {}
    }
    // References, gaps, width, height, frame coding, inference and cropping.
    rules.extend([
        bits.golomb()?,
        bits.take(1)?,
        bits.golomb()?,
        bits.golomb()?,
    ]);
    if bits.take(1)? == 0 {
        return Err(OTHER);
    }
    rules.push(bits.take(1)?);
    let cropped = bits.take(1)?;
    rules.push(cropped);
    if cropped == 1 {
        for _ in 0..4 {
            rules.push(bits.golomb()?);
        }
    }
    Ok(rules)
}

/// The units of a stream with start codes.
fn split(stream: &[u8]) -> Vec<&[u8]> {
    let mut units = vec![];
    let (mut from, mut at) = (None, 0);
    while at + 3 <= stream.len() {
        if stream[at..at + 3] != [0, 0, 1] {
            at += 1;
            continue;
        }
        let end = if at > 0 && stream[at - 1] == 0 {
            at - 1
        } else {
            at
        };
        units.extend(from.map(|from: usize| &stream[from.min(end)..end]));
        at += 3;
        from = Some(at);
    }
    units.extend(from.map(|from| &stream[from..]));
    units.retain(|u| !u.is_empty());
    units
}
fn kind(unit: &[u8]) -> u8 {
    unit[0] & 31
}
fn headers(units: &[&[u8]]) -> Done<(Vec<u8>, Vec<u8>)> {
    let find = |wanted| {
        units
            .iter()
            .rfind(|u| kind(u) == wanted)
            .map(|u| u.to_vec())
    };
    Ok((find(7).ok_or(OTHER)?, find(8).ok_or(OTHER)?))
}
fn parameters(path: &Path) -> Done<(Vec<u8>, Vec<u8>)> {
    let mut args = words("-v error -nostdin");
    args.extend(input(path));
    args.extend(words(
        "-map 0:v:0 -c copy -frames:v 1 -bsf:v h264_mp4toannexb -f h264 pipe:1",
    ));
    headers(&split(&run(&ffmpeg(), args, 60, QUIET)?))
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct Piece {
    copied: bool,
    span: [i64; 2],
}
/// Divide spans into frames to encode and frames to copy.
fn pieces(spans: &[[i64; 2]], keys: &[i64]) -> Vec<Piece> {
    let mut plan = vec![];
    for &[a, b] in spans {
        let next = keys.iter().copied().find(|k| *k >= a);
        let middle = next.unwrap_or(b).min(b);
        for (copied, span) in [(false, [a, middle]), (true, [middle, b])] {
            if span[0] < span[1] {
                plan.push(Piece { copied, span });
            }
        }
    }
    plan
}

/// Prepares the encoded beginnings, then feeds one continuous stream.
pub struct Cutter {
    path: PathBuf,
    packets: Vec<mp4::Packet>,
    plan: Vec<Piece>,
    fps: i64,
    sps: Vec<u8>,
    pps: Vec<u8>,
    /// The encoded beginnings. A piece can be there more than once.
    heads: HashMap<[i64; 2], Vec<u8>>,
    /// For a timeline of several clips. Their packets are in this row.
    row: Option<strip::Row>,
}
trait Source: Read + Seek {}
impl<T: Read + Seek> Source for T {}
impl Cutter {
    pub fn new(path: &Path, fps: i64, spans: &[[i64; 2]]) -> Done<Self> {
        let mut row = match strip::Strip::open(path) {
            Some(strip) => Some(strip.row(strip::Reader::Windows)?),
            None => None,
        };
        let packets = match &mut row {
            Some(row) => std::mem::take(&mut row.stream.packets),
            None => mp4::read(path)?.swap_remove(0).packets,
        };
        let keys: Vec<_> = (0..packets.len() as i64)
            .filter(|i| packets[*i as usize].key)
            .collect();
        let plan = pieces(spans, &keys);
        let count = |p: &Piece| p.span[1] - p.span[0];
        let encoded: i64 = plan.iter().filter(|p| !p.copied).map(count).sum();
        let total: i64 = plan.iter().map(count).sum();
        // Mostly encoding anyway. One pass is simpler and as quick.
        if encoded * 10 > total * 6 && total > fps {
            return Err(OTHER);
        }
        let (sps, pps) = parameters(path)?;
        let mut cutter = Self {
            path: path.into(),
            packets,
            plan,
            fps,
            sps,
            pps,
            heads: HashMap::new(),
            row,
        };
        cutter.prepare()?;
        Ok(cutter)
    }
    /// Frames of the result that must be keyframes.
    pub fn starts(&self) -> Vec<i64> {
        let mut at = 0;
        let mut found = vec![];
        for piece in &self.plan {
            found.push(at);
            at += piece.span[1] - piece.span[0];
        }
        found
    }
    fn prepare(&mut self) -> Done {
        let rules = picture_rules(&self.sps)?;
        let spans: Vec<_> = self.plan.iter().filter(|p| !p.copied).collect();
        let next = AtomicUsize::new(0);
        let made = Mutex::new(vec![]);
        let result = thread::scope(|scope| {
            let workers: Vec<_> = (0..HEADS.min(spans.len()))
                .map(|_| {
                    scope.spawn(|| -> Done {
                        while let Some(piece) = spans.get(next.fetch_add(1, Ordering::Relaxed)) {
                            let head = self.head(piece.span, &rules)?;
                            made.lock().unwrap().push((piece.span, head));
                        }
                        Ok(())
                    })
                })
                .collect();
            workers
                .into_iter()
                .try_for_each(|w| w.join().unwrap_or(Err(OTHER)))
        });
        result?;
        self.heads = made.into_inner().unwrap().into_iter().collect();
        Ok(())
    }
    /// A short run of pictures that decodes with the recording's own headers.
    fn head(&self, [start, end]: [i64; 2], rules: &[u32]) -> Done<Vec<u8>> {
        let mut args = words("-v error -xerror -nostdin");
        if start > 0 {
            let at = (start as f64 - 0.5) / self.fps as f64;
            args.extend(words(&format!("-ss {at:.6}")));
        }
        args.extend(input(&self.path));
        let level = self.sps[3];
        args.extend(words(&format!(
            "-map 0:v:0 -frames:v {} -fps_mode passthrough -c:v h264_nvenc -preset p4 -tune hq \
             -rc vbr -cq 18 -b:v 0 -maxrate 100M -bufsize 200M -bf 0 -g {} -profile:v high \
             -level {}.{} -pix_fmt yuv420p {COLOURS} -f h264 pipe:1",
            end - start,
            self.fps,
            level / 10,
            level % 10,
        )));
        let out = run(&ffmpeg(), coder::recorded(args), 60, QUIET)?;
        let units = split(&out);
        let (sps, pps) = headers(&units)?;
        let slices: Vec<_> = units.iter().filter(|u| matches!(kind(u), 1 | 5)).collect();
        if pps != self.pps
            || picture_rules(&sps)? != rules
            || slices.len() as i64 != end - start
            || kind(slices[0]) != 5
        {
            return Err(OTHER);
        }
        Ok(slices
            .iter()
            .flat_map(|u| [&START[..], u])
            .collect::<Vec<_>>()
            .concat())
    }
    /// Write the whole video with start codes.
    pub fn feed(&mut self, pipe: &mut ChildStdin) -> Done {
        let head = [&DELIMITER[..], &START, &self.sps, &START, &self.pps].concat();
        let mut source: Box<dyn Source> = match self.row.take() {
            Some(row) => Box::new(strip::Joined::new(row)?),
            None => Box::new(fs::File::open(&self.path)?),
        };
        let mut data = vec![];
        for piece in &self.plan {
            pipe.write_all(&head)?;
            let [a, b] = piece.span;
            if !piece.copied {
                let encoded = self.heads.get(&piece.span).ok_or(OTHER)?;
                pipe.write_all(encoded)?;
                continue;
            }
            for (i, packet) in self.packets[a as usize..b as usize].iter().enumerate() {
                if i % 64 == 0 {
                    checkpoint()?;
                }
                data.resize(packet.size as usize, 0);
                source.seek(SeekFrom::Start(packet.at))?;
                source.read_exact(&mut data)?;
                pipe.write_all(&convert(&data)?)?;
            }
        }
        Ok(())
    }
}
/// Swap the length before each unit for a start code. Keep only pictures, and
/// the headers inside a row of clips that were encoded differently.
fn convert(mut data: &[u8]) -> Done<Vec<u8>> {
    let mut out = Vec::with_capacity(data.len());
    while let Some((size, rest)) = data.split_first_chunk::<4>() {
        let size = u32::from_be_bytes(*size) as usize;
        let (unit, rest) = rest
            .split_at_checked(size)
            .filter(|(unit, _)| !unit.is_empty())
            .ok_or(Fail::Bad("Invalid picture data"))?;
        if matches!(kind(unit), 1 | 5 | 7 | 8) {
            out.extend(START);
            out.extend(unit);
        }
        data = rest;
    }
    require(data.is_empty(), "Invalid picture data")?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_frames_before_a_keyframe_are_encoded() {
        let piece = |copied, a, b| Piece {
            copied,
            span: [a, b],
        };
        assert_eq!(
            pieces(&[[37, 151], [203, 204], [240, 480]], &[0, 120, 240, 360]),
            [
                piece(false, 37, 120),
                piece(true, 120, 151),
                piece(false, 203, 204),
                piece(true, 240, 480)
            ]
        );
    }
    #[test]
    fn units_and_lengths() {
        let stream = [0, 0, 0, 1, 0x67, 1, 0, 0, 1, 0x65, 2, 3, 0, 0, 0, 1, 0x41];
        assert_eq!(split(&stream), [&[0x67, 1][..], &[0x65, 2, 3], &[0x41]]);
        let data = [0, 0, 0, 2, 6, 9, 0, 0, 0, 3, 0x65, 7, 8];
        assert_eq!(convert(&data).unwrap(), [0, 0, 0, 1, 0x65, 7, 8]);
        let own = [0, 0, 0, 2, 0x67, 9, 0, 0, 0, 1, 0x65];
        assert_eq!(
            convert(&own).unwrap(),
            [0, 0, 0, 1, 0x67, 9, 0, 0, 0, 1, 0x65]
        );
        assert!(convert(&data[..12]).is_err() && convert(&[0, 0, 0, 0]).is_err());
    }
    #[test]
    fn damaged_headers_are_refused() {
        for size in 0..12 {
            assert!(picture_rules(&vec![0x67; size]).is_err());
        }
    }
}
