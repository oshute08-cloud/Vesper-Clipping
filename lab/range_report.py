"""Analyse two adjacent 120 s off windows. Never infer recorder cost from this trace."""
import argparse
from collections import Counter
import csv
from itertools import groupby
import json
import math
from pathlib import Path
from statistics import fmean

from timing import percentile


def window(rows):
    # The first interval can start outside the selected window.
    periods = [r[1] for r in rows[1:]]
    if len(periods) < 100 or not all(math.isfinite(p) and p > 0 for p in periods):
        raise ValueError('Missing or invalid presentation intervals')
    duration = math.fsum(periods) / 1000
    if not 119 <= duration <= 121 or abs(duration - (rows[-1][0] - rows[0][0])) > 0.1:
        raise ValueError('Incomplete or inconsistent 120 second window')
    late = [p > 1000/120 for p in periods]
    longest = max((len(list(group)) for flag, group in groupby(late) if flag), default=0)
    return dict(intervals=len(periods), seconds=duration, avg_fps=1000/fmean(periods),
                low1_fps=1000/fmean(sorted(periods)[-math.ceil(len(periods)/100):]),
                p95_ms=percentile(periods, 95), p99_ms=percentile(periods, 99),
                p999_ms=percentile(periods, 99.9), max_ms=max(periods),
                over_8_33_ms=sum(late), longest_late=longest,
                modes=dict(Counter(r[2] for r in rows)),
                dropped_flags=dict(Counter(r[3] for r in rows)))


def analyse(path, pid, chain=None):
    rows = []
    chains = Counter()
    with path.open(encoding='utf-8-sig', newline='') as f:
        for raw in csv.DictReader(f):
            row = {k.strip().lower(): v.strip() for k, v in raw.items()}
            if row['processid'] != str(pid):
                raise ValueError('Unexpected process ID')
            key = row['swapchainaddress'].lower()
            chains[key] += 1
            if chain and key != chain.lower():
                continue
            t = float(row['timeinseconds'])
            if not key or not math.isfinite(t) or (rows and t < rows[-1][0]):
                raise ValueError('Missing swap chain or time regression')
            rows.append((t, float(row['msbetweenpresents']), row.get('presentmode', '?'),
                         row.get('dropped', '?')))
    if len(chains) > 1 and not chain:
        raise ValueError(f'Select one swap chain explicitly with --chain: {dict(chains)}')
    if not rows or rows[-1][0] - rows[0][0] < 242:
        raise ValueError('Insufficient trace coverage')
    # Predefined boundaries. No outlier rejection or searching for favourable segments.
    first = rows[0][0] + 2
    a, b = [window([r for r in rows if start <= r[0] < start + 120])
            for start in (first, first + 120)]
    stable = len(a['modes'].keys() | b['modes'].keys()) == 1 and '?' not in a['modes']
    return dict(pid=pid, chains=dict(chains), selected=chain or next(iter(chains)),
                first_start_s=first, stable_present_mode=stable, off_a=a, off_b=b,
                change_pct={k: 100*(b[k]/a[k]-1) for k in ('avg_fps', 'low1_fps')},
                p99_change_ms=b['p99_ms']-a['p99_ms'],
                scope='Stationary off/off drift only. No independent pairs or replay overhead.')


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('folder', type=Path)
    p.add_argument('--chain')
    args = p.parse_args()
    session = json.loads((args.folder/'session.json').read_text(encoding='utf-8-sig'))
    if session['exitCode'] != 0 or session['exited'] or any(
            session[k]['demoRunning'] for k in ('before', 'after')):
        p.error('Incomplete control or Vesper was running')
    print(json.dumps(analyse(args.folder/'timing.csv', session['gameId'], args.chain),
                     indent=2, allow_nan=False))
