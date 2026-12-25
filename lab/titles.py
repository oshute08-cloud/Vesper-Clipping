"""Suggest a title for one finished clip from words the game itself showed.

The clip is decoded once at two pictures a second, only the HUD areas are kept
and Windows reads them on this PC. A title always comes with the moments it is
based on. Without clear evidence there is no title. Supported: Rainbow Six
Siege and Rocket League with an English HUD.
"""
from collections import Counter
from difflib import SequenceMatcher
import json
import os
from pathlib import Path
import re
import subprocess as sp
import sys
import threading

from join_parts import LOCAL, cancelled, checkpoint, monitor
from replay import BIN, FF

RATE = 2
SIZE = (1600, 1200)
FLAGS = getattr(sp, 'CREATE_NO_WINDOW', 0) | getattr(sp, 'IDLE_PRIORITY_CLASS', 0)
# Pictures are read at twice their size. The areas in 1920 x 1080 pixels are
# the middle banner, the room name, the score list and the player card.
FILTER = (f'fps={RATE},format=gray,split=4[a][b][c][d];[a]crop=800:370:560:190[a1];'
          '[b]crop=800:50:560:818[b1];[c]crop=290:180:1430:500[c1];[d]crop=510:180:270:740[d1];'
          '[c1][d1]hstack[e];[a1][b1][e]vstack=3,scale=1600:1200:flags=bicubic')
VERSION = 1

# Phrases for the local player, how they are told, and how much they matter.
SOCCER = {
    'GOAL': ('Goal', 5), 'AERIAL GOAL': ('Aerial goal', 7), 'LONG GOAL': ('Long goal', 7),
    'BACKWARDS GOAL': ('Backwards goal', 7), 'BICYCLE GOAL': ('Bicycle goal', 8),
    'TURTLE GOAL': ('Turtle goal', 8), 'OVERTIME GOAL': ('Overtime goal', 9),
    'HAT TRICK': ('Hat trick', 10), 'EPIC SAVE': ('Epic save', 6), 'SAVE': ('Save', 4), 'SAVIOR': ('Savior', 6),
    'ASSIST': ('Assist', 3), 'PLAYMAKER': ('Playmaker', 6), 'DEMOLITION': ('Demolition', 2),
    'EXTERMINATION': ('Extermination', 6), 'SHOT ON GOAL': ('', 0), 'CENTER BALL': ('', 0),
    'CLEAR BALL': ('', 0), 'FIRST TOUCH': ('', 0),
}
RESULTS = {'ROUND WON': 'Round won', 'ROUND LOST': 'Round lost', 'MATCH WON': 'Match won',
           'MATCH LOST': 'Match lost'}
SCOREBOARD = ('SCORE', 'GOALS', 'ASSISTS', 'SAVES', 'SHOTS')


def areas(words):
    """Split the words of one picture by the area they were cropped from."""
    found = {'banner': [], 'room': [], 'list': [], 'card': []}
    for x, y, _, height, text in words:
        name = ('banner' if y < 740 else 'room' if y < 840 else 'list' if x < 580 else 'card')
        found[name].append((y+height/2, x, text))
    rows = {}
    for name, items in found.items():
        lines = []
        for y, x, text in sorted(items):
            if lines and abs(lines[-1][0]-y) < 16:
                lines[-1][1].append((x, text))
            else:
                lines.append((y, [(x, text)]))
        rows[name] = [' '.join(t for _, t in sorted(line)) for _, line in lines]
    return rows


def alike(a, b):
    return SequenceMatcher(None, a, b).ratio()


def points(text):
    """Every bonus such as +100 in a line. Zeros are often read as letters."""
    out = []
    for match in re.findall(r'[+*]\s?([0-9OØo]{1,4})(?![0-9])', text):
        value = re.sub('[OØo]', '0', match)
        if value.isdigit():
            out.append(int(value))
    return out


def phrase(line, known, least=.82):
    """The known phrase a line shows, tolerating a few misread letters."""
    clean = re.sub(r'[^A-Z ]', '', re.sub(r'\S*[+*]\S*', ' ', line.upper()))
    clean = ' '.join(clean.split())
    best = max(known, key=lambda k: (alike(clean, k), len(k)))
    return best if clean and alike(clean, best) >= least else None


def runs(samples, gap):
    """Join neighbouring sample numbers into (first, count) runs."""
    out = []
    last = None
    for i in samples:
        if last is not None and i-last <= gap:
            out[-1][1] += 1
        else:
            out.append([i, 1])
        last = i
    return [tuple(r) for r in out]


