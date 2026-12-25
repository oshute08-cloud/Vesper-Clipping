//! Suggests a title for one finished clip from words the game itself showed.
//!
//! The clip is decoded once at two pictures a second, only the HUD areas are
//! kept and Windows reads them on this PC. A title always comes with the
//! moments it is based on. Without clear evidence there is no title. Supported:
//! Rainbow Six Siege and Rocket League with an English HUD.
use super::{media::*, *};
use std::{collections::HashSet, io::BufRead};

const RATE: f64 = 2.;
/// Lowest priority there is, and no console.
const IDLE: u32 = HIDDEN | 0x40;
// Pictures are read at twice their size. The areas in 1920 x 1080 pixels are
// the middle banner, the room name, the score list and the player card.
const FILTER: &str = "fps=2,format=gray,split=4[a][b][c][d];[a]crop=800:370:560:190[a1];\
    [b]crop=800:50:560:818[b1];[c]crop=290:180:1430:500[c1];[d]crop=510:180:270:740[d1];\
    [c1][d1]hstack[e];[a1][b1][e]vstack=3,scale=1600:1200:flags=bicubic";

/// Phrases for the local player, how they are told, and how much they matter.
const SOCCER: [(&str, &str, i32); 19] = [
    ("GOAL", "Goal", 5),
    ("AERIAL GOAL", "Aerial goal", 7),
    ("LONG GOAL", "Long goal", 7),
    ("BACKWARDS GOAL", "Backwards goal", 7),
    ("BICYCLE GOAL", "Bicycle goal", 8),
    ("TURTLE GOAL", "Turtle goal", 8),
    ("OVERTIME GOAL", "Overtime goal", 9),
    ("HAT TRICK", "Hat trick", 10),
    ("EPIC SAVE", "Epic save", 6),
    ("SAVE", "Save", 4),
    ("SAVIOR", "Savior", 6),
    ("ASSIST", "Assist", 3),
    ("PLAYMAKER", "Playmaker", 6),
    ("DEMOLITION", "Demolition", 2),
    ("EXTERMINATION", "Extermination", 6),
    ("SHOT ON GOAL", "", 0),
    ("CENTER BALL", "", 0),
    ("CLEAR BALL", "", 0),
    ("FIRST TOUCH", "", 0),
];
const RESULTS: [(&str, &str); 4] = [
    ("ROUND WON", "Round won"),
    ("ROUND LOST", "Round lost"),
    ("MATCH WON", "Match won"),
    ("MATCH LOST", "Match lost"),
];
const SCOREBOARD: [&str; 5] = ["SCORE", "GOALS", "ASSISTS", "SAVES", "SHOTS"];

type Word = (f64, f64, f64, f64, String);
type Event = (f64, String, i32);
/// The lines read in each area of one picture.
#[derive(Clone, Default, Debug, PartialEq)]
struct Rows {
    banner: Vec<String>,
    room: Vec<String>,
    list: Vec<String>,
    card: Vec<String>,
}
#[derive(serde::Serialize, Default, Debug, PartialEq)]
struct Found {
    game: &'static str,
    title: String,
    evidence: Vec<(f64, String)>,
}

/// Split the words of one picture by the area they were cropped from.
fn areas(words: Vec<Word>) -> Rows {
    let mut parts: [Vec<(f64, f64, String)>; 4] = Default::default();
    for (x, y, _, height, text) in words {
        let area = match (x, y) {
            (_, ..740.) => 0,
            (_, ..840.) => 1,
            (..580., _) => 2,
            _ => 3,
        };
        parts[area].push((y + height / 2., x, text));
    }
    let [banner, room, list, card] = parts.map(|mut words| {
        words.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let mut lines: Vec<(f64, Vec<(f64, String)>)> = vec![];
        for (y, x, text) in words {
            match lines.last_mut() {
                Some(line) if (line.0 - y).abs() < 16. => line.1.push((x, text)),
                _ => lines.push((y, vec![(x, text)])),
            }
        }
        let whole = lines.into_iter().map(|(_, mut line)| {
            line.sort_by(|a, b| a.0.total_cmp(&b.0));
            let texts: Vec<_> = line.into_iter().map(|(_, text)| text).collect();
            texts.join(" ")
        });
        whole.collect()
    });
    Rows {
        banner,
        room,
        list,
        card,
    }
}

