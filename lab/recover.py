"""Revalidate interrupted, completed Vesper saves in one selected directory."""
import json
import os
from pathlib import Path
import re
import stat
import subprocess as sp
import sys
import time

from replay import validate_clip, PROBE, HIDDEN
from sound import ROUTES

PARTIAL = re.compile(r'\.((?:Vesper|Recording-[0-9]{1,39})-[0-9]{1,39}-([0-9]{1,10}))-v1-([0-9]{1,5})-'
                     r'(30|60|120|144|240)-([0-9]|1[0-5])-[0-9a-f]{32}\.partial')


def publish(path, match):
    stem, mark, frames, fps, mask = match.groups()
    frames, fps, mask, mark = map(int, (frames, fps, mask, mark))
    if stem.startswith('Recording-'):
        first = int(stem.split('-')[2])
        valid = first % fps == 0 and frames == mark-first+1 and 0 < frames <= 10*fps
    else:
        valid = any(frames == mark+1-max(0, mark+1-history*fps)//fps*fps
                    for history in (15, 30, 60, 120))
    if not valid or mark >= 2**31:
        raise ValueError('Unknown replay duration')
    before = path.lstat()
    if (not stat.S_ISREG(before.st_mode) or before.st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT
            or not 0 < before.st_size <= 510_000_000 or before.st_nlink != 1
            or time.time()-before.st_mtime < 60):
        raise ValueError('File is new or not a regular clip')
    target = path.with_name(stem+'.mp4')
    if target.exists():
        raise FileExistsError(target)
    names = [n for i, n in enumerate(ROUTES) if mask & (1 << i)]
    if len(names)>1:
        names.insert(0, 'Mix')
    streams = json.loads(sp.check_output([
        PROBE, '-v', 'error', '-protocol_whitelist', 'file', '-f', 'mov',
        '-show_entries', 'stream=codec_type', '-of', 'json', path],
        timeout=10, creationflags=HIDDEN))['streams']
    if [s['codec_type'] for s in streams] != ['video']+['audio']*len(names):
        raise ValueError('Unexpected streams')
    validate_clip(path, frames, fps, names)
    after = path.lstat()
    if (not os.path.samestat(before, after) or before.st_size != after.st_size
            or before.st_mtime_ns != after.st_mtime_ns):
        raise ValueError('File changed while validating')
    # On Windows rename never replaces a file that appeared during validation.
    path.rename(target)


def recover(folder):
    if os.name != 'nt' or not folder.is_absolute():
        raise ValueError('Expected an absolute Windows Library folder')
    restored = skipped = 0
    for path in folder.iterdir():
        match = PARTIAL.fullmatch(path.name)
        if not match:
            continue
        try:
            publish(path, match)
            restored += 1
        except (OSError, ValueError, KeyError, TypeError, IndexError, ArithmeticError, sp.SubprocessError):
            skipped += 1
    print(restored, skipped)


if __name__ == '__main__':
    recover(Path(sys.argv[1]))
