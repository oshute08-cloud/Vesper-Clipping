"""Records an upright window with the default framing: it has to keep its shape.

Takes no focus. The window lies behind the others.

    python lab/upright_check.py
"""
import os
import shutil
import subprocess as sp
import time

from focus_check import SESSION, born, pump, signal, user, wt
from replay import FF, HIDDEN, ROOT


def main():
    ident = f'window-{time.time_ns()}'
    folder = ROOT/'runs'/ident
    folder.mkdir(parents=True)
    # A white rectangle of 540 by 960, without a frame or activation.
    user.CreateWindowExW.restype = wt.HWND
    hwnd = user.CreateWindowExW(0x08000080, 'STATIC', 'Vesper upright check', 0x80000006, 60, 60, 540, 960, None, None, None, None)
    user.SetWindowPos(wt.HWND(hwnd), wt.HWND(1), 60, 60, 540, 960, 0x50)
    env = dict(os.environ, VESPER_PROFILE='60,25,15', VESPER_START='replay', VESPER_GAME_FIRST='0', VESPER_AUDIO='',
               VESPER_FRAMING='0,100,50,50', VESPER_CLIP_IMAGE='0', VESPER_CLIP_KEY=str(6 << 8 | 0x78))
    for name in ('VESPER_CLIP_DIR', 'VESPER_AUTO_SWITCH'):
        env.pop(name, None)
    me = os.getpid()
    bridge = sp.Popen([*SESSION, ident, str(hwnd), str(me), str(born(me)), '--owner', str(me)], env=env, cwd=ROOT,
                      creationflags=HIDDEN, stderr=(folder/'errors.txt').open('w'))
    events = lambda: (folder/'events').read_text().split('\n') if (folder/'events').exists() else []

    def wait(what, limit):
        start = time.monotonic()
        while not what():
            if time.monotonic()-start > limit or bridge.poll() is not None:
                raise RuntimeError(f'{events()} {(folder/"errors.txt").read_text()}')
            user.InvalidateRect(wt.HWND(hwnd), None, True)
            pump(.05)
    try:
        wait(lambda: 'armed' in events(), 15)
        start = time.monotonic()
        wait(lambda: time.monotonic()-start > 2, 5)
        signal(ident, 'save')
        wait(lambda: any(e.startswith('ready ') for e in events()), 20)
        signal(ident, 'stop')
        bridge.wait(20)
        clip = next(folder.glob('Vesper-*.mp4'))
        row = sp.check_output([FF, '-v', 'error', '-sseof', '-0.5', '-i', clip, '-frames:v', '1', '-vf', 'crop=1920:2:0:540',
                               '-pix_fmt', 'gray', '-f', 'rawvideo', '-'], creationflags=HIDDEN)[:1920]
    finally:
        (folder/'stop').touch()
        if bridge.poll() is None:
            bridge.wait(20)
        user.DestroyWindow(wt.HWND(hwnd))
    white = [x for x in range(1920) if row[x] > 200]
    dark = [x for x in range(1920) if row[x] < 24]
    print(f'540 by 960 shown {len(white)} wide from {white[0]}, {len(dark)} columns of border')
    assert abs(len(white)-608) <= 6 and abs(white[0]-656) <= 6 and len(white)+len(dark) > 1908
    shutil.rmtree(folder, ignore_errors=True)
    print('PASSED')


if __name__ == '__main__':
    main()
