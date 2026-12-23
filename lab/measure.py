"""Cross-check the exported ID stripe against successful source presents."""
import csv
import math
from fractions import Fraction


def packet_grid(probe, seconds, fps=120):
    """Check the MP4 itself before any timestamp normalization in stripe decoding."""
    stream, = probe['streams']
    base = Fraction(stream['time_base'])
    packets = probe['packets']
    if not packets or base <= 0:
        raise ValueError('No usable packet timing')
    errors = sum(
        int(packet['pts']) * base != Fraction(i, fps)
        or int(packet['dts']) != int(packet['pts'])
        or int(packet['duration']) * base != Fraction(1, fps)
        for i, packet in enumerate(packets)
    )
    return dict(stream=stream, packets=len(packets), grid_errors=errors,
                expected_packet_count=len(packets) == seconds * fps)


def decode_stripe(raw, hz):
    if len(raw) != 20:
        raise ValueError('Incomplete stripe')
    bits = [v >= 128 for v in raw]
    slot = sum(1 << j for j, on in enumerate(bits[:16]) if on)
    if sum(bits[:17]) % 2 or bits[17] != (slot % hz == 0) or bits[18:] != [True, False]:
        return None
    return slot


def measure(folder, seconds, hz, capture_seconds, *, write_repeats=True):
    with (folder / 'trace.csv').open() as f:
        rows = list(csv.DictReader(f))
    if not rows:
        raise ValueError('Missing trace')
    origin = int(rows[0]['deadline_qpc']) - int(rows[0]['slot']) * int(rows[0]['frequency']) // hz
    tick = int(rows[0]['frequency'])
    successes = {}
    last_slot = last_after = -1
    for row in rows:
        slot, deadline, before, after, result, frequency, rate = (int(v) for v in row.values())
        if not (last_slot < slot < seconds * hz and tick == frequency > 0 and rate == hz
                and deadline == origin + slot * tick // hz and last_after <= before <= after):
            raise ValueError(f'Invalid trace at {slot}')
        last_after, last_slot = after, slot
        if result == 0:
            successes[slot] = after
    ordered = sorted(successes)
    intervals = sorted((successes[b]-successes[a])*1000/tick for a,b in zip(ordered, ordered[1:]))
    bounds = [-1, *ordered, seconds * hz]
    stats = dict(expected_slots=seconds*hz, successful=len(successes), failed=len(rows)-len(successes),
                 skipped=seconds*hz-len(rows), longest_miss=max(b-a-1 for a,b in zip(bounds,bounds[1:])),
                 return_interval_ms={p:intervals[math.ceil(len(intervals)*p/100)-1] if intervals else None
                                     for p in (50,95,99)})
    if not capture_seconds:
        return stats
    raw = (folder / 'ids.bin').read_bytes()
    if not raw or len(raw) % 20:
        raise ValueError('Incomplete decode')
    valid = set()
    repeats = unknown = backwards = invalid = gaps = 0
    previous = None
    streak = longest = 0
    repeat_positions = []
    for i in range(0,len(raw),20):
        slot = decode_stripe(raw[i:i+20], hz)
        if slot is None:
            invalid += 1
            previous = None
            streak = 0
            continue
        unknown += slot not in successes
        valid.add(slot)
        if previous is not None:
            if slot == previous:
                repeat_positions.append(i // 20)
                streak += 1
                longest = max(streak, longest)
            else:
                streak = 0
            repeats += slot == previous
            backwards += slot < previous
            gaps += max(0,slot-previous-1)
        previous = slot
    stats.update(target_frames=capture_seconds*120, frames=len(raw)//20, distinct=len(valid),
                 repeated_neighbors=repeats, invalid=invalid, absent=unknown, regressions=backwards,
                 skipped_source_ids=gaps, longest_repeat_streak=longest)
    if write_repeats:
        (folder / 'repeat_slots.csv').write_text('output_slot\n' + ''.join(f'{i}\n' for i in repeat_positions))
    return stats
