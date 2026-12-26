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
// Pictures are read at twice the size that they have in 1080p. The areas in 1920 x 1080 pixels are
// the middle banner, the room name, the score list and the player card.
const FILTER: &str = "fps=2,scale=1920:1080:flags=bicubic,format=gray,split=4[a][b][c][d];[a]crop=800:370:560:190[a1];\
    [b]crop=800:50:560:818[b1];[c]crop=290:180:1430:500[c1];[d]crop=510:180:270:740[d1];\
    [c1][d1]hstack[e];[a1][b1][e]vstack=3,scale=1600:1200:flags=bicubic";

/// What the game tells the local player about an own play, and the points next
/// to it. A play can bring several: a goal, then its kind, then a hat trick.
/// They wait in a row, so the last ones often show during the replay.
const SOCCER: [(&str, u32); 19] = [
    ("GOAL", 100),
    ("AERIAL GOAL", 20),
    ("LONG GOAL", 20),
    ("BACKWARDS GOAL", 20),
    ("BICYCLE GOAL", 20),
    ("TURTLE GOAL", 20),
    ("OVERTIME GOAL", 25),
    ("HAT TRICK", 25),
    ("EPIC SAVE", 75),
    ("SAVE", 50),
    ("SAVIOR", 25),
    ("ASSIST", 50),
    ("PLAYMAKER", 25),
    ("DEMOLITION", 0),
    ("EXTERMINATION", 25),
    ("SHOT ON GOAL", 10),
    ("CENTER BALL", 10),
    ("CLEAR BALL", 20),
    ("FIRST TOUCH", 0),
];
type Word = (f64, f64, f64, f64, String);
type Event = (f64, String);
/// The lines read in each area of one picture.
#[derive(Clone, Default, Debug, PartialEq)]
struct Rows {
    banner: Vec<String>,
    room: Vec<String>,
    list: Vec<String>,
    card: Vec<String>,
    /// Rocket League's line for a play, the points under it, and who scored.
    /// Each has a place of its own, whatever else is on the picture.
    play: String,
    /// It stands exactly in the middle, so no word of it is missing.
    whole: bool,
    gain: Option<u32>,
    scorer: String,
}
#[derive(serde::Serialize, Default, Debug, PartialEq)]
struct Found {
    game: &'static str,
    title: String,
    evidence: Vec<(f64, String)>,
}

