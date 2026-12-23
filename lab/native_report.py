"""Recheck native runs from raw local evidence, including runs before the auditor landed."""
import argparse
import csv
import json
from pathlib import Path
import sys

from encoded import check_output
from measure import measure
from selection import analyse_selection


def compare(folder, ff):
    previous = json.loads((folder / 'summary.json').read_text())
    args = previous['options']
    meta = json.loads((folder / 'session.json').read_text())
    enc = meta['encoder']
    seconds = args['seconds']
    if (args['nvenc'] != f"p{enc['preset']}" or args['slots'] != enc['pool']
            or meta['slots'] != seconds * 120 or meta['applied_100ns'] != args['interval']):
        raise ValueError(f'{folder}: different hardware settings than requested')
    source = measure(folder, seconds + 5, args['hz'], seconds, write_repeats=False)
    selection = analyse_selection(folder, meta)
    result = check_output(folder, ff, meta, args['hz'])
    if not (source['frames'] == enc['packets'] and selection['blits'] == source['frames']):
        raise ValueError('Output count mismatch')
    motion_ok = (source['distinct'] == source['frames'] and not any(
        source[k] for k in ('invalid', 'absent', 'regressions', 'repeated_neighbors')))
    valid = motion_ok and result['max_code_error'] <= 2 and result['expected_format']
    gpu = result.get('transform_gpu_us', {})
    return dict(run=folder.name, seconds=seconds, preset=args['nvenc'], pool=enc['pool'],
                transform=args.get('transform') or 'video', source_skips=source['skipped'] + source['failed'],
                distinct=source['distinct'], missed=selection['missed_or_stale'], longest=selection['longest_miss'],
                cadence_ok=selection['cadence_within_budget'], decoded_ok=valid, idrs=result['idrs'],
                interval_100ns=meta['applied_100ns'],
                age_goal_met=(selection['selection_age_ms']['p99'] is not None
                              and selection['selection_age_ms']['p99'] < 1000/120),
                resets=result['resets'], peak_slots=enc['peak'], starved=enc['starved'], busy=enc['busy'],
                map_max_ms=result['map_ms']['p100'], color_error=result['max_code_error'],
                gpu_median_us=gpu.get('p50'), selection_p99_ms=selection['selection_age_ms']['p99'],
                select_to_ready_p99_ms=result['selection_to_ready_ms']['p99'],
                present_to_ready_p99_ms=result['present_to_ready_ms']['p99'])


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('runs', nargs='+', type=Path, help='completed native probe directories')
    config = parser.parse_args()
    ff = Path(__file__).resolve().parents[1] / '.tools' / 'ffmpeg.exe'
    writer = None
    for run in config.runs:
        record = compare(run, ff)
        if writer is None:
            writer = csv.DictWriter(sys.stdout, list(record), lineterminator='\n')
            writer.writeheader()
        writer.writerow(record)
