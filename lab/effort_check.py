"""What each advanced encoder option costs in a real replay. Uses a test window only."""
import json
import os
from pathlib import Path
import re
import subprocess as sp
import tempfile
import time

import cost_check
from cost_check import BIN, HIDDEN, ROOT, SESSION, born, measure
from extras_check import wait
from live_check import signal

CASES = {'Fastest': {}, 'Balanced': dict(EFFORT='3'), 'Best': dict(EFFORT='5'),
         'Best, adaptive': dict(EFFORT='5', ADAPTIVE='1'), 'Constant bitrate': dict(QUALITY='0')}


def main():
    cost_check.SPAN = 8
    out = Path(tempfile.mkdtemp(prefix='Effort-', dir=ROOT/'runs'))
    counter = sp.Popen([BIN/'counter.exe', '240', '110', out/'trace.csv', '--levels'], stdout=sp.PIPE, text=True,
                       creationflags=HIDDEN)
    try:
        hwnd = next(int(m[1]) for line in counter.stdout if (m := re.match(r'hwnd=(\d+)', line)))
        for name, options in CASES.items():
            session = ROOT/'runs'/f'window-{time.time_ns()}'
            session.mkdir()
            env = dict(os.environ, VESPER_CLIP_DIR=str(out), VESPER_PROFILE='120,40,60', VESPER_AUDIO='none',
                       VESPER_CLIP_KEY=str(0x779), VESPER_CLIP_IMAGE='0', VESPER_LIMIT='0', VESPER_START='replay')
            env |= {f'VESPER_{k}': v for k, v in options.items()}
            worker = sp.Popen([*SESSION, session.name, str(hwnd), str(counter.pid), str(born(counter.pid)),
                               '--owner', str(os.getpid())], env=env, cwd=ROOT, creationflags=HIDDEN)
            try:
                wait(lambda: (session/'events').exists() and 'armed' in (session/'events').read_text(), 20, 'capture')
                time.sleep(2)
                measure(name, worker.pid)
            finally:
                (session/'stop').touch()
                signal(session.name, 'stop')
                try:
                    worker.wait(20)
                except sp.TimeoutExpired:
                    worker.kill()
                    raise
            native = json.loads((session/'replay.json').read_text())['native']
            print('    ', {k: native[k] for k in ('slots', 'recovered_slots', 'repeated_frames')},
                  json.dumps(native['encoder'])[:600], flush=True)
    finally:
        counter.kill()
        counter.wait()


if __name__ == '__main__':
    main()
