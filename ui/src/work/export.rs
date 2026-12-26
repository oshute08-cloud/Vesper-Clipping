//! Exports one Studio edit to a new file. The source is only ever read.
//!
//! Spans are half-open ranges of source frames, in order. Exact mode encodes
//! the picture again only where a cut falls between keyframes, and everywhere
//! if that is not possible. Copy mode keeps the recorded packets, so every
//! span must start on a keyframe. Sound is cut on the sample grid and encoded
//! once in both modes. A look renders one finished video for sharing instead.
use super::{media::*, *};
use crate::export::Order;
use edit::{Fade, Look, Pace, Part, Sound};
use std::ffi::OsString;

const RATE: i64 = sound::RATE;
type Span = [i64; 2];

fn sample(frame: i64, fps: i64) -> i64 {
    (frame as f64 * RATE as f64 / fps as f64).round_ties_even() as i64
}

/// Measure how loud each separate track is in the recorded Mix. The mixer's
/// levels are not stored in the clip. Without them a rebuilt Mix would change
/// tracks that the edit left alone.
pub fn recorded_mix(path: &Path, names: &[&str]) -> Done<Vec<f64>> {
    let game = names.contains(&"Game");
    let usual = |name: &&str| {
        if game && sound::quieter(name) {
            0.5
        } else {
            1.
        }
    };
    let mut weights: Vec<f64> = names.iter().map(usual).collect();
    let mut tracks = vec![];
    for i in 0..=names.len() {
        // Average both sides explicitly. FFmpeg's own way changes the level.
        let mono = if i > 0 && names[i - 1] == "Mic" {
            "anull"
        } else {
            "pan=mono|c0=.5*c0+.5*c1"
        };
        tracks.push(samples(path, i, mono)?);
    }
    let count = tracks.iter().map(Vec::len).min().unwrap_or(0);
    if count == 0 {
        return Ok(weights);
    }
    let dot = |a: &[i16], b: &[i16]| -> f64 {
        let all = a[..count].iter().zip(&b[..count]);
        all.map(|(a, b)| i64::from(*a) * i64::from(*b)).sum::<i64>() as f64
    };
    let (mix, tracks) = tracks.split_first().unwrap();
    // A track that is practically silent says nothing about its level.
    let heard: Vec<usize> = (0..tracks.len())
        .filter(|i| dot(&tracks[*i], &tracks[*i]) / count as f64 > 100.)
        .collect();
    let mut rows: Vec<Vec<f64>> = heard
        .iter()
        .map(|i| {
            let others = heard.iter().map(|j| dot(&tracks[*i], &tracks[*j]));
            others.chain([dot(&tracks[*i], mix)]).collect()
        })
        .collect();
    for c in 0..rows.len() {
        let size = |r: &usize| rows[*r][c].abs();
        let pivot = (c..rows.len())
            .max_by(|a, b| size(a).total_cmp(&size(b)))
            .unwrap();
        rows.swap(c, pivot);
        let lead = rows[c][c];
        if lead.abs() < 1. {
            return Ok(weights);
        }
        rows[c].iter_mut().for_each(|v| *v /= lead);
        let base = rows[c].clone();
        for (r, row) in rows.iter_mut().enumerate() {
            let factor = row[c];
            if r != c {
                row.iter_mut()
                    .zip(&base)
                    .for_each(|(a, b)| *a -= factor * b);
            }
        }
    }
    for (i, row) in heard.iter().zip(&rows) {
        let level = row[row.len() - 1];
        weights[*i] = ((level * 100.).round() / 100.).clamp(0., 2.);
    }
    Ok(weights)
}