/// How alike two texts are, from 0 to 1 (Ratcliff and Obershelp).
fn alike(a: &str, b: &str) -> f64 {
    fn matched(a: &[char], b: &[char]) -> usize {
        let (mut best, mut at) = (0, (0, 0));
        let mut before = vec![0; b.len() + 1];
        for (i, x) in a.iter().enumerate() {
            let mut now = vec![0; b.len() + 1];
            for (j, y) in b.iter().enumerate() {
                if x == y {
                    now[j + 1] = before[j] + 1;
                    if now[j + 1] > best {
                        best = now[j + 1];
                        at = (i + 1 - best, j + 1 - best);
                    }
                }
            }
            before = now;
        }
        if best == 0 {
            return 0;
        }
        let ((i, j), n) = (at, best);
        n + matched(&a[..i], &b[..j]) + matched(&a[i + n..], &b[j + n..])
    }
    let (a, b): (Vec<_>, Vec<_>) = (a.chars().collect(), b.chars().collect());
    if a.len() + b.len() == 0 {
        return 1.;
    }
    2. * matched(&a, &b) as f64 / (a.len() + b.len()) as f64
}
/// Every bonus such as +100 in a line. Zeros are often read as letters.
fn points(text: &str) -> Vec<u32> {
    let text: Vec<char> = text.chars().collect();
    let digit = |i: usize| text.get(i).is_some_and(|c| c.is_ascii_digit());
    let close = |i: usize| digit(i) || text.get(i).is_some_and(|c| "OØo".contains(*c));
    let (mut out, mut i) = (vec![], 0);
    while i < text.len() {
        let sign = matches!(text[i], '+' | '*');
        i += 1;
        if !sign {
            continue;
        }
        let from = i + usize::from(text.get(i).is_some_and(|c| c.is_whitespace()));
        let most = (0..4).take_while(|n| close(from + n)).count();
        if let Some(count) = (1..=most).rev().find(|n| !digit(from + n)) {
            let number = text[from..from + count]
                .iter()
                .fold(0, |sum, c| sum * 10 + c.to_digit(10).unwrap_or(0));
            out.push(number);
            i = from + count;
        }
    }
    out
}
/// The known phrase a line shows, tolerating a few misread letters.
fn phrase<'a>(line: &str, known: impl Iterator<Item = &'a str>, least: f64) -> Option<&'a str> {
    let clean: Vec<String> = line
        .to_uppercase()
        .split_whitespace()
        .filter(|word| !word.contains(['+', '*']))
        .map(|word| word.chars().filter(char::is_ascii_uppercase).collect())
        .filter(|word: &String| !word.is_empty())
        .collect();
    let clean = clean.join(" ");
    let (score, best) = known
        .map(|name| ((alike(&clean, name), name.len()), name))
        .reduce(|best, next| if next.0 > best.0 { next } else { best })?;
    (!clean.is_empty() && score.0 >= least).then_some(best)
}
/// Join neighbouring sample numbers into (first, count) runs.
fn runs(samples: &[usize], gap: usize) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = vec![];
    let mut last = None;
    for &i in samples {
        match (last, out.last_mut()) {
            (Some(last), Some(run)) if i - last <= gap => run.1 += 1,
            _ => out.push((i, 1)),
        }
        last = Some(i);
    }
    out
}
/// The entry of a name in a short list which keeps its order.
fn entry<K: PartialEq, V: Default>(list: &mut Vec<(K, V)>, key: K) -> &mut V {
    let at = list.iter().position(|(k, _)| *k == key).unwrap_or_else(|| {
        list.push((key, V::default()));
        list.len() - 1
    });
    &mut list[at].1
}
fn counted<'a>(names: impl Iterator<Item = &'a str>) -> Vec<(&'a str, usize)> {
    let mut out = vec![];
    for name in names {
        *entry(&mut out, name) += 1;
    }
    out
}
fn ordered(mut events: Vec<Event>) -> Vec<Event> {
    events.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    events
}

