"""Audit an extended desktop run and strictly decode its saved replays."""
import argparse
import json
from pathlib import Path
import subprocess as sp

from replay import FF, HIDDEN, validate


def check(report, library, minimum):
    native = report['native']
    encoder = native['encoder']
    fps = report['fps']
    frames = native['slots']
    if (frames < minimum*fps or frames != native['converted'] or frames != encoder['packets']
            or encoder['starved'] or report['failed'] or report['saved'] < 2
            or len(report['clips']) != report['saved'] or report['allocated'] > 504000000):
        raise ValueError('Incomplete recording, save failure, starvation or replay budget exceeded')
    print(f"{frames} frames at {fps} fps, {frames/fps:.2f}s, {native['repeated_frames']} repeats, "
          f"{native['recovered_slots']} recovered slots, {report['allocated']} allocated bytes")
    for clip in report['clips']:
        name = clip['file']
        if Path(name).name != name or not name.endswith('.mp4'):
            raise ValueError('Invalid clip name')
        path = library/name
        count = clip['last']-clip['first']+1
        if count != clip['packets'] or not report['history']*fps <= count < (report['history']+1)*fps:
            raise ValueError('Expected a full, aligned replay')
        validate(path, count, fps)
        sp.run([FF, '-v', 'error', '-xerror', '-nostdin', '-i', path,
                '-map', '0:v:0', '-map', '0:a?', '-f', 'null', '-'],
               timeout=180, check=True, creationflags=HIDDEN)
        print(name, count, clip['timing_ms']['dispatch_to_ready'], clip.get('audio', {}))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('report', type=Path)
    parser.add_argument('library', type=Path)
    parser.add_argument('--minimum',type=int,default=300)
    args = parser.parse_args()
    check(json.loads(args.report.read_text()),args.library,args.minimum)
