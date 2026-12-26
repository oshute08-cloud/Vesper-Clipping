"""The suggestions for a PC in the real app: shown once, change nothing by themselves.

Uses an empty profile of its own. About half a minute.
"""
import ctypes as ct
from ctypes import wintypes as wt
import json
import os
from pathlib import Path
import subprocess as sp
import tempfile
import time

from baseline import EXE, ROOT, family, user, windows
from extras_check import wait


def titled(hwnd):
    name = ct.create_unicode_buffer(20)
    user.GetWindowTextW(wt.HWND(hwnd), name, 20)
    return name.value == 'Vesper'


def main():
    with tempfile.TemporaryDirectory(prefix='Setup-', dir=ROOT/'runs', ignore_cleanup_errors=True) as temp:
        out = Path(temp)
        settings, clips = out/'Vesper', out/'Clips'
        settings.mkdir()
        clips.mkdir()
        (settings/'tour.txt').write_text('')
        (settings/'clip-root.json').write_text(json.dumps(str(clips)))
        # Someone's own choice from an earlier version.
        mine = dict(fps=30, mbps=25, seconds=15, preview=False)
        (settings/'recording.json').write_text(json.dumps(mine))
        env = {k: v for k, v in os.environ.items() if not k.startswith('VESPER_')} | dict(LOCALAPPDATA=str(out))
        seen = settings/'hardware.json'
        read = lambda: json.loads((settings/'recording.json').read_text())

        def run(act):
            app = sp.Popen([EXE], env=env, cwd=ROOT)
            try:
                hwnd = wait(lambda: next((h for h in windows(family(app.pid)) if titled(h)), None), 20, 'window')
                time.sleep(6)
                act(hwnd)
                time.sleep(1)
            finally:
                for pid in family(app.pid):
                    sp.run(['taskkill', '/F', '/PID', str(pid)], capture_output=True)

        def key(hwnd, code):
            for message in 0x100, 0x101:  # With the scan code of Escape
                user.PostMessageW(wt.HWND(hwnd), message, code, wt.LPARAM(ct.c_int32(1 | 1 << 16 | (0xC0000000 if message == 0x101 else 0)).value))
        run(lambda _: None)
        assert not seen.exists() and read() == mine, 'something changed without an answer'
        # Escape is Skip.
        run(lambda hwnd: key(hwnd, 0x1B))
        assert seen.exists() and read() == mine
        about = json.loads(seen.read_text())
        print(about)
        assert about['hardware']['threads'] == os.cpu_count() and about['hardware']['card']
        before = seen.stat().st_mtime_ns
        run(lambda hwnd: key(hwnd, 0x1B))
        assert seen.stat().st_mtime_ns == before, 'it was offered twice'
    print('PASSED')


if __name__ == '__main__':
    main()
