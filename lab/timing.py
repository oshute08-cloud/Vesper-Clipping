"""Offline WGC timing analysis. The acquisition trial has no NVENC or readback."""
import csv
import math
from pathlib import Path


def percentile(values, p):
    if not values:
        return None
    return sorted(values)[math.ceil(len(values) * p / 100) - 1]


def deadline(origin, slot, frequency, numerator=120, denominator=1):
    return origin + slot * frequency * denominator // numerator


def analyse_wgc(path: Path, meta):
    frequency = meta['frequency']
    start, end = meta['start'], meta['end']
    if frequency <= 0 or end <= start + frequency:
        raise ValueError('Need a positive clock and more than one second')
    frames = []
    dequeue_us = []
    hold_us = []
    with path.open() as stream:
        for row in csv.DictReader(stream):
            # WGC stamps are 100 ns units. Rescale the absolute epoch as integers.
            source = int(row['system_100ns']) * frequency // 10_000_000
            signal = int(row['signal_qpc'])
            acquired = int(row['acquired_qpc'])
            released = int(row['released_qpc'])
            if not (start <= acquired < end and 0 < signal <= acquired <= released):
                raise ValueError('Invalid acquisition clock order')
            # A time stamp can lead dequeue on this adapter. Retain that
            # signed residual and delay eligibility until both clocks agree.
            if source <= 0 or abs(source - acquired) > frequency:
                raise ValueError('WGC timestamp outside QPC domain')
            if frames and (frames[-1][0] > source or frames[-1][1] > acquired):
                raise ValueError('Timestamp regression')
            frames.append((source, acquired))
            dequeue_us.append((acquired - signal) * 1e6 / frequency)
            hold_us.append((released - acquired) * 1e6 / frequency)
    if not frames:
        raise ValueError('No acquisition samples')
    elapsed = (end - start) / frequency
    ages = [(a - s) * 1000 / frequency for s, a in frames]
    intervals = [(b[0] - a[0]) * 1000 / frequency for a, b in zip(frames, frames[1:])]
    # Model which frame an owner could use at each deadline. No interpolation
    # and no future sample. In the trial all textures were released immediately.
    cursor = slots = empty = repeats = longest = streak = 0
    previous = None
    selected_ages = []
    while (t := deadline(start + frequency, slots, frequency)) < end:
        slots += 1
        while cursor < len(frames) and max(frames[cursor]) <= t:
            cursor += 1
        if not cursor:
            empty += 1
            continue
        stamp = frames[cursor - 1][0]
        selected_ages.append((t - stamp) * 1000 / frequency)
        if stamp == previous:
            repeats += 1
            streak += 1
            longest = max(longest, streak)
        else:
            streak = 0
        previous = stamp

    def distribution(values):
        return {f'p{p}': percentile(values, p) for p in (50, 95, 99, 100)}

    return dict(session=meta, frames=len(frames), acquired_fps=len(frames)/elapsed,
                source_interval_ms=distribution(intervals), acquire_minus_stamp_ms=distribution(ages),
                stamps_ahead=sum(a < 0 for a in ages), max_lead_ms=max(0, -min(ages)),
                wake_to_acquire_us=distribution(dequeue_us), hold_us=distribution(hold_us),
                simulated_120=dict(warmup_seconds=1, slots=slots, empty=empty, repeats=repeats,
                                   longest_repeat_streak=longest, age_ms=distribution(selected_ages)))
