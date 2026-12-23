"""Compare steady stretches of synthetic presentation timing with desktop telemetry."""
import csv
import itertools
import json
import math
from pathlib import Path
import statistics
import sys


def summarize(folder):
    with (folder/'samples.csv').open(encoding='utf-8-sig') as f:
        samples = list(csv.DictReader(f))
    with (folder/'trace.csv').open() as f:
        trace = list(csv.DictReader(f))
    freq = int(trace[0]['frequency'])
    hz = int(trace[0]['hz'])
    for (worker, preview), group in itertools.groupby(samples, lambda r:(r['worker'],r['preview'])):
        # Discard transitions including encoder startup.
        rows = list(group)[4:-2]
        if len(rows) < 6:
            continue
        start, end = (int(r['qpc']) for r in (rows[0],rows[-1]))
        if not int(trace[0]['deadline_qpc']) <= start < end <= int(trace[-1]['after_qpc']):
            raise ValueError('Trace and telemetry do not overlap')
        frames = [r for r in trace if start <= int(r['deadline_qpc']) < end]
        times = [int(r['after_qpc']) for r in frames if int(r['hresult']) == 0]
        intervals = sorted((b-a)*1000/freq for a,b in zip(times,times[1:]))
        if not intervals or intervals[0] < 0:
            raise ValueError('Unexpected source timing')
        def mean(key):
            return round(statistics.mean(float(r[key]) for r in rows),2)
        elapsed = (end-start)/freq
        yield dict(worker=int(worker),preview=preview=='True',seconds=round(elapsed,2),
                   target_hz=hz,successful=len(times),fps=round(len(intervals)*freq/(times[-1]-times[0]),2),
                   p99_ms=round(intervals[math.ceil(.99*len(intervals))-1],3),
                   gpu=mean('gpu'),encoder=mean('encoder'),working_mb=mean('working_mb'),
                   cpu_core_pct=round(100*(float(rows[-1]['cpu_seconds'])-float(rows[0]['cpu_seconds']))/elapsed,2))


if __name__ == '__main__':
    print(json.dumps(list(summarize(Path(sys.argv[1]))),indent=2))
