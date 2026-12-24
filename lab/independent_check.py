"""Run real recorder sessions on synthetic windows with replay switched off.

Registers temporary Ctrl+Alt shortcuts. Captures only its own counter windows and
writes clips to a temporary folder. Takes a little over a minute.
"""
import ctypes as ct
from concurrent.futures import ThreadPoolExecutor
import os
from pathlib import Path
import re
import subprocess as sp
import sys
import tempfile
import time

from replay import BIN, HIDDEN, ROOT

FPS = 60
kernel, user = ct.WinDLL('kernel32', use_last_error=True), ct.WinDLL('user32')
kernel.OpenEventW.restype = kernel.OpenProcess.restype = ct.c_void_p


def created(pid):
    handle = ct.c_void_p(kernel.OpenProcess(0x1000, False, pid))
    times = [ct.c_ulonglong() for _ in range(4)]
    if not kernel.GetProcessTimes(handle, *map(ct.byref, times)):
        raise OSError(ct.get_last_error(), 'No process time')
    kernel.CloseHandle(handle)
    return times[0].value


class Session:
    def __init__(self, work, key, **env):
        self.clips = Path(work) / key
        self.clips.mkdir()
        self.name = f'window-{time.time_ns()}{ord(key)}'
        self.folder = ROOT / 'runs' / self.name
        self.folder.mkdir()
        self.counter = sp.Popen([BIN/'counter.exe', '120', '100', self.clips/'trace.csv', '--levels'],
                                stdout=sp.PIPE, text=True, creationflags=HIDDEN)
        self.hwnd = next(int(m[1]) for m in map(lambda l: re.match(r'hwnd=(\d+)', l), self.counter.stdout) if m)
        time.sleep(1)
        settings = dict(os.environ, VESPER_PROFILE=f'{FPS},25,15', VESPER_AUDIO='Video only',
                        VESPER_CLIP_DIR=str(self.clips), VESPER_CLIP_KEY=str(3 << 8 | ord(key)), **env)
        self.worker = sp.Popen([sys.executable, '-B', ROOT/'lab/selected.py', self.name, str(self.hwnd),
                                str(self.counter.pid), str(created(self.counter.pid)), '--owner', str(os.getpid())],
                               env=settings, creationflags=HIDDEN, stderr=sp.PIPE, text=True)

    def lines(self):
        try:
            return (self.folder/'events').read_text().splitlines()
        except OSError:
            return []

    def until(self, event, limit=20):
        deadline = time.monotonic()+limit
        while time.monotonic() < deadline:
            if event in self.lines():
                return
            time.sleep(.03)
        raise RuntimeError(f'No {event}: {self.lines()}')

    def signal(self, action, on=True):
        handle = ct.c_void_p(kernel.OpenEventW(2, False, f'Local\\Vesper-{self.name}-{action}'))
        if not handle.value or not (kernel.SetEvent if on else kernel.ResetEvent)(handle):
            raise RuntimeError(f'Cannot signal {action}')
        kernel.CloseHandle(handle)

    def finish(self, limit=20):
        """The worker must end by itself. Nothing here requests a stop."""
        try:
            if self.worker.wait(limit):
                raise RuntimeError(self.worker.stderr.read())
        finally:
            for process in (self.worker, self.counter):
                process.kill()
        state = self.lines()
        if 'ended' not in state:
            raise RuntimeError(f'Session did not end: {state}')
        parts = sorted(tuple(map(int, p.stem.split('-')[2:])) for p in self.clips.glob('Recording-*.mp4'))
        for path in self.clips.glob('*.mp4'):
            frames = int(sp.check_output([ROOT/'.tools/ffprobe.exe', '-v', 'error', '-count_packets', '-show_entries',
                                          'stream=nb_read_packets', '-of', 'csv=p=0', path], text=True))
            first, last = (map(int, path.stem.split('-')[2:]) if path.stem.startswith('Rec')
                           else (None, None))
            if first is not None and frames != last-first+1:
                raise RuntimeError(f'{path.name} has {frames} frames')
        for before, after in zip(parts, parts[1:]):
            if after[0] != before[1]+1:
                raise RuntimeError(f'Gap between parts: {parts}')
        return parts, state


def outlives_replay(work):
    s = Session(work, 'U')
    s.until('armed')
    time.sleep(2)
    s.signal('record')
    s.until('part-on')
    s.signal('replay', False)
    s.until('replay-off')
    s.signal('save')
    s.until('request off')
    time.sleep(23)
    s.signal('replay')
    s.until('replay-on')
    time.sleep(3)
    s.signal('save')
    deadline = time.monotonic()+10
    while not (clips := list(s.clips.glob('Vesper-*.mp4'))) and time.monotonic() < deadline:
        time.sleep(.1)
    s.signal('replay', False)
    s.until('replay-off')
    s.signal('record', False)
    parts, _ = s.finish()
    frames = int(sp.check_output([ROOT/'.tools/ffprobe.exe', '-v', 'error', '-count_packets', '-show_entries',
                                  'stream=nb_read_packets', '-of', 'csv=p=0', clips[0]], text=True))
    if len(clips) != 1 or not 2*FPS <= frames <= 5*FPS or len(parts) < 3 or parts[-1][1]-parts[0][0] < 24*FPS:
        raise RuntimeError(f'Unexpected clip of {frames} frames or parts {parts}')
    return f'{len(parts)} contiguous parts, fresh replay clip {frames/FPS:.1f} s'


def record_only(work):
    s = Session(work, 'I', VESPER_START='record')
    s.until('part-on')
    s.signal('save')
    s.until('request off')
    time.sleep(4)
    s.signal('record', False)
    parts, _ = s.finish()
    if len(parts) != 1 or list(s.clips.glob('Vesper-*.mp4')):
        raise RuntimeError(f'Unexpected files {parts}')
    return f'{(parts[0][1]-parts[0][0]+1)/FPS:.1f} s part, no replay clip'


def timed(work):
    s = Session(work, 'O', VESPER_START='record', VESPER_LIMIT='1')
    s.until('part-on')
    parts, state = s.finish(75)
    total = (parts[-1][1]-parts[0][0]+1)/FPS
    if 'part-timed' not in state or not 56 <= total <= 62:
        raise RuntimeError(f'Timer stopped after {total} s: {state}')
    return f'{total:.1f} s across {len(parts)} parts, session ended'


def interrupted(work):
    s = Session(work, 'P', VESPER_START='record')
    s.until('part-on')
    time.sleep(12)
    user.SetWindowPos(ct.c_void_p(s.hwnd), None, 0, 0, 900, 600, 0x16)
    parts, state = s.finish()
    if 'part-interrupted' not in state or len(parts) != 1:
        raise RuntimeError(f'Unexpected interruption {parts} {state}')
    return 'earlier part kept, session ended'


if __name__ == '__main__':
    trials = (outlives_replay, record_only, timed, interrupted)
    with tempfile.TemporaryDirectory(dir=ROOT/'runs') as work, ThreadPoolExecutor(4) as pool:
        jobs = [(trial.__name__, pool.submit(trial, work)) for trial in trials]
        failed = 0
        for name, job in jobs:
            try:
                print(f'{name}: {job.result()}', flush=True)
            except Exception as error:
                failed = 1
                print(f'{name}: FAILED {error}', flush=True)
    sys.exit(failed)
