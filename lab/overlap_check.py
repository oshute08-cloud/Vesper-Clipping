"""Back-to-back clips without overlap, and the replay kept when a recording starts. Uses a test window only."""
import os
from pathlib import Path
import re
import subprocess as sp
import tempfile
import time

from cost_check import BIN, HIDDEN, ROOT, SESSION, born
from extras_check import wait
from live_check import signal


def seconds(path):
    return float(sp.check_output([ROOT/'.tools/ffprobe.exe', '-v', 'error', '-show_entries', 'format=duration',
                                  '-of', 'csv=p=0', path], text=True))


def main():
    out = Path(tempfile.mkdtemp(prefix='Overlap-', dir=ROOT/'runs'))
    session = ROOT/'runs'/f'window-{time.time_ns()}'
    session.mkdir()
    counter = sp.Popen([BIN/'counter.exe', '240', '60', out/'trace.csv', '--levels'], stdout=sp.PIPE, text=True,
                       creationflags=HIDDEN)
    worker = None
    text = lambda: (session/'events').read_text() if (session/'events').exists() else ''
    clips = lambda: sorted(out.glob('Vesper-*.mp4'), key=lambda p: int(p.stem.split('-')[-1]))
    try:
        hwnd = next(int(m[1]) for line in counter.stdout if (m := re.match(r'hwnd=(\d+)', line)))
        env = dict(os.environ, VESPER_CLIP_DIR=str(out), VESPER_PROFILE='60,25,30', VESPER_AUDIO='none',
                   VESPER_CLIP_KEY=str(0x779), VESPER_CLIP_IMAGE='0', VESPER_LIMIT='0', VESPER_START='replay',
                   VESPER_NOTICE='1', VESPER_NO_OVERLAP='1', VESPER_LEAD='1')
        worker = sp.Popen([*SESSION, session.name, str(hwnd), str(counter.pid), str(born(counter.pid)),
                           '--owner', str(os.getpid())], env=env, cwd=ROOT, creationflags=HIDDEN)
        wait(lambda: 'armed' in text(), 20, 'capture')
        for count, delay in ((1, 12), (2, 9), (3, 1)):
            time.sleep(delay)
            signal(session.name, 'save')
            wait(lambda: len(clips()) == count, 10, 'clip')
        time.sleep(7)
        signal(session.name, 'record')
        wait(lambda: len(clips()) == 4, 10, 'clip before the recording')
        time.sleep(4)
        found = [seconds(p) for p in clips()]
        print('Clips', found)
        assert 11 < found[0] < 15 and 8 < found[1] < 12 and 5 <= found[2] < 6.1 and 6 < found[3] < 10, found
    finally:
        if worker:
            (session/'stop').touch()
            signal(session.name, 'stop')
            try:
                worker.wait(20)
            except sp.TimeoutExpired:
                worker.kill()
        counter.kill()
        counter.wait()
    print('Recording', [round(seconds(p), 2) for p in out.glob('Recording-*.mp4')])
    print('PASSED', out)


if __name__ == '__main__':
    main()