/// Events of the local player in Rocket League.
fn soccer(frames: &[Rows]) -> (Vec<Event>, usize) {
    // Where each phrase was seen, with the bonus next to it.
    let mut seen: Vec<(&str, Vec<(usize, u32)>)> = vec![];
    for (i, rows) in frames.iter().enumerate() {
        let whole = rows.banner.join(" ").to_uppercase();
        if SCOREBOARD.iter().filter(|w| whole.contains(**w)).count() >= 3 {
            continue;
        }
        for (j, line) in rows.banner.iter().enumerate() {
            if let Some(name) = phrase(line, SOCCER.iter().map(|s| s.0), 0.82) {
                let end = (j + 2).min(rows.banner.len());
                let near = points(&rows.banner[j..end].join(" "));
                let bonus = near.into_iter().max().unwrap_or(0);
                entry(&mut seen, name).push((i, bonus));
            }
        }
    }
    let mut events = vec![];
    for (name, found) in &seen {
        let (_, label, weight) = SOCCER.iter().find(|s| s.0 == *name).unwrap();
        if *weight == 0 {
            continue;
        }
        let samples: Vec<_> = found.iter().map(|f| f.0).collect();
        for (first, count) in runs(&samples, 3) {
            let within = first..first + count + 4;
            let nearby = found.iter().filter(|f| within.contains(&f.0));
            let most = nearby.map(|f| f.1).max();
            let read = found.iter().rfind(|f| f.0 == first).map_or(0, |f| f.1);
            // A goal has to show its hundred points as well. One reading is
            // enough when the bonus was read with it.
            let goal = *name == "GOAL";
            if count >= 2 && (!goal || most == Some(100)) || !goal && matches!(read, 20 | 25 | 50) {
                events.push((first as f64 / RATE, label.to_string(), *weight));
            }
        }
    }
    (ordered(events), seen.iter().map(|s| s.1.len()).sum())
}