def soccer(frames):
    """Events of the local player in Rocket League."""
    seen = {}
    worth = {}
    for i, rows in enumerate(frames):
        whole = ' '.join(rows['banner']).upper()
        if sum(word in whole for word in SCOREBOARD) >= 3:
            continue
        for j, line in enumerate(rows['banner']):
            name = phrase(line, SOCCER)
            if name:
                seen.setdefault(name, []).append(i)
                near = points(' '.join(rows['banner'][j:j+2]))
                worth.setdefault(name, {})[i] = max(near, default=0)
    events = []
    for name, samples in seen.items():
        label, weight = SOCCER[name]
        if not weight:
            continue
        for first, count in runs(samples, 3):
            nearby = [v for i, v in worth[name].items() if first <= i < first+count+4]
            # A goal has to show its hundred points as well.
            # One reading is enough when the bonus was read with it.
            if (count >= 2 and (name != 'GOAL' or max(nearby) == 100)
                    or name != 'GOAL' and worth[name][first] in (20, 25, 50)):
                events.append((first/RATE, label, weight))
    return sorted(events), sum(map(len, seen.values()))


def rooms(frames):
    """The most common reading of the room near each picture."""
    clean = []
    for rows in frames:
        text = ' '.join(rows['room'])
        match = re.search(r'(?:(\d|[Il|])\s?F|EXT|B)\s([A-Z][A-Za-z\' ]{2,30})$', text.strip(' .-—•'))
        clean.append(match[2].strip() if match else None)
    # Words can be missing from a name. Complete it when only one room fits.
    counts = Counter(filter(None, clean))
    common = [n for n in counts if counts[n] >= 3]

    def whole(name):
        fits = [n for n in common if name in n]
        longest = max(fits, key=len, default=name)
        return longest if all(n in longest for n in fits) else None
    clean = [whole(name) if name else None for name in clean]
    counts = Counter(filter(None, clean))
    # A lone reading is more likely to be wrong than right.
    return [name if name and counts[name] >= 3 else None for name in clean], sum(counts.values())


def siege(frames):
    """Kills of the local player, results and uneven fights in Siege."""
    place, evidence = rooms(frames)
    stack = []
    centre = []
    watching = set()
    results = {}
    odds = {}
    for i, rows in enumerate(frames):
        items = rows['list']
        kills = 0
        for j, line in enumerate(items):
            both = f"{line} {items[j+1] if j+1 < len(items) else ''}"
            if re.search(r'assis', both, re.I):
                continue
            if re.search(r'\b[KR]i[il1][lr1]?\b', line) or 100 in points(line):
                kills += 1
        # The bonus and its name are often read as two lines.
        words = ' '.join(items)
        if not re.search(r'assis', words, re.I):
            named = len(re.findall(r'\b[KR]i[il1][lr1]\b', words))
            kills = max(named, points(words).count(100))
        elif kills:
            kills = 1
        stack.append(kills)
        evidence += kills
        banner = rows['banner']
        if any(v in (100, 110, 120, 125, 150) for line in banner for v in points(line)):
            centre.append(i)
        if any(alike(w.upper(), 'WATCHING') > .8 for line in rows['card'] for w in line.split()):
            watching.add(i)
        for line in banner:
            for name in RESULTS:
                if name in line.upper() or phrase(line, [name], .88):
                    results.setdefault(name, []).append(i)
            match = re.search(r'(?<!\d)([0-5])\s?VS\s?([0-5])(?!\d)', line.upper())
            if match:
                odds.setdefault((int(match[1]), int(match[2])), []).append(i)
    times = []
    # A bonus stays for about five seconds. A deeper list is another kill.
    for i, kills in enumerate(stack):
        before = max(stack[max(0, i-3):i], default=0)
        times += [i]*max(0, kills-before)
    # So does a new bonus at the crosshair, which lasts two seconds.
    for first, _ in runs(centre, 2):
        if stack[first:first+5].count(0) < 5 and all(abs(first-t) > 3 for t in times):
            times.append(first)
    kills = []
    for t in sorted(times):
        steady = sum(1 for v in stack[t:t+8] if v)
        if steady >= 2 and not (kills and stack[t] <= 1 and t-kills[-1] < 3):
            kills.append(t)
    events = [(t/RATE, f"Kill{' in ' + near if (near := nearest(place, t)) else ''}", 5) for t in kills]
    for name, samples in results.items():
        if len(samples) >= 2:
            events.append((samples[0]/RATE, RESULTS[name], 3))
    for (mine, theirs), samples in odds.items():
        alive = [i for i in samples if not {i-1, i, i+1} & watching]
        if mine == 1 and theirs >= 2 and len(alive) >= 2:
            events.append((alive[0]/RATE, f'1 vs {theirs}', 4))
    return sorted(events), evidence, place, kills


