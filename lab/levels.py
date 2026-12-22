"""Opt-in P15 diagnostics. Only the synthetic counter's NV12 strips are read."""
import csv

from measure import decode_stripe
from selection import distribution


def studio_709(r, g, b):
    y = 0.2126*r + 0.7152*g + 0.0722*b
    return (round(16+219*y), round(128+112*(b-y)/(1-0.0722)), round(128+112*(r-y)/(1-0.2126)))


BARS = [studio_709(*color) for color in
        [(1,0,0), (0,1,0), (0,0,1), (.05,)*3, (.5,)*3, (.95,)*3]]


def analyse_stripes(folder, hz, frequency):
    with (folder / 'trace.csv').open() as stream:
        presents = {int(r['slot']): int(r['before_qpc']) for r in csv.DictReader(stream)
                    if int(r['hresult']) == 0}
    with (folder / 'selection.csv').open() as stream:
        picks = {int(r['slot']): int(r['selected_qpc']) for r in csv.DictReader(stream)
                 if int(r['sample']) >= 0}
    ages, ids, black, white = [], set(), [], []
    prior_slot = last_id = -1
    missing = set(picks)
    invalid = unknown = backwards = repeated = bad_colors = 0
    max_error = 0
    expected = [v for bar in BARS for v in bar]
    example = None
    with (folder / 'stripes.csv').open() as stream:
        for row in csv.DictReader(stream):
            slot = int(row['slot'])
            if slot <= prior_slot or slot not in picks:
                raise ValueError('Invalid readback order or slot')
            missing.remove(slot)
            prior_slot = slot
            stripe = bytes.fromhex(row['luma_hex'])
            bars = bytes.fromhex(row['bars_yuv_hex'])
            if len(bars) != len(expected):
                raise ValueError('Truncated color bars')
            key = decode_stripe(stripe, hz)
            black.append(stripe[19])
            white.append(stripe[18])
            error = max([abs(a-b) for a,b in zip(expected,bars)] +
                        [abs(stripe[19]-16), abs(stripe[18]-235)])
            if error > max_error or example is None:
                max_error = error
                example = list(bars)
            bad_colors += error > 2
            if key is None:
                invalid += 1
                continue
            if key not in presents or presents[key] > picks[slot]:
                unknown += 1
                continue
            backwards += key < last_id
            repeated += key == last_id
            ids.add(key)
            last_id = key
            ages.append((picks[slot]-presents[key])*1000/frequency)
    if not black:
        raise ValueError('No diagnostic pixels returned')
    return dict(readbacks=len(black), unread=len(missing), distinct=len(ids), invalid=invalid,
                unknown=unknown, backwards=backwards, repeated=repeated,
                black=[min(black),max(black)], white=[min(white),max(white)],
                max_code_error=max_error, outside_tolerance=bad_colors, example_yuv=example,
                source_present_to_pick_ms=distribution(ages))