/// The room at the end of a line such as "2F Piano Room".
fn room(line: &str) -> Option<String> {
    let line = line.trim_matches([' ', '.', '-', '—', '•']);
    let text: Vec<char> = line.chars().collect();
    let space = |i: usize| text.get(i).is_some_and(|c| c.is_whitespace());
    let named = |i: usize| {
        // One space, a capital and up to thirty more letters.
        let name = text.get(i + 1..).filter(|_| space(i))?;
        let good = (3..=31).contains(&name.len())
            && name[0].is_ascii_uppercase()
            && name[1..]
                .iter()
                .all(|c| c.is_ascii_alphabetic() || matches!(c, '\'' | ' '));
        good.then(|| name.iter().collect::<String>().trim().to_owned())
    };
    (0..text.len()).find_map(|i| {
        let c = text[i];
        let floor = (c.is_ascii_digit() || matches!(c, 'I' | 'l' | '|'))
            .then(|| i + 1 + usize::from(space(i + 1)))
            .filter(|at| text.get(*at) == Some(&'F'))
            .and_then(|at| named(at + 1));
        let outside = || {
            text[i..]
                .starts_with(&['E', 'X', 'T'])
                .then(|| named(i + 3))?
        };
        let below = || (c == 'B').then(|| named(i + 1))?;
        floor.or_else(outside).or_else(below)
    })
}
/// The most common reading of the room near each picture.
fn rooms(frames: &[Rows]) -> (Vec<Option<String>>, usize) {
    let read: Vec<_> = frames.iter().map(|f| room(&f.room.join(" "))).collect();
    // Words can be missing from a name. Complete it when only one room fits.
    let common: Vec<_> = counted(read.iter().flatten().map(String::as_str))
        .into_iter()
        .filter(|(_, count)| *count >= 3)
        .map(|(name, _)| name.to_owned())
        .collect();
    let whole = |name: String| {
        let fits: Vec<_> = common.iter().filter(|n| n.contains(&name)).collect();
        let mut longest = &name;
        for fit in &fits {
            if fit.len() > longest.len() {
                longest = fit;
            }
        }
        fits.iter()
            .all(|n| longest.contains(n.as_str()))
            .then(|| longest.clone())
    };
    let read: Vec<_> = read.into_iter().map(|n| n.and_then(whole)).collect();
    let counts = counted(read.iter().flatten().map(String::as_str));
    let total = counts.iter().map(|c| c.1).sum();
    // A lone reading is more likely to be wrong than right.
    let sure = |name: &String| counts.iter().any(|(n, count)| n == name && *count >= 3);
    let place = read.iter().map(|n| n.clone().filter(sure)).collect();
    (place, total)
}
fn nearest(place: &[Option<String>], t: usize) -> Option<&str> {
    (0..9).find_map(|step| {
        let sides = [t.checked_sub(step), Some(t + step)];
        let mut near = sides.into_iter().flatten();
        near.find_map(|i| place.get(i)?.as_deref())
    })
}
/// Words read as "Kill". `whole` leaves out ones without their last letter.
fn kill_words(line: &str, whole: bool) -> usize {
    line.split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|word| {
            let word: Vec<char> = word.chars().collect();
            let last = match word.len() {
                4 => matches!(word[3], 'l' | 'r' | '1'),
                3 => !whole,
                _ => false,
            };
            last && matches!(word[0], 'K' | 'R')
                && word[1] == 'i'
                && matches!(word[2], 'i' | 'l' | '1')
        })
        .count()
}
/// Players left on each side, such as "1 VS 3".
fn odds(line: &str) -> Option<(u32, u32)> {
    let line: Vec<char> = line.to_uppercase().chars().collect();
    let space = |i: usize| line.get(i).is_some_and(|c| c.is_whitespace());
    let digit = |i: usize| line.get(i).is_some_and(char::is_ascii_digit);
    let side = |i: usize| line.get(i)?.to_digit(6);
    (1..line.len()).find_map(|i| {
        if line[i..].get(..2) != Some(&['V', 'S']) {
            return None;
        }
        let left = i - 1 - usize::from(space(i - 1) && i > 1);
        let right = i + 2 + usize::from(space(i + 2));
        let alone = !(left > 0 && digit(left - 1)) && !digit(right + 1);
        side(left).zip(side(right)).filter(|_| alone)
    })
}
struct Siege {
    events: Vec<Event>,
    evidence: usize,
    place: Vec<Option<String>>,
    kills: Vec<usize>,
}
/// Kills of the local player, results and uneven fights in Siege.
fn siege(frames: &[Rows]) -> Siege {
    let (place, mut evidence) = rooms(frames);
    let assist = |text: &str| text.to_lowercase().contains("assis");
    let (mut stack, mut centre, mut watching) = (vec![], vec![], HashSet::new());
    let mut results: Vec<(&str, Vec<usize>)> = vec![];
    let mut fights: Vec<((u32, u32), Vec<usize>)> = vec![];
    for (i, rows) in frames.iter().enumerate() {
        let items = &rows.list;
        let words = items.join(" ");
        let kills = if assist(&words) {
            // Only lines away from the assist count, and as one kill.
            let near = |j: usize| items[j..(j + 2).min(items.len())].join(" ");
            let own = items.iter().enumerate().any(|(j, line)| {
                !assist(&near(j)) && (kill_words(line, false) > 0 || points(line).contains(&100))
            });
            usize::from(own)
        } else {
            // The bonus and its name are often read as two lines.
            let hundreds = points(&words).into_iter().filter(|v| *v == 100).count();
            kill_words(&words, true).max(hundreds)
        };
        stack.push(kills);
        evidence += kills;
        let bonus = |line: &String| {
            let mut found = points(line).into_iter();
            found.any(|v| matches!(v, 100 | 110 | 120 | 125 | 150))
        };
        if rows.banner.iter().any(bonus) {
            centre.push(i);
        }
        let mut card = rows.card.iter().flat_map(|l| l.split_whitespace());
        if card.any(|w| alike(&w.to_uppercase(), "WATCHING") > 0.8) {
            watching.insert(i);
        }
        for line in &rows.banner {
            for (name, _) in RESULTS {
                if line.to_uppercase().contains(name)
                    || phrase(line, [name].into_iter(), 0.88).is_some()
                {
                    entry(&mut results, name).push(i);
                }
            }
            if let Some(sides) = odds(line) {
                entry(&mut fights, sides).push(i);
            }
        }
    }
    let part = |from: usize, count: usize| &stack[from..(from + count).min(stack.len())];
    let mut times = vec![];
    // A bonus stays for about five seconds. A deeper list is another kill.
    for (i, kills) in stack.iter().enumerate() {
        let before = stack[i.saturating_sub(3)..i].iter().max().unwrap_or(&0);
        times.extend(std::iter::repeat_n(i, kills.saturating_sub(*before)));
    }
    // So does a new bonus at the crosshair, which lasts two seconds.
    for (first, _) in runs(&centre, 2) {
        let empty = part(first, 5).iter().filter(|v| **v == 0).count();
        if empty < 5 && times.iter().all(|t| first.abs_diff(*t) > 3) {
            times.push(first);
        }
    }
    times.sort();
    let mut kills: Vec<usize> = vec![];
    for t in times {
        let steady = part(t, 8).iter().filter(|v| **v > 0).count();
        let again = kills.last().is_some_and(|k| stack[t] <= 1 && t - k < 3);
        if steady >= 2 && !again {
            kills.push(t);
        }
    }
    let mut events: Vec<Event> = kills
        .iter()
        .map(|t| {
            let near = nearest(&place, *t).map_or(String::new(), |n| format!(" in {n}"));
            (*t as f64 / RATE, format!("Kill{near}"), 5)
        })
        .collect();
    for (name, samples) in &results {
        if samples.len() >= 2 {
            let label = RESULTS.iter().find(|r| r.0 == *name).unwrap().1;
            events.push((samples[0] as f64 / RATE, label.into(), 3));
        }
    }
    for ((mine, theirs), samples) in &fights {
        let own = |i: &&usize| (i.saturating_sub(1)..=**i + 1).all(|n| !watching.contains(&n));
        let alive: Vec<_> = samples.iter().filter(own).collect();
        if *mine == 1 && *theirs >= 2 && alive.len() >= 2 {
            events.push((*alive[0] as f64 / RATE, format!("1 vs {theirs}"), 4));
        }
    }
    Siege {
        events: ordered(events),
        evidence,
        place,
        kills,
    }
}

