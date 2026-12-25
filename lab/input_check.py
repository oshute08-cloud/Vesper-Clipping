"""Press keys in a test window during a real session and compare the times that
are kept beside the clip.

Takes the focus for about 15 seconds and only presses keys while its own window
is in front. Only that window is recorded, without sound.
"""
import ctypes as ct
import json
import os
from pathlib import Path
import re
import subprocess as sp
import tempfile
import time

from extras_check import CLIP, press, seconds
from focus_check import BIN, HIDDEN, SESSION, born, focus, pump, user
from replay import ROOT

FPS = 120
# Virtual key, scan code and bit in the overlay.
KEYS = dict(W=(0x57, 0x11, 8), A=(0x41, 0x1e, 13), Shift=(0xa0, 0x2a, 18))


def now():
    value, rate = ct.c_int64(), ct.c_int64()
    ct.windll.kernel32.QueryPerformanceCounter(ct.byref(value))
    ct.windll.kernel32.QueryPerformanceFrequency(ct.byref(rate))
    return value.value/rate.value


def main():
    clips = Path(tempfile.mkdtemp(prefix='Inputs-', dir=ROOT/'runs'))
    session = ROOT/'runs'/f'window-{time.time_ns()}'
    session.mkdir()
    previous = user.GetForegroundWindow()
    counter = sp.Popen([BIN/'counter.exe', '120', '60', clips/'trace.csv', '--levels'], stdout=sp.PIPE,
                       text=True, creationflags=HIDDEN)
    worker, held = None, []
    try:
        hwnd = next(int(m[1]) for line in counter.stdout if (m := re.match(r'hwnd=(\d+)', line)))
        env = dict(os.environ, VESPER_INPUTS='1', VESPER_NOTES=str(clips/'notes.jsonl'), VESPER_CLIP_DIR=str(clips),
                   VESPER_GAME='Test Game', VESPER_PROFILE=f'{FPS},25,30', VESPER_AUDIO='none', VESPER_CLIP_KEY=str(CLIP),
                   VESPER_CLIP_IMAGE='0', VESPER_LIMIT='0', VESPER_START='replay')
        worker = sp.Popen([*SESSION, session.name, str(hwnd), str(counter.pid), str(born(counter.pid)),
                           '--owner', str(os.getpid())], env=env, cwd=ROOT, creationflags=HIDDEN)
        events = lambda: (session/'events').read_text() if (session/'events').exists() else ''
        for _ in range(200):
            if 'armed' in events():
                break
            pump(.1)
        focus(hwnd)
        pump(1)
        truth = []

        def key(name, up):
            code, scan, bit = KEYS[name]
            if user.GetForegroundWindow() != hwnd:
                raise SystemExit('FAILED: another window came to the front. Nothing was pressed there.')
            ct.windll.user32.keybd_event(code, scan, 2 if up else 0, 0)
            (held.remove if up else held.append)(name)
            truth.append((now(), sum(1 << KEYS[k][2] for k in held)))

        for name, up, rest in (('W', 0, .4), ('Shift', 0, .5), ('W', 1, .3), ('Shift', 1, .6), ('A', 0, .07), ('A', 1, .8)):
            key(name, up)
            pump(rest)
        # Look away. The overlay has to hide.
        user.SetForegroundWindow(ct.c_void_p(previous))
        pump(.7)
        away = user.GetForegroundWindow() != hwnd
        # The session counts from the moment the shortcut goes down.
        end = now()
        press(CLIP)
        for _ in range(100):
            if list(clips.glob('Vesper-*.mp4')) and 'ready' in events():
                break
            pump(.1)
        clip, = clips.glob('Vesper-*.mp4')
        pump(.5)
        start = end-seconds(clip)
        data = json.loads((clips/'inputs'/f'{clip.name}.json').read_text())
        assert Path(data['clip']) == clip, data['clip']
        steps = [(at/1000, who, bits) for at, who, bits, axes in data['steps']]
        print('steps', steps)
        late = []
        for at, bits in truth:
            found = min((s for s in steps if s[1] == 1 and s[2] == bits), key=lambda s: abs(s[0]-(at-start)))
            late.append(round((found[0]-(at-start))*1000))
        print('recorded after the real press, in ms:', late)
        assert all(-20 <= v <= 40 for v in late), late
        assert not away or steps[-1][1] == 0, steps[-1]
        print('PASSED', 'and hidden after looking away' if away else '(the focus could not be given back)')
    finally:
        for name in list(held):
            ct.windll.user32.keybd_event(KEYS[name][0], KEYS[name][1], 2, 0)
        (session/'stop').write_text('')
        if worker:
            try:
                worker.wait(20)
            except sp.TimeoutExpired:
                worker.kill()
        counter.kill()


if __name__ == '__main__':
    main()
