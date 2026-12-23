"""Measure WGC delivery, reuse and encoder delay separately from game FPS."""
import argparse
import csv
import json
from pathlib import Path

from timing import deadline, percentile


def rows(folder, file):
    with (folder / file).open() as stream:
        for row in csv.DictReader(stream):
            yield {k: int(v) for k, v in row.items()}


def check(folder, start=0, seconds=None):
    report = json.loads((folder / 'replay.json').read_text())
    native = report['native']
    marks = {clip['last'] for clip in report.get('clips', [])}
    frequency, origin = native['frequency'], native['origin']
    count = native['converted']
    first = start*120
    end = count if seconds is None else first+seconds*120
    if not 0 <= first < end <= count or frequency <= 0:
        raise ValueError('Invalid or incomplete measurement window')
    frames = list(rows(folder, 'wgc.csv'))
    if any(a['system_100ns'] > b['system_100ns'] or a['acquired_qpc'] > b['acquired_qpc']
           for a, b in zip(frames, frames[1:])):
        raise ValueError('Unordered source timestamps')
    picks = rows(folder, 'selection.csv')
    packets = rows(folder, 'encode.csv')
    ages, all_ages, delay = [], [], []
    repeats = longest = run = total = 0
    previous = -1
    seen = eligible = buffered = 0
    for i, (pick, packet) in enumerate(zip(picks, packets, strict=True)):
        seen += 1
        due = deadline(origin, i, frequency)
        if (pick['slot'] != i or packet['slot'] != i or packet['sequence'] != i
                or packet['generation'] or packet['bytes'] <= 0 or pick['deadline_qpc'] != due
                or not due <= pick['selected_qpc'] <= packet['submit_qpc'] <= packet['ready_qpc']):
            raise ValueError(f'Invalid slot or timing at {i}')
        index = pick['sample']
        if index == -2:
            total += 1
            if previous < 0:
                raise ValueError('Repeat without prior frame')
        elif not previous < index < len(frames):
            raise ValueError('Invalid source ordering')
        else:
            previous = index
        frame = frames[previous]
        stamp = frame['system_100ns']
        if stamp*frequency > due*10_000_000 or frame['acquired_qpc'] > due:
            raise ValueError('Frame arrived after deadline')
        while (eligible < len(frames) and frames[eligible]['acquired_qpc'] <= due
               and frames[eligible]['system_100ns']*frequency <= due*10_000_000):
            eligible += 1
        age = (pick['selected_qpc']*10_000_000 - stamp*frequency)/(frequency*10000)
        older = stamp < frames[eligible-1]['system_100ns']
        if older and (i in marks or index == -2 or age >= 8):
            raise ValueError(f'Unusable buffered input at slot {i}')
        if not first <= i < end:
            continue
        buffered += int(older)
        all_ages.append(age)
        delay.append((packet['ready_qpc']-due)*1000/frequency)
        if index == -2:
            repeats += 1
            run += 1
            longest = max(longest, run)
        else:
            run = 0
            ages.append(age)
    if (total != native['repeated_frames'] or len(delay) != end-first
            or native['encoder']['packets'] != count or seen != count):
        raise ValueError('Frame totals disagree')
    arrivals = sum(deadline(origin, first, frequency) <= f['acquired_qpc'] < deadline(origin, end, frequency)
                   for f in frames)
    duration = (end-first)/120
    return dict(start_s=start, seconds=duration, frames=end-first, arrivals_hz=arrivals/duration,
                fresh_hz=len(ages)/duration, repeats=repeats, longest_repeat=longest, buffered=buffered,
                fresh_age_p99_ms=percentile(ages, 99), all_age_p99_ms=percentile(all_ages, 99),
                deadline_to_ready_p99_ms=percentile(delay, 99))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('folder', type=Path)
    parser.add_argument('--start', type=int, default=0)
    parser.add_argument('--seconds', type=int)
    args = parser.parse_args()
    print(json.dumps(check(args.folder, args.start, args.seconds), indent=2))