/// Lower only the first letter.
fn inside(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or(String::new(), |first| {
        first.to_lowercase().chain(letters).collect()
    })
}
/// Decide the game, its events and a title. Any part can be missing.
fn summarise(frames: &[Rows], game: &str) -> Found {
    let (ball, mut ball_hits) = soccer(frames);
    let mut shots = siege(frames);
    if game.contains("Rocket League") {
        shots.evidence = 0;
    } else if game.contains("Siege") || game.contains("Rainbow") {
        ball_hits = 0;
    }
    if ball_hits.max(shots.evidence) < 6 {
        return Found::default();
    }
    let told = |events: Vec<Event>| events.into_iter().map(|(t, label, _)| (t, label)).collect();
    if ball_hits > shots.evidence {
        let mut best: Vec<(&str, (i32, usize))> = vec![];
        for (_, label, weight) in &ball {
            let kept = entry(&mut best, label.as_str());
            *kept = (*weight, kept.1 + 1);
        }
        // "Goal" says nothing next to the kind of goal it was.
        let special = best.iter().filter(|b| b.0.ends_with(" goal"));
        let special: usize = special.map(|b| b.1.1).sum();
        best.retain(|(k, (_, count))| *k != "Goal" || special == 0 || *count > special);
        best.sort_by_key(|b| -b.1.0);
        let alone = best.len() == 1;
        best.retain(|b| b.1.0 >= 3 || alone);
        let names: Vec<_> = best
            .iter()
            .take(2)
            .map(|(k, (_, count))| match count {
                1 => k.to_string(),
                _ => format!("{count} {}s", k.to_lowercase()),
            })
            .collect();
        let title = match &names[..] {
            [] => String::new(),
            [one] => one.clone(),
            [one, other, ..] => format!("{one} and {}", other.to_lowercase()),
        };
        return Found {
            game: "Rocket League",
            title,
            evidence: told(ball),
        };
    }
    let has = |label: &str| shots.events.iter().any(|e| e.1 == label);
    let mut title = String::new();
    if !shots.kills.is_empty() {
        let count = shots.kills.len();
        title = match count {
            1 => "Kill".into(),
            _ => format!("{count} kills"),
        };
        let near = shots.kills.iter().filter_map(|t| nearest(&shots.place, *t));
        let most = counted(near)
            .into_iter()
            .reduce(|a, b| if b.1 > a.1 { b } else { a });
        if let Some((name, times)) = most
            && times * 2 >= count
        {
            title += &format!(" in {name}");
        }
    }
    let fight = shots.events.iter().find(|e| e.1.starts_with("1 vs"));
    if let Some((_, fight, _)) = fight
        && (has("Round won") || has("Match won"))
    {
        let more = match title.is_empty() {
            true => String::new(),
            false => format!(", {}", inside(&title)),
        };
        title = format!("{} clutch{more}", fight.replace(" vs ", "v"));
    } else if !title.is_empty()
        && let Some(end) = ["Match won", "Round won"].into_iter().find(|r| has(r))
    {
        title += &format!(", {}", end.to_lowercase());
    }
    Found {
        game: "Rainbow Six Siege",
        title,
        evidence: told(shots.events),
    }
}

