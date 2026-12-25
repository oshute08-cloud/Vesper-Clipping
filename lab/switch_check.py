"""Switch tabs in the real app and check that hidden pages release their memory.

Runs the release build with your Library. A window is minimised and restored
five times without taking focus. Clips are opened read-only and play silently.
"""
import argparse
import csv
import os
from pathlib import Path
import statistics
import subprocess as sp
import sys
import tempfile

ROOT = Path(__file__).resolve().parent.parent


def judge(rows):
    """Return the problems found in one report."""
    problems = []
    by = lambda phase: [r for r in rows if r['phase'] == phase]
    # Live shows neither thumbnails nor clips, so it is the steady state.
    live = by('live')
    if any(int(r['thumbnails']) for r in live+by('studio')):
        problems.append('Thumbnails stayed loaded outside Home and Library')
    if any(int(r['clip']) for r in live):
        problems.append('A clip stayed open on Live')
    for phase, page in ('clip', 'Library'), ('studio', 'Studio'):
        if not by(phase) or not all(int(r['clip']) for r in by(phase)):
            problems.append(f'A clip did not open in {page}')
    # Drivers and Windows fill their caches first, so compare settled rounds.
    third = max(1, len(live)//3)
    middle, last = live[third:2*third], live[-third:]
    if len(live) < 9:
        problems.append('Too few rounds to judge memory')
    else:
        for key, limit in ('private_mib', 12), ('texture_mib', 1), ('handles', 12):
            a, b = (statistics.median(float(r[key]) for r in part) for part in (middle, last))
            print(f'{key}: middle {a:.1f}, last {b:.1f}')
            if b-a > limit:
                problems.append(f'{key} grew by {b-a:.1f}')
    for asleep in by('minimised'):
        if int(asleep['clip']) or int(asleep['thumbnails']) or int(asleep['draws']):
            problems.append('Minimised window kept a clip, thumbnails or drawing')
    restored = by('restored')
    if len(restored) != 5 or any(not int(r['clip']) or int(r['frame']) < 1 for r in restored):
        problems.append('The clip did not return paused after minimising')
    return problems


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--clip', type=Path)
    parser.add_argument('--switches', type=int, default=400)
    args = parser.parse_args()
    clip = args.clip or max((Path.home()/'Videos/Vesper').glob('*.mp4'), key=lambda p: p.stat().st_mtime)
    runs = ROOT/'runs'
    runs.mkdir(exist_ok=True)
    out = Path(tempfile.mkdtemp(prefix='Switch-', dir=runs))
    env = dict(os.environ, VESPER_REVIEW_DIR=str(out), VESPER_REVIEW_CLIP=str(clip.resolve()),
               VESPER_REVIEW_CYCLE=str(args.switches))
    hidden = sp.STARTUPINFO(dwFlags=sp.STARTF_USESHOWWINDOW, wShowWindow=0)
    done = sp.run([Path(os.environ.get('VESPER_BIN', ROOT/'target/release'))/'Vesper.exe'], env=env, startupinfo=hidden, stdout=sp.DEVNULL,
                  stderr=sp.PIPE, timeout=60+2*args.switches)
    if done.returncode:
        print(done.stderr.decode(errors='replace')[-4000:])
        raise SystemExit(f'Vesper exited with {done.returncode}')
    with open(out/'switches.csv', newline='') as f:
        rows = list(csv.DictReader(f))
    for phase in dict.fromkeys(r['phase'] for r in rows):
        part = [r for r in rows if r['phase'] == phase]
        middle = lambda key: statistics.median(float(r[key]) for r in part)
        print(f"{phase:10} n={len(part):2} private {middle('private_mib'):6.1f} MiB, "
              f"textures {middle('texture_mib'):5.1f} MiB, thumbnails {middle('thumbnails'):.0f}, "
              f"draws {middle('draws'):.0f}")
    problems = judge(rows)
    print(out/'switches.csv')
    if problems:
        raise SystemExit('FAILED: '+'; '.join(problems))
    print('PASSED')


if __name__ == '__main__':
    sys.exit(main())