/// The filters for the sound, and the tracks they produce with their labels.
struct Heard {
    graph: Vec<String>,
    tracks: Vec<(String, String)>,
}
/// What the sound of an edit is made from.
struct Job<'a> {
    source: &'a Path,
    /// Set when the source is a timeline of several clips.
    line: Option<&'a line::Line>,
    names: &'a [String],
    sounds: &'a [Sound],
    parts: &'a [Part],
    fps: i64,
    frames: i64,
    /// Finished time, when pieces have speeds of their own.
    pace: Option<&'a Pace>,
}
impl Job<'_> {
    /// FFmpeg's inputs with the sound, and their number.
    fn heard(&self) -> (Args, usize) {
        match self.line {
            Some(line) => (line.inputs(), line.sources.len()),
            None => (input(self.source), 1),
        }
    }
    fn sound(&self, name: &str) -> &Sound {
        self.sounds.iter().find(|s| s.name == name).unwrap()
    }
    /// `input` is the number of FFmpeg's input with the recording. The parts
    /// cover the same frames as the picture, but neighbours stay separate so
    /// that each keeps its own fades.
    fn graph(&self, input: usize) -> Done<Heard> {
        let (fps, parts) = (self.fps, self.parts);
        let routes: Vec<&str> = self
            .names
            .iter()
            .map(String::as_str)
            .filter(|n| *n != "Mix")
            .collect();
        let kept: Vec<&str> = routes
            .iter()
            .copied()
            .filter(|n| !self.sound(n).muted)
            .collect();
        let changed = kept.len() != routes.len()
            || routes.iter().any(|n| self.sound(n).level != 100)
            || (parts.iter()).any(|p| p.fades.iter().any(|f| *f != [0, 0]))
            || (0..self.sounds.len()).any(|i| parts.iter().any(|p| p.shot.volume(i) != 1.));
        let mut graph = vec![];
        let mut used: Vec<String> = vec![];
        let mut cut = |graph: &mut Vec<String>, name: &str, label: &str| {
            let track = self.names.iter().position(|n| n == name).unwrap();
            let from = if self.line.is_some() {
                used.push(name.into());
                format!("[a{}]", used.len() - 1)
            } else {
                format!("[{input}:a:{track}]")
            };
            let pads: String = (0..parts.len()).map(|k| format!("[{label}{k}]")).collect();
            graph.push(format!(
                "{from}apad,atrim=end_sample={},asplit={}{pads}",
                sample(self.frames, fps),
                parts.len()
            ));
            let fades = self.sounds.iter().position(|s| s.name == name);
            for (k, part) in parts.iter().enumerate() {
                let [a, b] = part.span;
                let (start, end) = (sample(a, fps), sample(b, fps));
                let [rise, fall] = fades
                    .and_then(|i| part.fades.get(i))
                    .copied()
                    .unwrap_or_default();
                let mut shape = String::new();
                if rise > 0 {
                    let length = sample(a + rise, fps) - start;
                    shape += &format!(",afade=t=in:ss=0:ns={length}");
                }
                if fall > 0 {
                    let at = sample(b - fall, fps);
                    shape += &format!(",afade=t=out:ss={}:ns={}", at - start, end - at);
                }
                // The Mix is only cut when nothing was changed.
                if let Some(track) = fades {
                    let own = part.shot.volume(track);
                    let was = (k.checked_sub(1).map(|k| &parts[k]))
                        .filter(|p| p.span[1] == a)
                        .map_or(own, |p| p.shot.volume(track));
                    let most = own.max(was);
                    if own != was {
                        // The filter only takes levels up to 1.
                        shape += &format!(
                            ",afade=t=in:ss=0:ns={}:silence={}:unity={}",
                            crate::listen::swell(end - start),
                            was / most,
                            own / most
                        );
                    }
                    if most != 1. {
                        shape += &format!(",volume={most}:precision=float");
                    }
                }
                if let Some(pace) = self.pace {
                    let time = |i: usize| (pace.start(i) * RATE as f64).round() as i64;
                    let end = if k + 1 < parts.len() {
                        time(k + 1)
                    } else {
                        (pace.length() * RATE as f64).round() as i64
                    };
                    let length = (end - time(k)).max(1);
                    // Silent while the picture stands still.
                    let still = (part.shot.still() * RATE as f64).round() as i64;
                    let playing = (length - still).max(1) as f64;
                    let speed = (b - a) as f64 * RATE as f64 / fps as f64 / playing;
                    if (speed - 1.).abs() > 1e-4 {
                        shape += &format!(",{}", look::tempo(speed));
                    }
                    // Stretched sound does not fit the next piece exactly, which
                    // would click where the recording goes on.
                    let other = |at: usize| (parts[at].shot.speed, parts[at].shot.still());
                    let edge = |at: usize, before: usize| {
                        parts[before].span[1] == parts[at].span[0] && other(before) != other(at)
                    };
                    let quick = 240.min(length / 4);
                    if k > 0 && edge(k, k - 1) {
                        shape += &format!(",afade=t=in:ss=0:ns={quick}");
                    }
                    if k + 1 < parts.len() && edge(k + 1, k) {
                        let from = playing as i64 - quick;
                        shape += &format!(
                            ",apad=whole_len={0},atrim=end_sample={0},afade=t=out:ss={from}:ns={quick}",
                            playing as i64
                        );
                    }
                    if still > 0 {
                        // The delay gives its last block a random time now and
                        // then, so count the samples again.
                        shape += &format!(",adelay={still}S:all=1,asetpts=N/SR/TB");
                    }
                    shape += &format!(",apad=whole_len={length},atrim=end_sample={length}");
                }
                graph.push(format!(
                    "[{label}{k}]atrim=start_sample={start}:end_sample={end},\
                     asetpts=PTS-STARTPTS{shape}[{label}{k}c]"
                ));
            }
            let pads: String = (0..parts.len()).map(|k| format!("[{label}{k}c]")).collect();
            graph.push(format!("{pads}concat=n={}:v=0:a=1[{label}]", parts.len()));
        };
        let has_mix = self.names.iter().any(|n| n == "Mix");
        let rebuilt = has_mix && changed && kept.len() > 1;
        let weights = if rebuilt {
            match self.line {
                Some(line) => line.mix(&routes)?,
                None => recorded_mix(self.source, &routes)?,
            }
        } else {
            vec![1.; routes.len()]
        };
        let mut tracks = vec![];
        for (i, name) in kept.iter().enumerate() {
            cut(&mut graph, name, &format!("t{i}x"));
            let level = f64::from(self.sound(name).level) / 100.;
            let track = self.sounds.iter().position(|s| s.name == **name).unwrap();
            let most = parts
                .iter()
                .map(|p| p.shot.volume(track))
                .fold(0., f32::max);
            let limit = if level * f64::from(most) > 1. {
                ",alimiter=latency=1"
            } else {
                ""
            };
            let gain = format!("volume={level}:precision=float{limit}");
            tracks.push((name.to_string(), format!("[t{i}]")));
            if rebuilt {
                let wide = if *name == "Mic" {
                    "pan=stereo|c0=c0|c1=c0,"
                } else {
                    ""
                };
                let at = routes.iter().position(|r| r == name).unwrap();
                graph.push(format!("[t{i}x]asplit=2[t{i}y][t{i}z]"));
                graph.push(format!("[t{i}y]{gain}[t{i}]"));
                graph.push(format!(
                    "[t{i}z]{wide}volume={}:precision=float[m{i}]",
                    weights[at] * level
                ));
            } else {
                graph.push(format!("[t{i}x]{gain}[t{i}]"));
            }
        }
        if kept.len() > 1 {
            if rebuilt {
                let all: String = (0..kept.len()).map(|i| format!("[m{i}]")).collect();
                graph.push(format!(
                    "{all}amix=inputs={}:normalize=0,alimiter=latency=1[mix]",
                    kept.len()
                ));
            } else {
                cut(&mut graph, "Mix", "mix");
            }
            tracks.insert(0, ("Mix".into(), "[mix]".into()));
        }
        if let Some(line) = self.line {
            let used: Vec<_> = used.iter().map(String::as_str).collect();
            graph.extend(append::sounds(&line.sources, &used, fps, input));
        }
        Ok(Heard { graph, tracks })
    }
}