/// The words in every sampled picture.
fn read(path: &Path) -> Done<Vec<Rows>> {
    for decoder in ["-hwaccel d3d11va", ""] {
        let mut args = words(&format!("-v error -nostdin {decoder} -threads 2"));
        args.extend(input(path));
        args.extend(words("-an -filter_complex_threads 2 -filter_complex"));
        args.push(FILTER.into());
        args.extend(words("-f rawvideo pipe:1"));
        let start = |program: PathBuf, args: Args, from: Stdio, to: Stdio| {
            Command::new(program)
                .args(args)
                .creation_flags(IDLE)
                .stdin(from)
                .stdout(to)
                .stderr(Stdio::null())
                .spawn()
        };
        let (pictures, raw) = link()?;
        let mut video = start(ffmpeg(), args, Stdio::null(), raw)?;
        let reader = start(
            tool("read_text.exe"),
            words("1600 1200"),
            pictures,
            Stdio::piped(),
        );
        let result = reader.map_err(Fail::from).and_then(|mut reader| {
            save::guarded(&mut reader, Duration::from_secs(600), |reader| {
                let lines = io::BufReader::new(reader.stdout.take().unwrap()).lines();
                let frames = lines
                    .map_while(Result::ok)
                    .map(|line| Ok(areas(serde_json::from_str(&line)?)))
                    .collect::<Done<Vec<_>>>();
                if frames.is_err() {
                    let _ = reader.kill();
                }
                let good = reader.wait()?.success();
                Ok(frames?).map(|f| (f, good))
            })
        });
        let _ = video.kill();
        let _ = video.wait();
        checkpoint()?;
        let (frames, good) = result?;
        if good && !frames.is_empty() {
            return Ok(frames);
        }
    }
    Err(Fail::Bad("The clip could not be read"))
}

