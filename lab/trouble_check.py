"""A full disk while clips are saved, and a crash in the middle of a recording.

Records a test window without sound, which covers the desktop for about 40
seconds. The disk is not really filled.
"""
import json
import os
from pathlib import Path
import re
import subprocess as sp
import sys
import tempfile
import time

from cost_check import family
from extras_check import wait
from focus_check import BIN, HIDDEN, SESSION, born
from live_check import signal
from replay import FF, PROBE, ROOT


class Session:
    def __init__(self, out, start, **env):
        self.name = f'window-{time.time_ns()}'
        self.folder, self.out = ROOT/'runs'/self.name, out
        self.folder.mkdir()
        self.counter = sp.Popen([BIN/'counter.exe', '120', '60', out/f'{self.name}.csv', '--levels'], stdout=sp.PIPE, text=True,
                                creationflags=HIDDEN)
        hwnd = next(int(m[1]) for line in self.counter.stdout if (m := re.match(r'hwnd=(\d+)', line)))
        full = dict(os.environ, VESPER_CLIP_DIR=str(out), VESPER_PROFILE='60,25,15', VESPER_AUDIO='none', VESPER_CLIP_KEY=str(0x779),
                    VESPER_CLIP_IMAGE='0', VESPER_LIMIT='0', VESPER_START=start) | env
        self.worker = sp.Popen([*SESSION, self.name, str(hwnd), str(self.counter.pid), str(born(self.counter.pid)), '--owner',
                                str(os.getpid())], env=full, cwd=ROOT, creationflags=HIDDEN)
        self.wait('armed', 20)

    def events(self):
        try:
            return (self.folder/'events').read_text().split('\n')
        except OSError:
            return []

    def wait(self, what, limit=15):
        return wait(lambda: any(e.startswith(what) for e in self.events()), limit, what)

    def end(self):
        (self.folder/'stop').touch()
        try:
            signal(self.name, 'stop')
            self.worker.wait(20)
        except Exception:
            pass
        for child in self.worker, self.counter:
            if child.poll() is None:
                for pid in family(child.pid):
                    sp.run(['taskkill', '/F', '/PID', str(pid)], capture_output=True)


def good(path):
    """Every picture decodes, and none is missing."""
    p = sp.run([FF, '-v', 'error', '-xerror', '-i', path, '-f', 'null', '-'], capture_output=True, text=True, creationflags=HIDDEN)
    count = int(sp.check_output([PROBE, '-v', 'error', '-count_packets', '-select_streams', 'v', '-show_entries', 'stream=nb_read_packets',
                                 '-of', 'csv=p=0', path], text=True, creationflags=HIDDEN))
    assert p.returncode == 0 and not p.stderr, p.stderr[-300:]
    return count


def full_disk(out):
    told = out/'free'
    told.write_text(str(500 << 30))
    s = Session(out, 'replay', VESPER_FREE_FILE=str(told))
    try:
        time.sleep(6)
        told.write_text('1000000')
        signal(s.name, 'save')
        s.wait('low-space')
        assert not list(out.glob('*.mp4')) and not list(out.glob('.*.partial')), 'something was left behind'
        assert s.worker.poll() is None
        told.write_text(str(500 << 30))
        time.sleep(1)
        signal(s.name, 'save')
        clip = wait(lambda: list(out.glob('Vesper-*.mp4')), 20, 'clip')[0]
        s.wait('ready')
        frames = good(clip)
        print(f'full disk: refused, then {frames} pictures saved once there was room')
        # The seconds from before the disk was full are still in it.
        assert frames > 6*60
        clip.unlink()
    finally:
        s.end()


def crash(out):
    s = Session(out, 'record')
    try:
        time.sleep(24)
        whole = sorted(out.glob('Recording-*.mp4'))
        # Everything at once, like a power cut or a blue screen.
        for pid in family(s.worker.pid):
            sp.run(['taskkill', '/F', '/PID', str(pid)], capture_output=True)
        s.worker.wait(10)
        time.sleep(1)
        assert len(whole) >= 2, whole
        for part in whole:
            good(part)
        left = list(out.glob('.*.partial'))
        done = sp.run([BIN/'Vesper.exe', '--work', 'recover', str(out)], capture_output=True, text=True, creationflags=HIDDEN)
        now = sorted(out.glob('Recording-*.mp4'))
        total = sum(good(p) for p in now)
        print(f'crash after 24 s: {len(whole)} finished parts, {len(left)} unfinished, {len(now)} after recovery, {total/60:.1f} s of video')
        assert done.returncode == 0 and total >= 60*(24-11)
    finally:
        s.end()


def main():
    with tempfile.TemporaryDirectory(prefix='Trouble-', dir=ROOT/'runs', ignore_cleanup_errors=True) as temp:
        for name, act in ('full', full_disk), ('crash', crash):
            if not sys.argv[1:] or name in sys.argv[1:]:
                folder = Path(temp)/name
                folder.mkdir()
                act(folder)
    print('PASSED')


if __name__ == '__main__':
    main()
