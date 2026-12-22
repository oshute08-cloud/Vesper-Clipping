"""Compare the silent WASAPI render position and its QPC timestamp during WGC."""
import csv
from selection import distribution


def analyse_clock(path, clock, capture):
    qpc = clock['qpc_hz']
    rate = clock['position_hz']
    start, end = capture['start'], capture['end']
    if qpc != capture['frequency'] or min(qpc, rate) <= 0 or end <= start:
        raise ValueError('Clock domains disagree')
    rows, residuals, durations = [], [], []
    low_accuracy = empty_buffer = repeats = 0
    with path.open() as trace:
        for row in csv.DictReader(trace):
            before, after, pos, stamp, status, padding = (int(row[key]) for key in
                ('before_qpc', 'after_qpc', 'position', 'stamp_100ns', 'status', 'padding'))
            if not start <= before < end:
                continue
            if before > after or not 0 <= padding <= clock['buffer_frames']:
                raise ValueError('Invalid render sample')
            empty_buffer += padding == 0
            if status != 0:
                low_accuracy += 1
                continue
            # Subtract integer cross-products before converting to milliseconds.
            residual = (after * 10_000_000 - stamp * qpc) / (qpc * 10_000)
            if abs(residual) > 1000 or stamp <= 0:
                raise ValueError('Audio timestamp outside QPC domain')
            if rows:
                if before < rows[-1][0] or stamp < rows[-1][1] or pos < rows[-1][2]:
                    raise ValueError('Render clock regression')
                repeats += pos == rows[-1][2]
            rows.append((after, stamp, pos))
            residuals.append(residual)
            durations.append((after - before) * 1e6 / qpc)
    if (len(rows) < 3 or rows[-1][1] <= rows[0][1] or rows[-1][2] <= rows[0][2]
            or rows[-1][0] - rows[0][0] < (end - start) * 0.9):
        raise ValueError('Insufficient render clock coverage')

    # Fit change in device time minus change in QPC time to elapsed QPC.
    _, epoch, first = rows[0]
    times = [(stamp - epoch) / 10_000_000 for _, stamp, _ in rows]
    offsets = [(pos - first) / rate - t for (_, _, pos), t in zip(rows, times)]
    mean = sum(times) / len(times)
    drift = sum((x - mean) * y for x, y in zip(times, offsets)) / sum((x - mean)**2 for x in times)
    steps = [abs(b - a) * 1000 for a, b in zip(offsets, offsets[1:])]
    return dict(samples=len(rows), low_accuracy=low_accuracy, empty_buffer=empty_buffer,
                repeats=repeats, elapsed_s=times[-1], drift_ppm=drift * 1e6,
                end_offset_ms=offsets[-1] * 1000, largest_step_ms=max(steps),
                call_us=distribution(durations), return_minus_stamp_ms=distribution(residuals),
                min_residual_ms=min(residuals), clock=clock)