#[derive(serde::Deserialize)]
pub struct Wish {
    path: PathBuf,
    #[serde(default)]
    game: String,
}
pub fn main(wish: &Wish) -> Done {
    stamp(&wish.path)?;
    let found = summarise(&read(&wish.path)?, &wish.game);
    say(&serde_json::to_string(&found)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rows(banner: &[&str], room: &str, list: &[&str], card: &[&str]) -> Rows {
        let all = |v: &[&str]| v.iter().map(|s| s.to_string()).collect();
        Rows {
            banner: all(banner),
            room: all(if room.is_empty() {
                &[]
            } else {
                std::slice::from_ref(&room)
            }),
            list: all(list),
            card: all(card),
        }
    }
    /// Two samples a second.
    fn clip(parts: &[(usize, Rows)]) -> Vec<Rows> {
        let each = parts.iter().map(|(n, p)| vec![p.clone(); *n]);
        each.flatten().collect()
    }
    fn title(parts: &[(usize, Rows)]) -> String {
        summarise(&clip(parts), "").title
    }
    #[test]
    fn words_go_to_their_area_in_reading_order() {
        let word = |x, y, w, h, text: &str| (x, y, w, h, text.to_string());
        let found = areas(vec![
            word(300., 1000., 80., 20., "Kill"),
            word(200., 1002., 60., 20., "+100"),
            word(900., 100., 90., 40., "WON"),
            word(700., 104., 90., 40., "ROUND"),
            word(700., 790., 60., 20., "2F"),
            word(900., 1100., 60., 20., "WATCHING"),
        ]);
        assert_eq!(
            found,
            rows(&["ROUND WON"], "2F", &["+100 Kill"], &["WATCHING"])
        );
    }
    #[test]
    fn misread_letters_still_match_but_other_words_do_not() {
        for (text, wanted) in [
            ("SHO ON GOAL +10", Some("SHOT ON GOAL")),
            ("AERIAL GOAL: +20", Some("AERIAL GOAL")),
            ("HAT TRICK +25", Some("HAT TRICK")),
            ("GOAL +1ØØ", Some("GOAL")),
            ("COMPETITIVE", None),
            ("OSLEA SCORED!", None),
            ("", None),
        ] {
            let found = phrase(text, SOCCER.iter().map(|s| s.0), 0.82);
            assert_eq!(found, wanted, "{text}");
        }
        assert_eq!(points("GOAL +1ØØ and *10"), [100, 10]);
        assert_eq!(points("+12345 +100O5 + 7"), [100, 7]);
        assert!((alike("SHO ON GOAL", "SHOT ON GOAL") - 22. / 23.).abs() < 1e-9);
    }
    #[test]
    fn rooms_and_odds_are_exact() {
        for (text, wanted) in [
            ("2F East Stairs", Some("East Stairs")),
            ("- | F Piano Room •", Some("Piano Room")),
            ("EXT Main Gate", Some("Main Gate")),
            ("B Vault", Some("Vault")),
            ("2F ab", None),
            ("2F Room 12", None),
        ] {
            assert_eq!(room(text).as_deref(), wanted, "{text}");
        }
        assert_eq!(odds("1 vs 3"), Some((1, 3)));
        assert_eq!(odds("x 1VS4!"), Some((1, 4)));
        for bad in ["11 vs 3", "1 vs 30", "6 vs 1", "vs", "VS 1", "1 VS"] {
            assert_eq!(odds(bad), None, "{bad}");
        }
    }
    #[test]
    fn rocket_league_titles() {
        let banner = |b: &[&str]| rows(b, "", &[], &[]);
        let found = summarise(
            &clip(&[
                (4, banner(&["CENTER BALL", "+10"])),
                (6, Rows::default()),
                (4, banner(&["GOAL", "+1ØØ"])),
                (3, banner(&["AERIAL GOAL", "+20"])),
                (3, Rows::default()),
                (3, banner(&["HAT TRICK +25"])),
            ]),
            "",
        );
        assert_eq!(found.game, "Rocket League");
        assert_eq!(found.title, "Hat trick and aerial goal");
        let wanted = [(5., "Goal"), (7., "Aerial goal"), (10., "Hat trick")];
        assert_eq!(found.evidence, wanted.map(|(t, l)| (t, l.to_string())));
        // A goal needs its points, and the scoreboard is ignored.
        let shots = (8, banner(&["SHOT ON GOAL"]));
        assert_eq!(title(&[shots.clone(), (4, banner(&["GOAL"]))]), "");
        let table = banner(&["SCORE GOALS ASSISTS SAVES SHOTS", "SAVE"]);
        assert_eq!(title(&[shots, (6, table)]), "");
    }
    #[test]
    fn siege_counts_each_kill_once() {
        let stairs = "2F East Stairs";
        let kill = ["+100", "Kill", "+100", "Kill"];
        let found = summarise(
            &clip(&[
                (10, rows(&[], stairs, &[], &[])),
                (6, rows(&["+100"], stairs, &kill[..2], &[])),
                (4, rows(&[], stairs, &kill, &[])),
                (3, rows(&[], "2F East", &kill[..2], &[])),
                (12, rows(&[], stairs, &[], &[])),
                (4, rows(&["ROUND WON"], "", &[], &[])),
            ]),
            "",
        );
        assert_eq!(found.title, "2 kills in East Stairs, round won");
        let times: Vec<_> = found.evidence.iter().map(|e| e.0).collect();
        assert_eq!(times, [5., 8., 17.5]);
    }
    #[test]
    fn only_the_players_own_plays_count() {
        let lobby = "1F Lobby";
        let mut parts = vec![
            (10, rows(&[], lobby, &[], &[])),
            (6, rows(&["+75"], lobby, &["+75", "Kill Assists"], &[])),
            (8, rows(&["1 VS 3"], lobby, &[], &["WATCHING someone"])),
            (4, rows(&["ROUND WON"], lobby, &[], &[])),
        ];
        assert_eq!(title(&parts), "");
        parts = vec![
            (6, rows(&[], lobby, &[], &[])),
            (4, rows(&["1 vs 3"], lobby, &[], &[])),
            (8, rows(&["+100"], lobby, &["+100 Kill"], &[])),
            (8, rows(&[], lobby, &[], &[])),
            (4, rows(&["ROUND WON"], "", &[], &[])),
        ];
        assert_eq!(title(&parts), "1v3 clutch, kill in Lobby");
        parts[4].1.banner = vec!["ROUND LOST".into()];
        assert_eq!(title(&parts), "Kill in Lobby");
    }
    #[test]
    fn other_footage_has_no_title() {
        let noise = rows(&["EXIT", "Player_1"], "Inventory", &["25"], &["Menu"]);
        assert_eq!(summarise(&clip(&[(60, noise)]), ""), Found::default());
        assert_eq!(summarise(&[], ""), Found::default());
    }
}