/// Filters that join exact frame ranges as [v], and their inputs. `extra`
/// holds a filter for each range which makes frames at the given rate.
fn cut_video(
    source: &Path,
    spans: &[Span],
    fps: i64,
    extra: Option<(&[String], i64)>,
    tails: &[Tail],
) -> (Vec<String>, Args, usize) {
    let (mut graph, mut inputs, mut all) = (vec![], vec![], String::new());
    let mut count = spans.len();
    for (i, [a, b]) in spans.iter().enumerate() {
        if *a > 0 {
            let at = (*a as f64 - 0.5) / fps as f64;
            inputs.extend(words(&format!("-ss {at:.6}")));
        }
        let length = (b - a + 2) as f64 / fps as f64;
        inputs.extend(words(&format!("-t {length:.6}")));
        inputs.extend(input(source));
        let extra = extra.map_or(String::new(), |(all, _)| format!(",{}", all[i]));
        let main = format!("[{i}:v:0]trim=end_frame={},setpts=N/({fps}*TB)", b - a);
        if let Some(tail) = tails.iter().find(|t| t.span == i) {
            // What followed the piece before fades away over this one. Both
            // keep their colours: a free choice here once gave 4:4:4 pictures.
            let kind = format!("settb=1/{fps},setpts=N,fps={fps},format=yuv420p|yuvj420p");
            graph.push(format!("{main},{kind}[w{i}]"));
            graph.push(format!(
                "[{count}:v:0]trim=end_frame={},tpad=stop_mode=clone:stop=-1,trim=end_frame={},\
                 {kind}[t{i}]",
                tail.read, tail.frames
            ));
            graph.push(format!(
                "[t{i}][w{i}]xfade=transition=fade:duration={:.6}:offset=0,\
                 format=yuv420p|yuvj420p,settb=1/{fps}000,setpts=N*1000{extra}[v{i}]",
                tail.frames as f64 / fps as f64
            ));
            count += 1;
        } else {
            graph.push(format!("{main}{extra}[v{i}]"));
        }
        all += &format!("[v{i}]");
    }
    // Number frames after joining. A one-frame span has no known duration, so
    // the next one would otherwise replace it.
    let made = extra.map_or(fps, |(_, rate)| rate);
    graph.push(format!(
        "{all}concat=n={}:v=1:a=0,setpts=N/({made}*TB),fps={made}[v]",
        spans.len()
    ));
    for tail in tails {
        let at = (tail.from as f64 - 0.5).max(0.) / fps as f64;
        let length = (tail.read + 2) as f64 / fps as f64;
        inputs.extend(words(&format!("-ss {at:.6} -t {length:.6}")));
        inputs.extend(input(source));
    }
    (graph, inputs, count)
}
/// Frames that go on under the start of a range which begins with a blend.
struct Tail {
    span: usize,
    from: i64,
    frames: i64,
    /// How many of them there are.
    read: i64,
}
/// The blends between these ranges, which each hold one or more whole parts.
fn tails(spans: &[Span], parts: &[Part], look: &Look, fps: i64, ends: &[i64]) -> Vec<Tail> {
    let (mut found, mut at) = (vec![], 0);
    for (i, pair) in spans.windows(2).enumerate() {
        let [_, end] = pair[0];
        // The part after those in this range. Others can start on its frame.
        while parts.get(at).is_some_and(|p| p.span[1] != end) {
            at += 1;
        }
        at += 1;
        let part = parts.get(at);
        let Some(part) = part.filter(|p| p.shot.enter == edit::Enter::Blend && p.shot.hold == 0)
        else {
            continue;
        };
        // Its finished length does not depend on the speed of the piece.
        let speed = f64::from(look.speed * part.shot.speed) / 10000.;
        let wanted = (edit::BLEND * fps as f64 * speed).round() as i64;
        let length = wanted.min(part.span[1] - part.span[0]);
        if end != pair[1][0] && length > 1 {
            // No further than its clip goes. Its last picture then stays.
            let last = ends.iter().copied().find(|e| *e >= end).unwrap_or(end);
            let from = end.min(last - 1);
            found.push(Tail {
                span: i + 1,
                from,
                frames: length,
                read: length.min(last - from),
            });
        }
    }
    found
}