def nearest(place, t):
    for step in range(0, 9):
        for i in (t-step, t+step):
            if 0 <= i < len(place) and place[i]:
                return place[i]
    return None


def listed(names):
    return names[0] if len(names) == 1 else f"{', '.join(names[:-1])} and {names[-1]}"


def summarise(frames, game=''):
    """Decide the game, its events and a title. Any part can be missing."""
    ball, ball_hits = soccer(frames)
    shots, siege_hits, place, kills = siege(frames)
    if 'Rocket League' in game:
        siege_hits = 0
    elif 'Siege' in game or 'Rainbow' in game:
        ball_hits = 0
    if max(ball_hits, siege_hits) < 6:
        return dict(game='', title='', evidence=[])
    if ball_hits > siege_hits:
        best = {}
        for _, label, weight in ball:
            best[label] = (weight, best.get(label, (0, 0))[1]+1)
        # "Goal" says nothing next to the kind of goal it was.
        goals = best.get('Goal', (0, 0))[1]
        special = [k for k in best if k.endswith(' goal')]
        if special and goals <= sum(best[k][1] for k in special):
            best.pop('Goal', None)
        order = sorted(best, key=lambda k: -best[k][0])
        order = [k for k in order if best[k][0] >= 3 or len(order) == 1][:2]
        names = [k if best[k][1] == 1 else f'{best[k][1]} {k.lower()}s' for k in order]
        title = listed([names[0], *(n.lower() for n in names[1:])]) if names else ''
        return dict(game='Rocket League', title=title,
                    evidence=[[t, label] for t, label, _ in ball])
    title = ''
    labels = [label for _, label, _ in shots]
    fight = next((label for label in labels if label.startswith('1 vs')), None)
    if kills:
        where = Counter(filter(None, (nearest(place, t) for t in kills))).most_common(1)
        title = f'{len(kills)} kills' if len(kills) > 1 else 'Kill'
        if where and where[0][1]*2 >= len(kills):
            title += f' in {where[0][0]}'
    if fight and ('Round won' in labels or 'Match won' in labels):
        title = f"{fight.replace(' vs ', 'v')} clutch" + (f', {title[0].lower()+title[1:]}' if title else '')
    elif title and (end := next((r for r in ('Match won', 'Round won') if r in labels), None)):
        title += f', {end.lower()}'
    return dict(game='Rainbow Six Siege', title=title, evidence=[[t, label] for t, label, _ in shots])


def read(path):
    """The words in every sampled picture."""
    def start(decoder):
        return sp.Popen([FF, '-v', 'error', '-nostdin', *decoder, '-threads', '2', *LOCAL, '-i', path, '-an',
                         '-filter_complex_threads', '2', '-filter_complex', FILTER, '-f', 'rawvideo', 'pipe:1'],
                        stdout=sp.PIPE, stderr=sp.DEVNULL, creationflags=FLAGS)
    for decoder in (['-hwaccel', 'd3d11va'], []):
        with start(decoder) as video, sp.Popen([BIN / 'read_text.exe', *map(str, SIZE)], stdin=video.stdout,
                                               stdout=sp.PIPE, stderr=sp.DEVNULL, creationflags=FLAGS) as reader:
            video.stdout.close()
            finished = threading.Event()

            def guard():
                while not finished.wait(.1):
                    if cancelled.is_set():
                        video.kill()
                        reader.kill()
                        return
            threading.Thread(target=guard, daemon=True).start()
            try:
                frames = [areas(json.loads(line)) for line in reader.stdout]
            finally:
                finished.set()
        checkpoint()
        if frames and not reader.returncode:
            return frames
    raise ValueError('The clip could not be read')


if __name__ == '__main__':
    request = json.loads(sys.stdin.buffer.readline())
    threading.Thread(target=monitor, daemon=True).start()
    try:
        source = Path(request['path'])
        if not source.is_file():
            raise FileNotFoundError(source)
        result = summarise(read(source), request.get('game', ''))
        sys.stdout.buffer.write(json.dumps(dict(result, version=VERSION), ensure_ascii=False).encode()+b'\n')
        sys.stdout.flush()
    except InterruptedError:
        code = 6
    except OSError:
        code = 4
    except (ValueError, KeyError, sp.SubprocessError):
        code = 5
    else:
        code = 0
    sys.stdout.flush()
    # The monitor thread waits on a pipe the app may keep open.
    os._exit(code)