/// Split the words of one picture by the area they were cropped from.
fn areas(words: Vec<Word>) -> Rows {
    let place = |y: std::ops::Range<f64>, x: std::ops::Range<f64>| {
        let mut row: Vec<_> = (words.iter())
            .filter(|w| y.contains(&w.1) && x.contains(&(w.0 + w.2 / 2.)))
            .collect();
        row.sort_by(|a, b| a.0.total_cmp(&b.0));
        // From its left end to its right one, the middle is the same.
        let ends = row.first().zip(row.last());
        let middle = ends.map_or(0., |(a, b)| (a.0 + b.0 + b.2) / 2.);
        let text: Vec<_> = row.iter().map(|w| w.4.as_str()).collect();
        (middle, text.join(" "))
    };
    let (middle, play) = place(-1.0..64., 420.0..1180.);
    let play = if (middle - 800.).abs() < 130. {
        play
    } else {
        String::new()
    };
    let gain = points(&place(64.0..150., 640.0..960.).1).first().copied();
    let scorer = place(190.0..345., 0.0..1600.).1;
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
        play,
        whole: (middle - 800.).abs() < 20.,
        gain,
        scorer,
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
/// Every bonus such as +100 in a line. Zeros are often read as letters, and
/// so is a one with a space before it.
fn points(text: &str) -> Vec<u32> {
    let text: String = text.replace("+ I", "+1").replace("+I", "+1");
    let text: Vec<char> = text.chars().collect();
    let digit = |i: usize| text.get(i).is_some_and(|c| c.is_ascii_digit());
    let close = |i: usize| digit(i) || text.get(i).is_some_and(|c| "OØøo".contains(*c));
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

/// A play of the local player in Rocket League.
#[derive(Clone, Debug, PartialEq)]
struct Play {
    at: f64,
    /// GOAL, SAVE, ASSIST or DEMOLITION.
    what: &'static str,
    /// The most special name it got, such as AERIAL GOAL or EPIC SAVE.
    kind: &'static str,
    /// The award that came with it: HAT TRICK, SAVIOR, PLAYMAKER...
    award: &'static str,
}
/// How a phrase is told.
fn told(name: &str) -> String {
    let mut text = name.to_lowercase();
    if let Some(first) = text.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    text
}
/// Plays of the local player, and in how many pictures a phrase was read.
fn soccer(frames: &[Rows]) -> (Vec<Play>, usize) {
    // Where each phrase was seen, as its first and last picture, and how often.
    struct Shown {
        name: &'static str,
        first: usize,
        last: usize,
        count: usize,
        /// The right points were next to it.
        paid: bool,
        /// It was read without a fault.
        exact: bool,
    }
    let mut shown: Vec<Shown> = vec![];
    let (mut evidence, mut sure) = (0, 0);
    for (i, rows) in frames.iter().enumerate() {
        // Nothing else brings a hundred points, so the word is not needed.
        let whole = (rows.gain == Some(100)).then_some("GOAL");
        // The first word tells the kind of a goal, if its points are there.
        let first = |name: &&str| {
            let kind = name.split(' ').next().unwrap_or("");
            name.ends_with(" GOAL")
                && *name != "SHOT ON GOAL"
                && (rows.play.split_whitespace()).any(|w| w.len() > 3 && alike(w, kind) > 0.8)
        };
        let kind = SOCCER.iter().map(|s| s.0).find(first);
        let read = phrase(&rows.play, SOCCER.iter().map(|s| s.0), 0.8)
            .or(kind.filter(|_| rows.gain == Some(20)));
        let Some(name) = whole.or(read) else {
            continue;
        };
        let (name, worth) = *SOCCER.iter().find(|s| s.0 == name).unwrap();
        let paid = worth > 0 && rows.gain == Some(worth);
        // So are the very words. One alone has to be in the middle, or it
        // could be the end of a longer line.
        let exact = rows.play.trim() == name && (rows.whole || name.contains(' '));
        evidence += 1;
        sure += usize::from(paid);
        match shown.iter_mut().rfind(|s| s.name == name) {
            Some(s) if i - s.last <= 4 => {
                (s.last, s.count) = (i, s.count + 1);
                s.paid |= paid;
                s.exact |= exact;
            }
            _ => shown.push(Shown {
                name,
                first: i,
                last: i,
                count: 1,
                paid,
                exact,
            }),
        }
    }
    // "EPIC SAVE" appears word by word, so it can look like a "SAVE" at first.
    let part_of = |s: &Shown| {
        !s.paid
            && s.count < 3
            && shown.iter().any(|o| {
                o.name.len() > s.name.len()
                    && o.name.ends_with(s.name)
                    && o.first <= s.last + 2
                    && s.first <= o.last + 2
            })
    };
    let real: Vec<&Shown> = (shown.iter())
        .filter(|s| {
            // The kind of a goal is told in two words, which is hard to
            // misread, and only after the goal.
            let after = s.name.ends_with(" GOAL")
                && s.name != "SHOT ON GOAL"
                && shown.iter().any(|g| {
                    g.name == "GOAL"
                        && g.paid
                        && (1..16).contains(&(s.first - g.first.min(s.first)))
                });
            (s.count >= 2 || s.paid || s.exact || after) && !part_of(s)
        })
        .collect();
    // "NAME SCORED!" comes at once, a few seconds before the points do.
    let mut scored: Vec<(usize, usize)> = vec![];
    for (i, rows) in frames.iter().enumerate() {
        let said = rows.scorer.split_whitespace().any(|w| {
            let word: String = (w.to_uppercase().chars())
                .map(|c| if matches!(c, 'Ø' | '0') { 'O' } else { c })
                .filter(char::is_ascii_alphabetic)
                .collect();
            word.contains("SCORE") && !word.contains("SCORES")
                || word.len() >= 5 && alike(&word, "SCORED") > 0.76
        });
        // The table of players has a column with nearly the same name.
        let table = ["GOALS", "ASSISTS", "SAVES", "SHOTS"];
        let whole = rows.scorer.to_uppercase();
        if !said || table.iter().filter(|w| whole.contains(**w)).count() >= 2 {
            continue;
        }
        match scored.last_mut() {
            Some(run) if i - run.1 <= 6 => run.1 = i,
            _ => scored.push((i, i)),
        }
    }
    let moment = |first: usize| {
        let near = scored
            .iter()
            .rfind(|s| s.0 <= first + 1 && first <= s.0 + 16);
        near.map_or(first.saturating_sub(3), |s| s.0) as f64 / RATE
    };
    let mut plays: Vec<Play> = vec![];
    for s in &real {
        let at = s.first as f64 / RATE;
        let (what, award) = match s.name {
            "HAT TRICK" => ("GOAL", true),
            name if name.ends_with("SHOT ON GOAL") => continue,
            name if name.ends_with("GOAL") => ("GOAL", false),
            "SAVIOR" => ("SAVE", true),
            name if name.ends_with("SAVE") => ("SAVE", false),
            "PLAYMAKER" => ("ASSIST", true),
            "ASSIST" => ("ASSIST", false),
            "EXTERMINATION" => ("DEMOLITION", true),
            "DEMOLITION" => ("DEMOLITION", false),
            _ => continue,
        };
        // Everything but the play itself belongs to the one before it.
        let own = s.name == what;
        let wait = if what == "GOAL" { 15. } else { 8. };
        // The next goal cannot come before the kick-off after this one.
        let same =
            |p: &&mut Play| p.what == what && at >= p.at && at - p.at < if own { 9. } else { wait };
        let owned = what == "GOAL" || award;
        if let Some(play) = plays.iter_mut().rev().find(same).filter(|_| owned) {
            if award {
                play.award = s.name;
            } else if !own {
                play.kind = s.name;
            }
            continue;
        }
        plays.push(Play {
            at: if what == "GOAL" { moment(s.first) } else { at },
            what,
            kind: if award { what } else { s.name },
            award: if award { s.name } else { "" },
        });
    }
    // Many clips end right after a goal, before its points. Then a shot that
    // was told together with the goal has to do.
    if let Some((first, last)) = scored.last().copied()
        && frames.len() - first < 20
        && let Some(shot) = real.iter().rfind(|s| s.name == "SHOT ON GOAL")
        && shot.last + 2 >= first
        && shot.first <= last + 4
        && frames.len() - shot.last < 8
        && plays
            .iter()
            .all(|p| p.at + 9. < first as f64 / RATE || p.at > last as f64 / RATE)
        && !plays
            .iter()
            .any(|p| p.what != "SAVE" && p.at + 1. >= first as f64 / RATE)
    {
        plays.push(Play {
            at: first as f64 / RATE,
            what: "GOAL",
            kind: "GOAL",
            award: "",
        });
    }
    plays.sort_by(|a, b| a.at.total_cmp(&b.at));
    // Two phrases with their points are never an accident.
    let evidence = if sure >= 2 { evidence.max(6) } else { evidence };
    (plays, evidence)
}
/// The best plays of a clip in a few words.
fn soccer_title(plays: &[Play]) -> String {
    let of = |what: &str| -> Vec<&Play> { plays.iter().filter(|p| p.what == what).collect() };
    let award = |list: &[&Play], name: &str| list.iter().any(|p| p.award == name);
    // One kind for all, or only what they are.
    let named = |list: &[&Play], what: &str| {
        let kind = list[0].kind;
        let kind = if list.iter().all(|p| p.kind == kind) {
            kind
        } else {
            what
        };
        match list.len() {
            1 => told(kind),
            n => format!("{n} {}s", kind.to_lowercase()),
        }
    };
    let mut parts: Vec<String> = vec![];
    let goals = of("GOAL");
    if !goals.is_empty() {
        let mut text = named(&goals, "GOAL");
        if award(&goals, "HAT TRICK") {
            text = match goals.len() {
                1 => format!("{} for a hat trick", text),
                _ => format!("{text} and a hat trick"),
            };
        }
        parts.push(text);
    }
    let saves = of("SAVE");
    if !saves.is_empty() {
        parts.push(named(&saves, "SAVE"));
    }
    let assists = of("ASSIST");
    if !assists.is_empty() {
        parts.push(named(&assists, "ASSIST"));
    }
    if parts.is_empty() {
        let hits = of("DEMOLITION");
        return if hits.is_empty() {
            String::new()
        } else if award(&hits, "EXTERMINATION") {
            "Extermination".into()
        } else {
            named(&hits, "DEMOLITION")
        };
    }
    let Some(more) = parts.get(1).map(|p| inside(p)) else {
        return parts.swap_remove(0);
    };
    let first = &parts[0];
    if !first.contains("hat trick") {
        return format!("{first} and {more}");
    }
    // Another "and" would tie it to the hat trick.
    let one = match more.chars().next() {
        Some('0'..='9') => "",
        Some('a' | 'e') => "an ",
        _ => "a ",
    };
    format!("{first}, plus {one}{more}")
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
/// How a round or match ended, such as "WON ROUND 4" or "MATCH LOST".
fn result(line: &str) -> Option<&'static str> {
    // Letters only. "LOSTROUND3" comes without spaces, and "WON" is read as
    // "ON" while it appears.
    let line: String = line
        .to_uppercase()
        .chars()
        .filter(char::is_ascii_uppercase)
        .collect();
    let has = |text: &str| line.contains(text);
    let round = has("ROUND");
    match () {
        _ if has("MATCHWON") || has("WONMATCH") => Some("Match won"),
        _ if has("MATCHLOST") || has("LOSTMATCH") => Some("Match lost"),
        _ if round && (has("WONROUND") || has("ROUNDWON")) => Some("Round won"),
        _ if round && (has("LOSTROUND") || has("ROUNDLOST")) => Some("Round lost"),
        _ => None,
    }
}
struct Kill {
    at: usize,
    head: bool,
}
struct Siege {
    events: Vec<Event>,
    evidence: usize,
    place: Vec<Option<String>>,
    kills: Vec<Kill>,
}
/// Kills of the local player, results and uneven fights in Siege.
fn siege(frames: &[Rows]) -> Siege {
    let (place, mut evidence) = rooms(frames);
    // "Kill Assists", also as "Kill As ists".
    let assist = |text: &str| {
        let text: String = text.to_lowercase().split_whitespace().collect();
        text.contains("assis") || text.contains("killas")
    };
    let (mut stack, mut centre, mut watching) = (vec![], vec![], HashSet::new());
    let mut results: Vec<(&str, Vec<usize>)> = vec![];
    let mut fights: Vec<((u32, u32), Vec<usize>)> = vec![];
    let (mut heads, mut helps, mut won) = (vec![], vec![], vec![]);
    // Pictures with a bonus for the end of a round, and those close to one.
    let over: Vec<bool> = (frames.iter())
        .map(|r| {
            let list = r.list.join(" ").to_lowercase();
            ["round", "victory", "match b"]
                .iter()
                .any(|w| list.contains(w))
        })
        .collect();
    let closing = |i: usize| over[i.saturating_sub(6)..(i + 7).min(over.len())].contains(&true);
    for (i, rows) in frames.iter().enumerate() {
        let items = &rows.list;
        let words = items.join(" ");
        // A bonus and its name are often read as two lines. A hundred points
        // can also be for a round that was won.
        let hundreds = points(&words).into_iter().filter(|v| *v == 100).count();
        let named: usize = (items.iter())
            .filter(|l| !assist(l))
            .map(|l| kill_words(l, true))
            .sum();
        let kills = match () {
            _ if closing(i) => named,
            // "Kill Assists" can be read as two lines.
            _ if assist(&words) => named.min(hundreds),
            _ => named.max(hundreds),
        };
        stack.push(kills);
        evidence += kills;
        if over[i] {
            won.push(i);
            evidence += 1;
        }
        if words.to_lowercase().contains("head sh") || words.contains("Shot +20") {
            heads.push(i);
        }
        if assist(&words) {
            helps.push(i);
        }
        // Kills in a row add up at the crosshair: 120, 220, 340.
        let sum = (rows.banner.iter().flat_map(|l| points(l)))
            .filter(|v| *v >= 100 && v % 100 <= 60 && v % 5 == 0 && *v < 800)
            .max();
        centre.push(sum);
        let mut card = rows.card.iter().flat_map(|l| l.split_whitespace());
        if card.any(|w| alike(&w.to_uppercase(), "WATCHING") > 0.8) {
            watching.insert(i);
        }
        // The words of a large line can be read as several.
        let whole = rows.banner.join(" ");
        let lines = rows.banner.iter().map(String::as_str);
        if let Some(name) = lines.chain([whole.as_str()]).find_map(result) {
            entry(&mut results, name).push(i);
            evidence += 1;
        }
        for line in &rows.banner {
            if let Some(sides) = odds(line) {
                entry(&mut fights, sides).push(i);
                evidence += 1;
            }
        }
    }
    let part = |from: usize, count: usize| &stack[from..(from + count).min(stack.len())];
    // First what the crosshair says, which is quicker and counts by itself.
    let mut times: Vec<usize> = vec![];
    let (mut before, mut since) = (0, 0);
    for (i, sum) in centre.iter().enumerate() {
        let Some(sum) = sum else {
            continue;
        };
        if i - since > 5 {
            before = 0;
        }
        // One lone reading of a number is too little.
        let list = part(i, 6).iter().any(|v| *v > 0);
        let again = centre[i + 1..].iter().take(3).any(|v| *v == Some(*sum));
        // A sum that was read only once can be wrong, but not that it is there.
        let count = match (sum / 100) as usize {
            count if again => count,
            count => count.min(before + 1),
        };
        if count > before && (list || again) {
            times.extend(std::iter::repeat_n(i, count - before));
            before = count;
        }
        since = i;
    }
    // Then the list. A line stays for about five seconds, and one more line
    // is one more kill. It starts up to two seconds after the crosshair.
    let mut unseen = times.clone();
    for (i, kills) in stack.iter().enumerate() {
        let earlier = stack[i.saturating_sub(4)..i].iter().max().unwrap_or(&0);
        for _ in *earlier..*kills {
            if let Some(at) = unseen.iter().position(|t| *t <= i + 1 && i <= *t + 5) {
                unseen.remove(at);
                continue;
            }
            // Once is enough where the line names more than the kill.
            let full = frames[i].list.join(" ").to_lowercase();
            let full = full.contains("head sh") || full.contains("penetr");
            let steady = part(i, 8).iter().filter(|v| **v > 0).count() + usize::from(full);
            // While the list scrolls, a line can be missing for a moment.
            let near = times.iter().any(|t| *t <= i && i <= t + 9 && *kills <= 2);
            if steady >= 2
                && !(near && *earlier == 0 && part(i.saturating_sub(9), 9).iter().any(|v| *v > 0))
            {
                times.push(i);
            }
        }
    }
    times.sort();
    let kills: Vec<Kill> = (times.iter().enumerate())
        .map(|(n, at)| {
            // Its line comes with it, or before the next kill.
            let next = times.get(n + 1).copied().unwrap_or(usize::MAX);
            let own = centre[*at].map(|sum| {
                let last = match n.checked_sub(1).map(|n| times[n]) {
                    Some(t) if at - t <= 5 => centre[t].unwrap_or(0) % 100,
                    _ => 0,
                };
                (sum % 100).saturating_sub(last) >= 20
            });
            let head =
                own.unwrap_or_else(|| heads.iter().any(|h| h >= at && *h <= at + 4 && *h < next));
            Kill { at: *at, head }
        })
        .collect();
    let mut events: Vec<Event> = kills
        .iter()
        .map(|k| {
            let near = nearest(&place, k.at).map_or(String::new(), |n| format!(" in {n}"));
            let what = if k.head { "Headshot" } else { "Kill" };
            (k.at as f64 / RATE, format!("{what}{near}"))
        })
        .collect();
    for (first, _) in runs(&helps, 4) {
        // A kill beside it can be read as part of the same line.
        if helps
            .iter()
            .filter(|h| (first..first + 12).contains(*h))
            .count()
            >= 2
        {
            events.push((first as f64 / RATE, "Assist".into()));
        }
    }
    // The last round of a match says both. The match is what counts.
    let mut ends: Vec<(usize, &str)> = (results.iter())
        .filter(|(_, samples)| samples.len() >= 2)
        .map(|(name, samples)| (samples[0], *name))
        .collect();
    let bonus = |text: &str| {
        let seen = |r: &Rows| r.list.iter().any(|l| l.to_lowercase().contains(text));
        frames.iter().filter(|r| seen(r)).count() >= 2
    };
    if bonus("victory") && !ends.iter().any(|e| e.1.starts_with("Match")) {
        let at = ends.iter().rfind(|e| e.1 == "Round won").map(|e| e.0);
        if let Some(at) = at.or(won.first().copied()) {
            ends.retain(|e| e.0 != at);
            ends.push((at, "Match won"));
        }
    } else if ends.is_empty()
        && let Some(at) = won.first()
        && won.len() >= 2
        && bonus("round w")
    {
        ends.push((*at, "Round won"));
    }
    events.extend(
        ends.iter()
            .map(|(at, name)| (*at as f64 / RATE, name.to_string())),
    );
    for ((mine, theirs), samples) in &fights {
        let own = |i: &&usize| (i.saturating_sub(1)..=**i + 1).all(|n| !watching.contains(&n));
        let alive: Vec<_> = samples.iter().filter(own).collect();
        if *mine == 1 && *theirs >= 2 && alive.len() >= 2 {
            events.push((*alive[0] as f64 / RATE, format!("1 vs {theirs}")));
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
    if ball_hits > shots.evidence {
        let title = soccer_title(&ball);
        let label = |p: &Play| match p.award {
            "" => told(p.kind),
            award => format!("{}, {}", told(p.kind), award.to_lowercase()),
        };
        return Found {
            game: "Rocket League",
            title,
            evidence: ball.iter().map(|p| (p.at, label(p))).collect(),
        };
    }
    let has = |label: &str| shots.events.iter().any(|e| e.1 == label);
    let mut title = String::new();
    if !shots.kills.is_empty() {
        let count = shots.kills.len();
        title = match count {
            1 if shots.kills[0].head => "Headshot".into(),
            1 => "Kill".into(),
            _ if shots.kills.iter().all(|k| k.head) => format!("{count} headshots"),
            _ => format!("{count} kills"),
        };
        let near = shots
            .kills
            .iter()
            .filter_map(|k| nearest(&shots.place, k.at));
        let most = counted(near)
            .into_iter()
            .reduce(|a, b| if b.1 > a.1 { b } else { a });
        // A room only when nearly all of it happened there.
        if let Some((name, times)) = most
            && times * 4 >= count * 3
        {
            title += &format!(" in {name}");
        }
    } else {
        let count = shots.events.iter().filter(|e| e.1 == "Assist").count();
        if count > 0 {
            title = match count {
                1 => "Assist".into(),
                _ => format!("{count} assists"),
            };
        }
    }
    let fight = shots.events.iter().find(|e| e.1.starts_with("1 vs"));
    if let Some((_, fight)) = fight
        && (has("Round won") || has("Match won"))
    {
        let more = match title.is_empty() {
            true => String::new(),
            false => format!(", {}", inside(&title)),
        };
        title = format!("{} clutch{more}", fight.replace(" vs ", "v"));
    } else if let Some(end) = ["Match won", "Round won"].into_iter().find(|r| has(r)) {
        title = match title.is_empty() {
            true => end.into(),
            false => format!("{title}, {}", end.to_lowercase()),
        };
    }
    Found {
        game: "Rainbow Six Siege",
        title,
        evidence: shots.events,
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
            ..Rows::default()
        }
    }
    /// A play as Rocket League tells it, and the line about who scored.
    fn play(name: &str, gain: u32, scorer: &str) -> Rows {
        Rows {
            play: name.into(),
            gain: (gain > 0).then_some(gain),
            scorer: scorer.into(),
            ..Rows::default()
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
    fn one_goal_is_one_goal_with_all_its_names() {
        // Scored at 5 seconds. The rest of it comes later, in the replay.
        let found = summarise(
            &clip(&[
                (4, play("CENTER BALL", 10, "")),
                (6, Rows::default()),
                (3, play("SHOT ON GOAL", 10, "THYROSC SCORED!")),
                (1, play("", 0, "THYR@SC SCOREDI")),
                (3, play("GOAL", 100, "THYROSC SCORED!")),
                (2, play("", 0, "")),
                (4, play("AERIAL GOAL", 20, "")),
                (1, Rows::default()),
                (3, play("HAT TRICK", 25, "")),
                (9, Rows::default()),
            ]),
            "",
        );
        assert_eq!(found.game, "Rocket League");
        assert_eq!(found.title, "Aerial goal for a hat trick");
        assert_eq!(found.evidence, [(5., "Aerial goal, hat trick".to_string())]);
    }
    #[test]
    fn two_goals_and_a_save_stay_three_plays() {
        let goal = |name: &str| {
            [
                (4, play("SHOT ON GOAL", 10, "OSLEA SCORED!")),
                (4, play("GOAL", 100, "OSLEA SCORED!")),
                (4, play(name, 20, "")),
                (20, Rows::default()),
            ]
        };
        let save = [
            (1, play("SAVE", 0, "")),
            (3, play("EPIC SAVE", 75, "")),
            (2, play("SAVIOR", 25, "")),
            (8, Rows::default()),
        ];
        let parts = [&save[..], &goal("LONG GOAL"), &goal("AERIAL GOAL")].concat();
        let found = summarise(&clip(&parts), "");
        assert_eq!(found.title, "2 goals and epic save");
        let labels: Vec<_> = found.evidence.iter().map(|e| e.1.as_str()).collect();
        assert_eq!(labels, ["Epic save, savior", "Long goal", "Aerial goal"]);
        let mut parts = parts;
        parts.insert(11, (3, play("HAT TRICK", 25, "")));
        assert_eq!(
            title(&parts[8..]),
            "Aerial goal for a hat trick",
            "the last goal alone"
        );
        parts.truncate(7);
        parts.push((3, play("HAT TRICK", 25, "")));
        assert_eq!(
            title(&parts),
            "Long goal for a hat trick, plus an epic save"
        );
    }
    #[test]
    fn goals_of_others_are_not_told() {
        // Someone else scores, and it was my pass.
        let mut parts = vec![
            (6, play("CLEAR BALL", 20, "")),
            (4, play("SHOT ON GOAL", 10, "WAZO SCORED!")),
            (4, play("ASSIST", 50, "WAZO SCORED!")),
            (6, Rows::default()),
        ];
        assert_eq!(title(&parts), "Assist");
        // They score against me. The table of players says SCORE as well.
        parts = vec![
            (6, play("CLEAR BALL", 20, "")),
            (6, play("", 0, "ALPHA SCORED!")),
            (8, play("", 0, "SCORE GOALS ASSISTS SAVES SHOTS")),
        ];
        assert_eq!(title(&parts), "");
        // A clip that ends with the goal, before its points are shown.
        parts = vec![
            (6, play("CENTER BALL", 10, "")),
            (3, play("CENTER BALL", 10, "THYROSC SCORED!")),
            (4, play("SHOT ON GOAL", 10, "THYROSC SCORED!")),
        ];
        assert_eq!(title(&parts), "Goal");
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
    fn siege_tells_kills_from_other_points() {
        let list = |l: &[&str]| rows(&[], "2F Lockers", l, &[]);
        let sum = |v: &str, l: &[&str]| rows(&[v], "2F Lockers", l, &[]);
        let one = ["+100", "Kill", "Head Shot +20"];
        // A hundred points for the round are no kill.
        let mut parts = vec![
            (6, list(&[])),
            (1, sum("+120", &[])),
            (5, sum("+120", &one)),
            (
                1,
                rows(
                    &["ON ROUND7"],
                    "",
                    &["+100", "Kill", "+100", "Round Win"],
                    &[],
                ),
            ),
            (4, rows(&["WON ROUND IO"], "", &["+100", "Round Win"], &[])),
        ];
        assert_eq!(title(&parts), "Headshot in Lockers, round won");
        parts.push((4, rows(&[], "", &["+2000", "Match Victory"], &[])));
        assert_eq!(title(&parts), "Headshot in Lockers, match won");
        // Three in a row, though the list only has room for two.
        let two = ["+100", "Kill", "+100", "Kill"];
        parts = vec![
            (6, list(&[])),
            (2, sum("+120", &one)),
            (3, sum("+220", &two)),
            (4, sum("+340", &two)),
            (8, list(&two)),
        ];
        assert_eq!(title(&parts), "3 kills in Lockers");
        parts = vec![
            (6, list(&[])),
            (
                5,
                rows(&["LOSTROUND3"], "", &["+10", "Enemy Identified"], &[]),
            ),
            (9, rows(&["ROUND 4-MATCH POINT"], "", &[], &[])),
        ];
        let found = summarise(&clip(&parts), "Siege");
        assert_eq!(found.evidence, [(3., "Round lost".to_string())]);
        assert_eq!(found.title, "");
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
        assert_eq!(title(&parts), "Assist, round won");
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
    /// Prints what is found in words that were read before, so that a change
    /// can be judged on many clips at once. VESPER_WORDS is a folder with one
    /// file of read_text's output for each clip.
    #[test]
    #[ignore = "Needs words read from real clips"]
    fn titles_of_read_clips() {
        let folder = PathBuf::from(std::env::var_os("VESPER_WORDS").unwrap());
        let mut files: Vec<_> = (fs::read_dir(folder).unwrap().flatten())
            .map(|f| f.path())
            .collect();
        files.sort();
        for file in files {
            let text = fs::read_to_string(&file).unwrap();
            let frames: Vec<_> = text
                .lines()
                .map(|line| areas(serde_json::from_str(line).unwrap()))
                .collect();
            let found = summarise(&frames, "");
            let name = file.file_stem().unwrap().to_string_lossy();
            println!("TITLE\t{name}\t{}", serde_json::to_string(&found).unwrap());
        }
    }
}
