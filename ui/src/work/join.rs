//! Joins one chosen run of recording parts, and finishes interrupted saves.
//! Every source file is only read.
use super::{media::*, *};
use std::io::Write;

/// `Recording-<session>-<first>-<last>.mp4`
fn part(name: &str) -> Option<(&str, i64, i64)> {
    let rest = name.strip_prefix("Recording-")?.strip_suffix(".mp4")?;
    let mut numbers = rest.split('-');
    let (session, first, last) = (numbers.next()?, numbers.next()?, numbers.next()?);
    let plain = |v: &str, most: usize| {
        (1..=most).contains(&v.len()) && v.bytes().all(|b| b.is_ascii_digit())
    };
    (numbers.next().is_none() && plain(session, 39) && plain(first, 10) && plain(last, 10))
        .then(|| Some((session, first.parse().ok()?, last.parse().ok()?)))?
}

pub fn main(folder: &Path, request: Vec<(String, u64)>) -> Done {
    let unsuitable = Fail::Bad("Parts do not match");
    require(
        folder.is_absolute() && request.len() >= 2,
        "Nothing to join",
    )?;
    let mut parts: Vec<(PathBuf, i64, i64, Stamp)> = vec![];
    let mut session = "";
    for (name, size) in &request {
        let Some((from, first, last)) = part(name) else {
            return Err(unsuitable);
        };
        require(
            first <= last
                && last < 1 << 31
                && parts
                    .last()
                    .is_none_or(|p| session == from && first == p.2 + 1),
            "Parts do not follow each other",
        )?;
        session = from;
        let path = folder.join(name);
        let key = stamp(&path)?;
        require(
            key.size == *size && (1..=510_000_000).contains(size),
            "A part has changed",
        )?;
        parts.push((path, first, last, key));
    }
    let (start, end) = (parts[0].1, parts[parts.len() - 1].2);
    let frames = end - start + 1;
    let target = folder.join(format!("Joined-{session}-{start}-{end}.mp4"));
    if target.exists() {
        return Err(Fail::Exists);
    }
    let wanted = layout(&parts[0].0, parts[0].2 - start + 1)?;
    let fps = wanted.fps;
    let voice = |name: &str| name == "Mic";
    let wide: i64 = wanted
        .names
        .iter()
        .map(|n| if voice(n) { 4 } else { 8 })
        .sum();
    let size: u64 = parts.iter().map(|p| p.3.size).sum();
    let sound = (wide * 48000 * frames / fps) as u64;
    if free_space(folder)? < size + sound + (256 << 20) + size / 10 {
        return Err(Fail::Space);
    }
    let work = Scratch::new(folder, "join")?;
    let listing = Passing(folder.join(format!(".join-{}.ffconcat", unique())));
    let mut list = fs::File::create_new(&listing.0)?;
    list.write_all(b"ffconcat version 1.0\n")?;
    let mut keys = vec![];
    let mut tracks = (0..wanted.names.len())
        .map(|i| fs::File::create_new(work.0.join(format!("track{i}"))))
        .collect::<io::Result<Vec<_>>>()?;
    for (i, (path, first, last, key)) in parts.iter().enumerate() {
        let count = last - first + 1;
        require(
            first % fps == 0
                && count <= fps * 10
                && stamp(path)? == *key
                && (i == 0 || layout(path, count)? == wanted),
            "Parts do not match",
        )?;
        // Each file has its own sound priming and padding. Decode each part by
        // itself, cut it on the frame grid and encode every track once.
        let samples = (count as f64 * 48000. / fps as f64).round_ties_even() as u64;
        if !tracks.is_empty() {
            let mut args = words("-v error -xerror -nostdin -n");
            args.extend(input(path));
            for i in 0..tracks.len() {
                args.extend(words(&format!(
                    "-map 0:a:{i} -af atrim=end_sample={samples} -c:a pcm_f32le -f f32le"
                )));
                args.push(work.0.join(format!("chunk{i}")).into());
            }
            run(&ffmpeg(), args, 60, QUIET)?;
        }
        for (i, track) in tracks.iter_mut().enumerate() {
            let chunk = work.0.join(format!("chunk{i}"));
            let width = if voice(&wanted.names[i]) { 4 } else { 8 };
            let copied = io::copy(&mut fs::File::open(&chunk)?, track)?;
            require(copied == samples * width, "Truncated sound")?;
            fs::remove_file(chunk)?;
        }
        // Only the plain numbered names accepted above enter this list.
        let name = path.file_name().unwrap().to_string_lossy();
        let seconds = count as f64 / fps as f64;
        write!(list, "file {name}\nduration {seconds:.9}\n")?;
        keys.push(first - start);
        say(&format!("Preparing parts {} / {}", i + 1, parts.len()));
    }
    drop((list, tracks));
    say("Joining video and audio");
    let mut args = words(
        "-v error -xerror -nostdin -n -protocol_whitelist file -f concat -safe 1 \
         -auto_convert 0 -i",
    );
    args.push(listing.0.clone().into());
    // Sound that begins before the picture would shift every joined frame.
    let step = format!("N/({fps}*TB)");
    let mut maps = words(&format!(
        "-map 0:v:0 -c:v copy -bsf:v setts=pts={step}:dts={step}:duration=1/({fps}*TB) \
         -video_track_timescale {}",
        fps * 1000
    ));
    for (i, name) in wanted.names.iter().enumerate() {
        let channels = if voice(name) { 1 } else { 2 };
        args.extend(words(&format!("-f f32le -ar 48000 -ac {channels} -i")));
        args.push(work.0.join(format!("track{i}")).into());
        maps.extend(words(&format!("-map {}:a:0", i + 1)));
    }
    if !wanted.names.is_empty() {
        let names: Vec<_> = wanted.names.iter().map(String::as_str).collect();
        maps.extend(sound::describe(&names).into_iter().map(Into::into));
        maps.extend(words("-c:a aac"));
    }
    let output = work.0.join("joined.partial");
    args.extend(maps);
    args.extend(words("-f mp4"));
    args.push(output.clone().into());
    run(&ffmpeg(), args, (120 + frames / fps) as u64, QUIET)?;
    say("Checking joined recording");
    let made = layout(&output, frames)?;
    require(
        (made.fps, &made.names) == (fps, &wanted.names),
        "The result does not match",
    )?;
    check_frames(&output, fps, frames, &keys)?;
    for (path, _, _, key) in &parts {
        require(stamp(path)? == *key, "A part has changed")?;
    }
    finish(&output, &target)?;
    credit(&target);
    let whole = |(path, first, last, _): &(PathBuf, i64, i64, _)| {
        (path.clone(), [0., (last - first + 1) as f64 / fps as f64])
    };
    keep_inputs(&target, &parts.iter().map(whole).collect::<Vec<_>>());
    Ok(())
}

