"""Freeze the recorder, then the game, and check that no replay is lost.

Only a test window is recorded, without sound.
"""
import ctypes as ct
import json
import os
from pathlib import Path
import re
import subprocess as sp
import sys
import tempfile
import time

from extras_check import seconds, wait
from focus_check import BIN, HIDDEN, born
from live_check import signal

ROOT = Path(__file__).resolve().parent.parent


def freeze(pid, length):
    """Hold a process of this test for a while, as a busy PC does."""
    kernel, nt = ct.WinDLL('kernel32'), ct.WinDLL('ntdll')
    kernel.OpenProcess.restype = ct.c_void_p
    handle = ct.c_void_p(kernel.OpenProcess(0x800, False, pid))
    assert handle.value
    try:
        nt.NtSuspendProcess(handle)
        time.sleep(length)
    finally:
        nt.NtResumeProcess(handle)
        kernel.CloseHandle(handle)


def main():
    out = Path(tempfile.mkdtemp(prefix='Stall-', dir=ROOT/'runs'))
    session = ROOT/'runs'/f'window-{time.time_ns()}'
    session.mkdir()
    counter = sp.Popen([BIN/'counter.exe', '120', '60', out/'trace.csv', '--levels'], stdout=sp.PIPE, text=True,
                       creationflags=HIDDEN)
    worker = None
    text = lambda: (session/'events').read_text() if (session/'events').exists() else ''
    try:
        hwnd = next(int(m[1]) for line in counter.stdout if (m := re.match(r'hwnd=(\d+)', line)))
        env = dict(os.environ, VESPER_CLIP_DIR=str(out), VESPER_PROFILE='120,40,30', VESPER_AUDIO='none',
                   VESPER_CLIP_KEY=str(0x779), VESPER_CLIP_IMAGE='0', VESPER_LIMIT='0', VESPER_START='replay',
                   VESPER_AUTO_SWITCH='0')
        worker = sp.Popen([sys.executable, '-B', ROOT/'lab/selected.py', session.name, str(hwnd), str(counter.pid),
                           str(born(counter.pid)), '--owner', str(os.getpid())], env=env, cwd=ROOT, creationflags=HIDDEN)
        wait(lambda: 'armed' in text(), 20, 'capture')
        start = time.monotonic()
        time.sleep(4)
        native = int(re.search(r'preview (\d+)', text())[1])
        freeze(native, 1.4)
        time.sleep(2)
        freeze(counter.pid, 4)
        time.sleep(4)
        signal(session.name, 'save')
        length = time.monotonic()-start
        wait(lambda: 'live 1 ' in text(), 20, 'clip')
        (session/'stop').touch()
        signal(session.name, 'stop')
        worker.wait(20)
        report = json.loads((session/'replay.json').read_text())
        clip = seconds(next(out.glob('Vesper-*.mp4')))
        native = report['native']
        print(f"Clip {clip:.2f} s of {length:.2f} s, restarts {report['reconnections']}, "
              f"recovered {native['recovered_slots']}, repeated {native['repeated_frames']}")
        assert report['reconnections'] == 0
        assert abs(clip-length) < 1.2
        assert all(c['grid_errors'] == 0 and c['expected_packet_count'] for c in report['clips'])
        assert native['repeated_frames'] > 400
        print('PASSED')
    finally:
        if worker and worker.poll() is None:
            (session/'stop').touch()
            try:
                worker.wait(15)
            except sp.TimeoutExpired:
                worker.kill()
        counter.kill()
        counter.wait()


if __name__ == '__main__':
    main()
