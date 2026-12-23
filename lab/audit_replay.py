"""Offline only. Verify every saved synthetic frame and overlapping encoded packet."""
import argparse
import csv
import hashlib
import json
from pathlib import Path
import subprocess as sp

from measure import decode_stripe
from replay import FF, PROBE, HIDDEN


def audit(folder):
    report = json.loads((folder / 'replay.json').read_text())
    with (folder / 'trace.csv').open() as f:
        presented = {int(row['slot']) for row in csv.DictReader(f) if int(row['hresult']) == 0}
    known = {}
    results = []
    for clip in report['clips']:
        path = folder / clip['file']
        raw = sp.check_output([FF, '-nostdin', '-xerror', '-v', 'error', '-i', path, '-vf',
                               'crop=1920:64:0:508,scale=20:1:flags=neighbor,format=gray,settb=1/120,setpts=N',
                               '-enc_time_base', 'filter', '-fps_mode', 'passthrough', '-f', 'rawvideo', '-'],
                              timeout=90, creationflags=HIDDEN)
        packets = json.loads(sp.check_output([PROBE, '-v', 'error', '-show_entries', 'packet=pos,size',
                                              '-of', 'json', path], timeout=20, creationflags=HIDDEN))['packets']
        if len(raw) != clip['packets']*20 or len(packets) != clip['packets']:
            raise ValueError('Unexpected frame count')
        ids = []
        overlap = 0
        with path.open('rb') as media:
            for i, packet in enumerate(packets):
                source = decode_stripe(raw[i*20:i*20+20], 240)
                if source not in presented or (ids and source < ids[-1]):
                    raise ValueError(f'Invalid decoded counter at frame {i}')
                ids.append(source)
                media.seek(int(packet['pos']))
                digest = hashlib.sha256(media.read(int(packet['size']))).digest()
                slot = clip['first']+i
                if slot in known:
                    overlap += 1
                    if known[slot] != (source, digest):
                        raise ValueError(f'Changed overlapping packet at slot {slot}')
                known[slot] = (source, digest)
        results.append(dict(file=path.name, decoded=len(ids), distinct=len(set(ids)),
                            first_id=ids[0], last_id=ids[-1], matching_overlap=overlap))
    return results


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('folder', type=Path)
    args = parser.parse_args()
    evidence = json.dumps(audit(args.folder), indent=2)
    (args.folder / 'audit.json').write_text(evidence)
    print(evidence)