/// What the name of an interrupted save says: stem, frames, rate and sounds.
fn partial(name: &str) -> Option<(&str, i64, i64, u32)> {
    let name = name.strip_prefix('.')?.strip_suffix(".partial")?;
    let (stem, rest) = name.split_once("-v1-")?;
    let mut rest = rest.split('-');
    let frames: i64 = rest.next()?.parse().ok()?;
    let fps: i64 = rest.next()?.parse().ok()?;
    let mask: u32 = rest.next()?.parse().ok()?;
    let tail = rest.next()?;
    let known = save::live_name(stem)
        && RATES.contains(&fps)
        && mask < 1 << sound::ROUTES.len()
        && tail.len() == 32
        && tail.bytes().all(|b| b.is_ascii_hexdigit())
        && rest.next().is_none();
    let numbers: Vec<i64> = stem
        .split('-')
        .skip(2)
        .filter_map(|v| v.parse().ok())
        .collect();
    let fits = match numbers[..] {
        [last] => [15, 30, 60, 120]
            .iter()
            .any(|h| frames == last + 1 - (last + 1 - h * fps).max(0) / fps * fps),
        [first, last] => {
            first % fps == 0 && frames == last - first + 1 && (1..=10 * fps).contains(&frames)
        }
        _ => false,
    };
    (known && fits && numbers[numbers.len() - 1] < 1 << 31).then_some((stem, frames, fps, mask))
}
fn restore(path: &Path, (stem, frames, fps, mask): (&str, i64, i64, u32)) -> Done {
    let before = stamp(path)?;
    let age = fs::metadata(path)?.modified()?.elapsed();
    require(
        (1..=510_000_000).contains(&before.size) && age.is_ok_and(|a| a.as_secs() >= 60),
        "New, or not a clip",
    )?;
    let target = path.with_file_name(format!("{stem}.mp4"));
    if target.exists() {
        return Err(Fail::Exists);
    }
    let mut names: Vec<_> = (0..sound::ROUTES.len())
        .filter(|i| mask & 1 << i != 0)
        .map(|i| sound::ROUTES[i])
        .collect();
    if names.len() > 1 {
        names.insert(0, "Mix");
    }
    save::validate(path, frames, fps, &names, QUIET)?;
    require(stamp(path)? == before, "The file changed")?;
    Ok(save::publish(path, &target)?)
}
/// Finish complete saves that were interrupted before they got their name.
/// Prints how many were restored and how many stayed as they are.
pub fn recover(folder: &Path) -> Done {
    require(folder.is_absolute(), "Expected a Library folder")?;
    let (mut restored, mut kept) = (0, 0);
    for entry in fs::read_dir(folder)?.flatten() {
        let name = entry.file_name();
        if let Some(about) = name.to_str().and_then(partial) {
            match restore(&entry.path(), about) {
                Ok(()) => restored += 1,
                Err(_) => kept += 1,
            }
        }
    }
    say(&format!("{restored} {kept}"));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_are_strict() {
        assert_eq!(part("Recording-12-0-1199.mp4"), Some(("12", 0, 1199)));
        for bad in [
            "Recording-12-0.mp4",
            "Recording-12-0-5-6.mp4",
            "Recording-1x-0-5.mp4",
            "Recording--0-5.mp4",
            "recording-12-0-5.mp4",
        ] {
            assert_eq!(part(bad), None, "{bad}");
        }
        let id = "0123456789abcdef0123456789abcdef";
        let good = format!(".Vesper-9-7205-v1-7206-120-11-{id}.partial");
        assert_eq!(partial(&good), Some(("Vesper-9-7205", 7206, 120, 11)));
        let good = format!(".Recording-9-1200-1799-v1-600-120-0-{id}.partial");
        assert!(partial(&good).is_some());
        for bad in [
            format!(".Vesper-9-7205-v1-7000-120-11-{id}.partial"),
            format!(".Vesper-9-7205-v1-7206-120-16-{id}.partial"),
            format!(".Vesper-9-7205-v1-7206-100-1-{id}.partial"),
            format!(".Vesper-9-7205-v1-7206-120-11-{id}0.partial"),
            format!(".Recording-9-1201-1800-v1-600-120-0-{id}.partial"),
            format!(".Other-9-7205-v1-7206-120-11-{id}.partial"),
        ] {
            assert!(partial(&bad).is_none(), "{bad}");
        }
    }
}