/// Decoded frames through the graphics tool, as a pipe for the encoder.
struct Finisher {
    children: Vec<Child>,
}
impl Finisher {
    fn start(inputs: &Args, graph: &[String], args: &Args) -> Done<(Self, Stdio)> {
        let (frames, raw) = link()?;
        let decoder = Command::new(ffmpeg())
            .args(words("-v error -xerror -nostdin -n -filter_threads 4"))
            .args(inputs)
            .arg("-filter_complex")
            .arg(format!("{};[v]format=nv12[raw]", graph.join(";")))
            .args(words("-map [raw] -f rawvideo pipe:1"))
            .creation_flags(QUIET)
            .stdin(Stdio::null())
            .stdout(raw)
            .stderr(Stdio::null())
            .spawn()?;
        let mut all = Self {
            children: vec![decoder],
        };
        let (pictures, output) = link()?;
        let made = Command::new(tool("enhance.exe"))
            .args(args)
            .creation_flags(QUIET)
            .stdin(frames)
            .stdout(output)
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| Fail::Tool)?;
        all.children.push(made);
        Ok((all, pictures))
    }
    /// Whether the tool made every frame it was asked for.
    fn finish(&mut self) -> Done {
        if ended(&self.children[1], Duration::from_secs(30)) && self.children[1].wait()?.success() {
            Ok(())
        } else {
            Err(Fail::Tool)
        }
    }
}
impl Drop for Finisher {
    fn drop(&mut self) {
        for child in self.children.iter_mut().rev() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Each cutout as a video of its own. It gets the same cuts, speeds, blur and
/// colours, and starts from the recording, so it stays as sharp as that.
fn cut_out(
    job: &Job,
    look: &Look,
    spans: &[Span],
    ((width, height), rate): ((i64, i64), i64),
    work: &Path,
    simple: bool,
) -> Done<Vec<look::Filmed>> {
    use crate::inputs::Floating;
    let mut made = vec![];
    for (i, cutout) in look.cutouts.iter().enumerate() {
        let [x, y, w, h] = cutout.lies(width as f32, height as f32);
        // The graphics tool makes nothing smaller.
        let [w, h] = [w, h].map(|v| look::even(v.into()).max(64));
        let own = Look {
            cut: Some((cutout.area, (w, h))),
            rate: rate as u32,
            megabytes: 0,
            // Worked on once more, so with more detail.
            hdr: true,
            av1: false,
            songs: vec![],
            layers: vec![],
            keys: None,
            cam: None,
            cutouts: vec![],
            ending: false,
            ..look.clone()
        };
        let job = Job {
            names: &[],
            sounds: &[],
            ..*job
        };
        let folder = work.join(format!("cutout{i}"));
        fs::create_dir_all(&folder)?;
        let video = folder.join("cutout.mp4");
        let _ = fs::remove_file(&video);
        finished(&job, &own, spans, &folder, &video, simple)?;
        let corner = cutout.corner(w as f32, h as f32);
        let mask = look::mask(folder.join("mask.png"), (w as u32, h as u32), corner)?;
        made.push(look::Filmed {
            video,
            mask,
            at: [x, y].map(|v| v.round() as i64),
            when: String::new(),
        });
    }
    Ok(made)
}
/// One finished video with a single sound track.
fn finished(
    job: &Job,
    look: &Look,
    spans: &[Span],
    work: &Path,
    output: &Path,
    simple: bool,
) -> Done {
    let (fps, source) = (job.fps, job.source);
    let count: i64 = spans.iter().map(|[a, b]| b - a).sum();
    let speed = f64::from(look.speed) / 100.;
    let lengths = job
        .parts
        .iter()
        .map(|p| (p.span[1] - p.span[0], p.shot.speed, p.shot.still()));
    let pace = Pace::new(lengths, look.speed, fps as f64);
    let own = (job.parts.iter()).any(|p| p.shot.speed != 100 || p.shot.hold > 0);
    let job = &Job {
        pace: own.then_some(&pace),
        ..*job
    };
    let seconds = pace.length();
    let timeout = 180 + (count as f64 / fps as f64) as i64 * 20;
    let (mut kilobits, mut short) = (0, i64::from(look.height));
    let mut rate = fps.min(look.rate.into());
    if look.megabytes > 0 {
        let (most, side, best) = look::budget(look.megabytes, seconds).ok_or(Fail::TooLong)?;
        (kilobits, short, rate) = (most, short.min(side), rate.min(best));
    }
    let size = (look.cut).map_or_else(|| look::canvas(&look.shape, short), |c| c.1);
    let total = ((seconds * rate as f64).round_ties_even() as i64).max(1);
    let plan = look::plan(look, size, (spans, job.parts), fps, rate, total);
    // A blend holds the last picture where a clip ends. The next one in the
    // timeline has nothing to do with it.
    let ends = job.line.map_or(vec![job.frames], |l| l.strip.starts());
    let blends = |spans: &[Span]| tails(spans, job.parts, look, fps, &ends);
    let (pictures, cuts, used) = cut_video(source, spans, fps, None, &blends(spans));
    let inner = plan.as_ref().map_or(size, |p| p.size);
    // What comes from the tool, and how it gets larger after that.
    let (mut raw, mut enlarge) = (inner, String::new());
    let tool = match &plan {
        Some(plan) if !simple => {
            if let Some((size, filters)) = plan.enlarger() {
                (raw, enlarge) = (size, filters + ",");
            }
            Some(plan.arguments(raw, work)?)
        }
        _ => None,
    };
    let (mut graph, mut inputs, first, mut next);
    if tool.is_some() {
        graph = vec![];
        inputs = words(&format!(
            "-f rawvideo -pix_fmt nv12 -s {}x{} -r {rate} -color_range tv -colorspace bt709 \
             -i pipe:0",
            raw.0, raw.1
        ));
        first = format!("[0:v]{enlarge}");
        next = 1;
    } else {
        let stand_in = match &plan {
            Some(plan) => plan.stand_in(work)?,
            None => String::new(),
        };
        let comma = if stand_in.is_empty() { "" } else { "," };
        let stand_in = stand_in + comma;
        let own = plan.as_ref().map_or(vec![], |p| p.stand_ins(fps, rate));
        if own.is_empty() {
            first = format!("[v]{stand_in}setpts=PTS/{speed},fps={rate},");
            (graph, inputs, next) = (pictures.clone(), cuts.clone(), used);
        } else {
            let all: Vec<Span> = job.parts.iter().map(|p| p.span).collect();
            first = format!("[v]{stand_in}");
            (graph, inputs, next) = cut_video(source, &all, fps, Some((&own, rate)), &blends(&all));
        }
    }
    graph.push(format!("{first}{}[made]", look::backdrop(size, inner)));
    let cutouts = cut_out(job, look, spans, (size, rate), work, simple)?;
    let from = ("[made]", next);
    let over = look::over(
        look,
        job.parts,
        (&pace, fps),
        (size, rate),
        from,
        cutouts,
        work,
    )?;
    next += over.inputs.iter().filter(|a| *a == "-i").count();
    inputs.extend(over.inputs);
    graph.extend(over.graph);
    let mut heard = false;
    if !job.names.is_empty() {
        let (more, count) = job.heard();
        inputs.extend(more);
        let sound = job.graph(next)?;
        next += count;
        graph.extend(sound.graph);
        if let Some(((name, label), rest)) = sound.tracks.split_first() {
            let mut pace = if own || look.speed == 100 {
                String::new()
            } else {
                look::tempo(speed) + ","
            };
            if look.ending {
                let start = (seconds - edit::ENDING).max(0.);
                pace += &format!("afade=t=out:st={start:.3}:d={},", edit::ENDING);
            }
            let right = i32::from(name != "Mic");
            graph.push(format!("{label}{pace}pan=stereo|c0=c0|c1=c{right}[heard]"));
            graph.extend(rest.iter().map(|(_, l)| format!("{l}anullsink")));
            heard = true;
        }
    }
    let mut label = "[heard]";
    if !look.songs.is_empty() {
        let mut row = String::new();
        for (i, song) in look.songs.iter().enumerate() {
            require(song.fits() && song.file.is_file(), "The song is missing")?;
            inputs.extend(words("-vn -protocol_whitelist file"));
            if song.from > 0. {
                inputs.extend(words(&format!("-ss {:.3}", song.from)));
            }
            inputs.extend(["-i".into(), song.file.clone().into_os_string()]);
            // One that starts after the end is still read, but not heard.
            let start = f64::from(song.at).min(seconds);
            let length = (song.end(seconds) - start).max(0.001);
            let rise = if song.at > 0. { 0.15 } else { 0.02 };
            let fall = f64::from(song.fade).min(length);
            let delay = (start * 1000.) as i64;
            graph.push(format!(
                "[{}:a:0]aresample={RATE},aformat=sample_fmts=fltp:channel_layouts=stereo,\
                 atrim=duration={length:.3},afade=t=in:d={rise},\
                 afade=t=out:st={:.3}:d={:.3},volume={}:precision=float,\
                 adelay={delay}:all=1,asetpts=N/SR/TB[song{i}]",
                next + i,
                length - fall,
                fall.max(0.001),
                f64::from(song.level) / 100.
            ));
            row += &format!("[song{i}]");
        }
        let count = look.songs.len();
        if heard {
            // The clip gets as quiet as the strictest song asks, while it
            // plays. Short blocks keep the change smooth.
            let (mut low, mut high) = ("1".to_string(), "1".to_string());
            for song in look.songs.iter().filter(|s| s.clip != 100) {
                let start = f64::from(song.at).min(seconds);
                let end = song.end(seconds).max(start);
                let gain = format!(
                    "1-{:.3}*clip(min((t-{start:.3})/0.15+1,({end:.3}-t)/0.15+1),0,1)",
                    1. - f64::from(song.clip) / 100.
                );
                let side = if song.clip < 100 { &mut low } else { &mut high };
                let pick = if song.clip < 100 { "min" } else { "max" };
                *side = format!("{pick}({side},{gain})");
            }
            graph.push(format!(
                "[heard]asetnsamples=n=240:p=0,volume='({low})*({high})':eval=frame:\
                 precision=float[under];[under]{row}amix=inputs={}:normalize=0:duration=first,\
                 alimiter=limit=0.95:latency=1[both]",
                count + 1
            ));
        } else {
            graph.push(format!(
                "{row}amix=inputs={count}:normalize=0,apad=whole_dur={seconds:.3},\
                 alimiter=limit=0.95:latency=1[both]"
            ));
            heard = true;
        }
        label = "[both]";
    }
    let sound = if heard {
        let rate = if kilobits > 0 { look::AUDIO } else { 192 };
        words(&format!("-map {label} -c:a aac -b:a {rate}k -ar {RATE}"))
    } else {
        words("-an")
    };
    let limit = u64::from(look.megabytes) * 1_000_000;
    for _ in 0..3 {
        // Filters may use more threads here. Capture is off during exports.
        let mut args = words("-v error -xerror -nostdin -n -filter_threads 6");
        args.extend(inputs.iter().cloned());
        args.extend(["-filter_complex".into(), graph.join(";").into()]);
        args.extend(words("-map [out]"));
        args.extend(sound.iter().cloned());
        args.extend(look::encoder(kilobits, rate, short, look.av1, look.hdr));
        args.extend(words(&format!("{COLOURS} -movflags +faststart -f mp4")));
        args.push(output.into());
        if let Some(tool) = &tool {
            let (mut frames, pictures) = Finisher::start(&cuts, &pictures, tool)?;
            let result = encode(args, (total, rate), timeout, Pictures::Pipe(pictures), work);
            if matches!(result, Err(Fail::Bad(_))) {
                // Without pictures the encoder fails too. Blame the first.
                frames.finish()?;
            }
            result?;
            frames.finish()?;
        } else {
            encode(args, (total, rate), timeout, Pictures::Files, work)?;
        }
        let made = fs::metadata(output)?.len();
        if limit == 0 || made <= limit {
            say("Checking export");
            return look::check(output, size, rate, total, heard, look.av1);
        }
        kilobits = (kilobits as f64 * limit as f64 / made as f64 * 0.95) as i64;
        fs::remove_file(output)?;
    }
    Err(Fail::TooLong)
}

/// Check that the parts cover exactly the picture's spans.
fn check_parts(order: &Order) -> Done<Vec<Part>> {
    if order.parts.is_empty() {
        let whole = |span: &Span| Part {
            span: *span,
            fades: vec![],
            shot: Default::default(),
        };
        return Ok(order.spans.iter().map(whole).collect());
    }
    let mut joined: Vec<Span> = vec![];
    for part in &order.parts {
        let [a, b] = part.span;
        let fits = |f: &Fade| f[0] >= 0 && f[1] >= 0 && f[0] + f[1] <= b - a;
        require(
            a < b
                && part.shot.fits()
                && part.fades.len() == order.sounds.len()
                && part.fades.iter().all(fits),
            "Invalid fades",
        )?;
        match joined.last_mut() {
            Some(last) if last[1] == a => last[1] = b,
            _ => joined.push(part.span),
        }
    }
    require(
        joined == order.spans && order.parts.len() <= edit::MOST_PIECES,
        "The fades do not match the picture",
    )?;
    Ok(order.parts.clone())
}

/// The same edit always gets the same name, so a repeat cannot duplicate it.
fn named(order: &Order, key: &Stamp) -> String {
    // The copy for TikTok goes beside a video that is the same without it.
    let look = order.look.clone().map(|l| Look { post: false, ..l });
    let choices = serde_json::json!([
        order.source.file_name().map(|n| n.to_string_lossy()),
        key.size,
        key.written,
        i64::from(order.fps),
        order.spans,
        order.copy,
        order.sounds,
        order.parts,
        look
    ]);
    let kind = match &order.look {
        None => "Edit",
        Some(look) if look.shape == "tall" => "Vertical",
        Some(_) => "Share",
    };
    format!("{kind}-{}", fingerprint(&choices.to_string()))
}
/// The file name that an export will get. None for a GIF, which is no clip.
pub fn name_of(order: &Order) -> Option<String> {
    let gif = order.look.as_ref().is_some_and(|l| l.gif);
    let key = match strip::is(&order.source) {
        true => Ok(Stamp::NONE),
        false => stamp(&order.source),
    };
    let key = key.ok().filter(|_| !gif)?;
    Some(format!("{}.mp4", named(order, &key)))
}
pub fn main(order: &Order) -> Done {
    let (source, folder) = (&order.source, &order.folder);
    let (fps, frames, spans) = (i64::from(order.fps), order.frames, &order.spans);
    require(
        source.is_absolute() && folder.is_absolute() && folder.is_dir(),
        "Unknown folder",
    )?;
    require(
        (1..=edit::MOST_PIECES).contains(&spans.len()) && frames > 0,
        "Nothing to export",
    )?;
    // They can be in any order.
    for [a, b] in spans {
        require(0 <= *a && a < b && *b <= frames, "Invalid cuts")?;
    }
    let line = match strip::is(source) {
        true => Some(line::Line::open(source, spans)?),
        false => None,
    };
    let (key, size, rate, names, frame) = if let Some(line) = &line {
        // More clips can have been added since.
        require(frames <= line.strip.frames(), "The timeline has changed")?;
        let frame = line.strip.frame();
        (
            Stamp::NONE,
            line.size(),
            line.strip.fps,
            line.names(),
            frame,
        )
    } else {
        let key = stamp(source)?;
        require(key.size == order.bytes, "The clip has changed")?;
        let found = layout(source, frames)?;
        (key, key.size, found.fps, found.names, found.frame)
    };
    require(rate == fps, "The clip has changed")?;
    for name in names.iter().filter(|n| *n != "Mix") {
        let sound = order.sounds.iter().find(|s| s.name == *name);
        require(sound.is_some_and(|s| s.level <= 200), "Unknown sound")?;
    }
    let parts = check_parts(order)?;
    let mut look = order.look.clone().map(Look::upgraded);
    if let Some(look) = &mut look {
        // The clip itself knows best.
        (look.upright, look.lines) = (frame.upright, frame.lines);
        look.cutouts
            .iter_mut()
            .for_each(|c| c.upright = frame.upright);
    }
    if let Some(look) = &look {
        require(!order.copy && look.fits(), "Invalid look")?;
        let able = !look.hdr || coder::tall();
        require(able, "This graphics card cannot make HDR videos")?;
    }
    let name = named(order, &key);
    // Larger files than this do not open well anywhere.
    let gif = look.as_ref().filter(|l| l.gif).map(|l| match l.megabytes {
        0 => 50,
        size => size.min(50),
    });
    if let Some(look) = look.as_mut().filter(|l| l.gif) {
        (look.megabytes, look.av1, look.rate) = (0, false, 30);
        look.height = look.height.min(720);
        let lengths = (parts.iter()).map(|p| {
            let frames = p.span[1] - p.span[0];
            (frames, p.shot.speed, p.shot.still())
        });
        let all = Pace::new(lengths, look.speed, fps as f64).length();
        require_short(all)?;
    }
    // HDR is made from a finished video, so its words are part of the picture.
    let mut tall = None;
    if let Some(look) = look.as_mut().filter(|l| l.hdr) {
        look.hdr = !look.gif;
        look.av1 = false;
        if look.hdr && look.megabytes > 0 {
            let lengths = (parts.iter()).map(|p| {
                let frames = p.span[1] - p.span[0];
                (frames, p.shot.speed, p.shot.still())
            });
            let seconds = Pace::new(lengths, look.speed, fps as f64).length();
            let (_, short, rate) = look::budget(look.megabytes, seconds).ok_or(Fail::TooLong)?;
            look.height = look.height.min(short as u32);
            look.rate = look.rate.min(rate as u32);
        }
        tall = look.hdr.then(|| std::mem::take(&mut look.megabytes));
    }
    let shelf = folder.join("GIFs");
    let target = match gif {
        _ if order.save.is_some() => {
            // The window puts it in the place of its clip.
            let target = crate::studio::waiting(folder, &format!("{name}.mp4"));
            let _ = fs::remove_file(&target);
            target
        }
        Some(_) => {
            fs::create_dir_all(&shelf)?;
            shelf.join(format!("{name}.gif"))
        }
        None => folder.join(format!("{name}.mp4")),
    };
    let tell = || {
        if let Some(tell) = &order.tell {
            let _ = fs::write(tell, &*target.to_string_lossy());
        }
    };
    let post = look
        .as_ref()
        .is_some_and(|l| l.post && l.rate >= 60 && !(l.hdr || l.av1 || l.gif))
        && order.save.is_none();
    if target.exists() {
        tell();
        if post && for_tiktok(&target, folder)? {
            say(&format!("Saved {name}.mp4"));
            return Ok(());
        }
        return Err(Fail::Exists);
    }
    let count: i64 = spans.iter().map(|[a, b]| b - a).sum();
    let seconds = count as f64 / fps as f64;
    // Room for a copy, or for the encoder's ceiling.
    let room = if order.copy {
        size
    } else {
        (seconds * 110e6 / 8.) as u64
    };
    if free_space(folder)? < room + (256 << 20) {
        return Err(Fail::Space);
    }
    say("Preparing export");
    let work = Scratch::new(folder, "edit")?;
    let output = work.0.join("edit.partial");
    let own = match &line {
        Some(line) => line.copy_to(&work.0, source)?,
        None => source.clone(),
    };
    let job = Job {
        source: &own,
        line: line.as_ref(),
        names: &names,
        sounds: &order.sounds,
        parts: &parts,
        fps,
        frames,
        pace: None,
    };
    if let Some(look) = &look {
        let result = finished(&job, look, spans, &work.0, &output, false);
        if matches!(result, Err(Fail::Tool)) {
            checkpoint()?;
            say("Finishing without the GPU tool");
            let _ = fs::remove_file(&output);
            finished(&job, look, spans, &work.0, &output, true)?;
        } else {
            result?;
        }
    } else {
        editable(&job, order, count, folder, &output)?;
    }
    match &line {
        Some(line) => line.unchanged()?,
        None => require(stamp(source)? == key, "The clip has changed")?,
    }
    let output = match gif {
        Some(megabytes) => animate(&output, &work.0, megabytes)?,
        None if tall.is_some() => {
            let look = look.as_ref().unwrap();
            let light = lit(&job, look, spans, &work.0)?;
            brighten(&output, &work.0, tall.unwrap_or(0), light, look.lift)?
        }
        None => output,
    };
    finish(&output, &target)?;
    if gif.is_none() && order.save.is_none() {
        credit(&target);
        if look.is_none() {
            // Still a clip to edit again, so its inputs go along.
            let one = |span: &Span| (source.clone(), span.map(|f| f as f64 / fps as f64));
            keep_inputs(&target, &spans.iter().map(one).collect::<Vec<_>>());
        }
    }
    tell();
    if post {
        for_tiktok(&target, folder)?;
    }
    let name = target.strip_prefix(folder).unwrap_or(&target);
    let name = name.to_string_lossy();
    say(&format!("Saved {name}"));
    Ok(())
}
/// Copy a finished video to the TikTok folder with a clock that keeps all of
/// its frames there. False when there was nothing to do.
fn for_tiktok(video: &Path, folder: &Path) -> Done<bool> {
    let shelf = folder.join(edit::TIKTOK);
    let target = shelf.join(video.file_name().unwrap_or_default());
    if target.exists() {
        return Ok(false);
    }
    if free_space(folder)? < fs::metadata(video)?.len() + (256 << 20) {
        return Err(Fail::Space);
    }
    say("Making the TikTok copy");
    let work = Scratch::new(folder, "edit")?;
    let copy = work.0.join("post.partial");
    fs::copy(video, &copy)?;
    // With 30 frames a second the video itself can be posted.
    if mp4::disguise(&copy)?.is_none() {
        return Ok(false);
    }
    fs::create_dir_all(&shelf)?;
    finish(&copy, &target)?;
    Ok(true)
}

/// How bright a finished video really was, as a video that is cut and framed
/// the same way, and white in nits. None when that is not known for all of it.
fn lit(job: &Job, look: &Look, spans: &[Span], work: &Path) -> Done<Option<(PathBuf, f32)>> {
    use crate::webcam::{Kind, Track, file};
    let (fps, frames) = (job.fps, job.frames);
    let track = std::env::var_os("VESPER_NOTES")
        .and_then(|notes| file(Path::new(&notes), Kind::Light, job.source))
        .and_then(|about| Track::open(&about))
        .filter(|t| t.white > 0.);
    let Some(track) = track else {
        return Ok(None);
    };
    let known = |f: i64| {
        let at = (f as f64 + 0.5) / fps as f64;
        track.parts.iter().any(|p| p.from <= at && at < p.to)
    };
    // Where it is not known, the picture says so and the light is guessed.
    if !spans.iter().flat_map(|[a, b]| *a..*b).any(known) {
        return Ok(None);
    }
    say("Finding the light");
    // First like the recording: the same frames, so the same edit fits.
    let (wide, high) = look.frame().size();
    let (w, h) = if look.upright { (540, 960) } else { (960, 540) };
    let length = frames as f64 / fps as f64;
    let mut inputs = words(&format!(
        "-f lavfi -i color=white:s={w}x{h}:r={fps}:d={length:.4}"
    ));
    let mut graph = "[0:v]format=yuv420p[a0]".to_string();
    for (i, part) in track.parts.iter().enumerate() {
        inputs.extend(words(&format!("-itsoffset {:.6}", part.at)));
        inputs.extend(input(&part.file));
        // A hair later than the frame, so the one of the same moment is taken.
        graph += &format!(
            ";[{0}:v]setpts=PTS-0.002/TB[p{0}];[a{i}][p{0}]overlay=eof_action=repeat:\
             enable='between(t,{1:.4},{2:.4})'[a{0}]",
            i + 1,
            part.from - 0.004,
            part.to + 0.05,
        );
    }
    let whole = work.join("light.mp4");
    let mut args = words("-v error -xerror -nostdin -n");
    args.extend(inputs);
    args.extend([
        "-filter_complex".into(),
        format!(
            "{graph};[a{}]scale={wide}:{high}:flags=bilinear,format=yuv420p[v]",
            track.parts.len()
        )
        .into(),
    ]);
    args.extend(words(&format!(
        "-map [v] -an -frames:v {frames} -c:v h264_nvenc -preset p3 -rc vbr -cq 12 -b:v 0 \
         -maxrate 60M -bufsize 120M -bf 0 -g {fps} {COLOURS} -video_track_timescale {} -f mp4",
        fps * 1000
    )));
    args.push(whole.clone().into());
    encode(
        args,
        (frames, fps),
        180 + frames / fps * 10,
        Pictures::Files,
        work,
    )?;
    let plain = Look {
        grade: crate::grade::style("Original"),
        sharpen: 0,
        rtx: false,
        songs: vec![],
        blank: true,
        ..look.clone()
    };
    let job = Job {
        source: &whole,
        line: None,
        names: &[],
        sounds: &[],
        ..*job
    };
    let folder = work.join("light");
    fs::create_dir(&folder)?;
    let output = folder.join("light.partial");
    let result = finished(&job, &plain, spans, &folder, &output, false);
    if matches!(result, Err(Fail::Tool)) {
        let _ = fs::remove_file(&output);
        finished(&job, &plain, spans, &folder, &output, true)?;
    } else {
        result?;
    }
    Ok(Some((output, track.white)))
}
/// The finished video in HDR, no larger than this many megabytes if not zero.
/// `light` is a video of the same size with its brightness, and white in nits.
/// Without it RTX Video guesses.
fn brighten(
    video: &Path,
    work: &Path,
    megabytes: u32,
    light: Option<(PathBuf, f32)>,
    lift: edit::Lift,
) -> Done<PathBuf> {
    let streams = mp4::read(video)?;
    let (picture, sounds) = streams.split_first().ok_or(Fail::Bad("No streams"))?;
    let (w, h) = (picture.width, picture.height);
    let rate = picture.fps().ok_or(Fail::Bad("Uneven frames"))?;
    let frames = picture.packets.len() as i64;
    let mut kilobits = 0;
    if megabytes > 0 {
        let budget = look::budget(megabytes, picture.seconds).ok_or(Fail::TooLong)?;
        kilobits = budget.0;
    }
    let output = work.join("made.mp4");
    let limit = u64::from(megabytes) * 1_000_000;
    let mut from = input(video);
    let (graph, tool) = match &light {
        Some((light, white)) => {
            from.extend(input(light));
            let graph = format!("[1:v:0]scale={w}:{h}:flags=bilinear[l];[0:v:0][l]vstack[v]");
            (graph, format!("hdr real in {w},{h} white {white}"))
        }
        None => {
            let way = if lift.own { "plain" } else { "rtx" };
            ("[0:v:0]null[v]".into(), format!("hdr {way} in {w},{h}"))
        }
    };
    let mut tool = format!("{tool} strength {} peak {}", lift.strength, lift.peak);
    let graph = vec![graph];
    for _ in 0..4 {
        say("Making it HDR");
        let mut args = words(&format!(
            "-v error -xerror -nostdin -n -f rawvideo -pix_fmt p010le -s {w}x{h} -r {rate} {} -i pipe:0",
            look::TALL
        ));
        args.extend(input(video));
        args.extend(words("-map 0:v:0 -map 1:a? -c:a copy"));
        args.extend(look::tall_encoder(kilobits, rate, i64::from(w.min(h))));
        args.extend(words(look::TALL));
        args.extend(words("-movflags +faststart -f mp4"));
        args.push(output.clone().into());
        let (mut made, pictures) = Finisher::start(&from, &graph, &words(&tool))?;
        let timeout = 180 + frames / rate.max(1) * 20;
        let result = encode(
            args,
            (frames, rate),
            timeout,
            Pictures::Pipe(pictures),
            work,
        );
        let result = match result {
            // Without pictures the encoder fails too. Blame the first.
            Err(Fail::Bad(why)) => made.finish().and(Err(Fail::Bad(why))),
            Ok(()) => made.finish(),
            other => other,
        };
        if matches!(result, Err(Fail::Tool)) && tool.starts_with("hdr rtx") {
            // Another program took RTX Video in the middle of it. A video is
            // never half one way and half the other, so start again.
            checkpoint()?;
            tool = tool.replacen("hdr rtx", "hdr plain", 1);
            let _ = fs::remove_file(&output);
            continue;
        }
        result?;
        let size = fs::metadata(&output)?.len();
        if limit == 0 || size <= limit {
            let after = mp4::read(&output)?;
            let good = after.first().is_some_and(|v| {
                v.codec == "hvc1"
                    && (v.width, v.height) == (w, h)
                    && v.packets.len() as i64 == frames
            });
            require(
                good && after.len() == 1 + sounds.len(),
                "The HDR video is not as expected",
            )?;
            return Ok(output);
        }
        kilobits = (kilobits as f64 * limit as f64 / size as f64 * 0.95) as i64;
        fs::remove_file(&output)?;
    }
    Err(Fail::TooLong)
}
fn require_short(seconds: f64) -> Done {
    if seconds > edit::GIF {
        return Err(Fail::TooLong);
    }
    Ok(())
}
/// A GIF of a finished video that fits into this many megabytes. Smaller and
/// slower until it does.
fn animate(video: &Path, work: &Path, megabytes: u32) -> Done<PathBuf> {
    let streams = mp4::read(video)?;
    let seconds = streams.first().map_or(0., |v| v.seconds);
    let output = work.join("made.gif");
    for (side, rate) in [
        (640, 25),
        (560, 20),
        (480, 20),
        (400, 15),
        (320, 12),
        (240, 10),
    ] {
        say("Making the GIF");
        let mut args = words("-v error -xerror -nostdin -n");
        args.extend(input(video));
        args.extend([
            "-filter_complex".into(),
            format!(
                // Colours are chosen for what moves, and still parts are not sent again.
                "[0:v:0]fps={rate},scale={side}:{side}:force_original_aspect_ratio=decrease:\
             force_divisible_by=2:flags=lanczos,split[a][b];\
             [a]palettegen=max_colors=200:stats_mode=diff[p];\
             [b][p]paletteuse=dither=bayer:bayer_scale=4:diff_mode=rectangle[out]"
            )
            .into(),
        ]);
        args.extend(words("-map [out] -loop 0 -f gif"));
        args.push(output.clone().into());
        let total = (seconds * f64::from(rate)).ceil() as i64;
        encode(
            args,
            (total.max(1), i64::from(rate)),
            300,
            Pictures::Files,
            work,
        )?;
        if fs::metadata(&output)?.len() <= u64::from(megabytes) * 1_000_000 {
            return Ok(output);
        }
        fs::remove_file(&output)?;
    }
    Err(Fail::TooLong)
}
/// A clip like the recording, with its separate sound tracks.
fn editable(job: &Job, order: &Order, count: i64, folder: &Path, output: &Path) -> Done {
    let (fps, source, spans) = (job.fps, job.source, &order.spans);
    let listing = Passing(folder.join(format!(".edit-{}.ffconcat", unique())));
    let mut starts = vec![0];
    let (mut graph, mut used) = (vec![], 1);
    let (mut inputs, mut video);
    let mut cutter = None;
    if order.copy {
        let packets = match job.line {
            Some(line) => line.strip.row(strip::Reader::Windows)?.stream.packets,
            None => mp4::read(source)?.swap_remove(0).packets,
        };
        let mut at = 0;
        for [a, b] in spans {
            let key = packets.get(*a as usize).is_some_and(|p| p.key);
            require(key, "A cut is between keyframes")?;
            starts.push(at);
            at += b - a;
        }
        let entries = match job.line {
            Some(line) => line.listing(spans)?,
            None => {
                // Only this absolute path enters the list. Escape its quotes.
                let name = source.to_str().ok_or(Fail::Bad("Unusual path"))?;
                let name = name.replace('\\', "/").replace('\'', r"'\''");
                let time = |frame: f64| frame / fps as f64;
                (spans.iter())
                    .map(|[a, b]| {
                        format!(
                            "file '{name}'\ninpoint {:.6}\noutpoint {:.6}\n",
                            time(*a as f64 + 0.25),
                            time(*b as f64 - 0.25)
                        )
                    })
                    .collect()
            }
        };
        fs::write(&listing.0, format!("ffconcat version 1.0\n{entries}"))?;
        // Clips that were encoded differently keep their own headers.
        let mixed = i32::from(job.line.is_some());
        inputs = words(&format!(
            "-protocol_whitelist file -f concat -safe 0 -auto_convert {mixed} -i"
        ));
        inputs.push(listing.0.clone().into());
        let step = format!("N/({fps}*TB)");
        video = words(&format!(
            "-map 0:v:0 -c:v copy -bsf:v setts=pts={step}:dts={step}:duration=1/({fps}*TB)"
        ));
    } else {
        match cut::Cutter::new(source, fps, spans) {
            Ok(made) => {
                starts = made.starts();
                inputs = words(&format!("-f h264 -r {fps} -i pipe:0"));
                video = words("-map 0:v:0 -c:v copy");
                cutter = Some(made);
            }
            Err(Fail::Cancelled) => return Err(Fail::Cancelled),
            Err(_) => {
                (graph, inputs, used) = cut_video(source, spans, fps, None, &[]);
                video = words(&format!(
                    "-map [v] -c:v h264_nvenc -preset p4 -tune hq -rc vbr -cq 21 -b:v 0 \
                     -maxrate 100M -bufsize 200M -bf 0 -g {fps} -profile:v high \
                     -pix_fmt yuv420p {COLOURS}"
                ));
            }
        }
    }
    let mut made: Vec<String> = vec![];
    if !job.names.is_empty() {
        inputs.extend(job.heard().0);
        let sound = job.graph(used)?;
        graph.extend(sound.graph);
        for (name, label) in sound.tracks {
            video.extend([OsString::from("-map"), label.into()]);
            made.push(name);
        }
    }
    if made.is_empty() {
        video.push("-an".into());
    } else {
        let names: Vec<_> = made.iter().map(String::as_str).collect();
        video.extend(sound::describe(&names).into_iter().map(Into::into));
        video.extend(words(&format!("-c:a aac -ar {RATE}")));
    }
    let mut args = words("-v error -xerror -nostdin -n -filter_threads 1");
    args.extend(inputs);
    if !graph.is_empty() {
        args.extend(["-filter_complex".into(), graph.join(";").into()]);
    }
    args.extend(video);
    args.extend(words(&format!(
        "-video_track_timescale {} -f mp4",
        fps * 1000
    )));
    args.push(output.into());
    let timeout = 180 + count / fps * 20;
    let mut feed = cutter.map(|mut c| move |pipe: &mut _| c.feed(pipe));
    let from = match &mut feed {
        Some(feed) => Pictures::Feed(feed),
        None => Pictures::Files,
    };
    encode(args, (count, fps), timeout, from, folder)?;
    say("Checking export");
    let result = layout(output, count)?;
    require(
        (result.fps, &result.names) == (fps, &made),
        "The result does not match",
    )?;
    check_frames(output, fps, count, &starts)
}
