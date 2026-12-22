"""Cross-check actual paced blits against all WGC arrivals, including dropped inputs."""
import csv
from itertools import groupby
from pathlib import Path

from timing import deadline, percentile


def distribution(values):
    return {f'p{p}': percentile(values, p) for p in (50, 95, 99, 100)}


def analyse_selection(folder: Path, meta):
    rate, origin, total = meta['frequency'], meta['origin'], meta['slots']
    if rate <= 0 or origin != meta['start'] + rate or total <= 0 or deadline(origin, total, rate) != meta['end']:
        raise ValueError('Bad selection clock')
    with (folder / 'wgc.csv').open() as stream:
        frames = [(int(r['system_100ns']), int(r['acquired_qpc'])) for r in csv.DictReader(stream)]
    if not frames or any(a[0] > b[0] or a[1] > b[1] for a, b in zip(frames, frames[1:])):
        raise ValueError('Missing or unordered WGC samples')
    cursor = blits = no_input = stale_choices = unused = 0
    previous_slot = previous_stamp = -1
    previous_return = 0
    reasons = ['late_wake'] * total
    jitter, ages, cpu, since_acquire = [], [], [], []
    with (folder / 'selection.csv').open() as stream:
        for row in csv.DictReader(stream):
            slot, due, selected, returned, sample = (int(row[k]) for k in
                ('slot', 'deadline_qpc', 'selected_qpc', 'returned_qpc', 'sample'))
            if not (previous_slot < slot < total and deadline(origin, slot, rate) == due and
                    due <= selected < deadline(origin, slot + 1, rate) and
                    previous_return <= selected <= returned and -1 <= sample < len(frames)):
                raise ValueError(f'Invalid selection at slot {slot}')
            previous_slot, previous_return = slot, returned
            jitter.append((selected - due) * 1000 / rate)
            # Use exact cross-products, so a fractional future tick stays ineligible.
            while (cursor < len(frames) and frames[cursor][1] <= due and
                   frames[cursor][0] * rate <= due * 10_000_000):
                cursor += 1
            if sample == -1:
                if cursor and frames[cursor-1][0] > previous_stamp:
                    reasons[slot] = 'eligible_but_unused'
                    unused += 1
                else:
                    reasons[slot] = 'no_fresh_input'
                    no_input += 1
                continue
            stamp, acquired = frames[sample]
            if sample >= cursor or stamp <= previous_stamp:
                raise ValueError(f'Future or reused input at slot {slot}')
            previous_stamp = stamp
            blits += 1
            stale = stamp != frames[cursor-1][0]
            stale_choices += stale
            reasons[slot] = ('late_return' if returned >= deadline(origin, slot+1, rate)
                             else 'older_input' if stale else '')
            ages.append((selected * 10_000_000 - stamp * rate) / (rate * 10_000))
            cpu.append((returned - selected) * 1e6 / rate)
            since_acquire.append((selected - acquired) * 1000 / rate)
    if blits != meta['converted']:
        raise ValueError('Trace and completed conversion count disagree')
    misses = sum(bool(reason) for reason in reasons)
    longest = max((len(list(g)) for missed, g in groupby(map(bool, reasons)) if missed), default=0)
    return dict(slots=total, blits=blits, missing_submissions=total-blits,
                late_wake=reasons.count('late_wake'), late_return=reasons.count('late_return'),
                no_fresh_input=no_input, eligible_but_unused=unused, stale_choices=stale_choices,
                missed_or_stale=misses, longest_miss=longest,
                cadence_within_budget=misses * 1000 < total and longest <= 1,
                selection_age_ms=distribution(ages), wake_lateness_ms=distribution(jitter),
                arrival_to_pick_ms=distribution(since_acquire), submit_cpu_us=distribution(cpu),
                exceptions=[(i, reason) for i, reason in enumerate(reasons) if reason])
