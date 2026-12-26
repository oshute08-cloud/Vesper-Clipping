"""Records windows of different shapes. An upright one gets a picture of 1080 by
1920 with every pixel, and everything else keeps the wide one.

Takes no focus. The window lies behind the others.

    python lab/upright_check.py [folder for the upright clip]
"""
import ctypes
import json
import os
from pathlib import Path
import shutil
import subprocess as sp
import sys
import time

from focus_check import SESSION, born, pump, signal, user, wt
from replay import FF, HIDDEN, PROBE, ROOT

gdi = ctypes.windll.gdi32
gdi.CreateBitmap.restype = gdi.CreatePatternBrush.restype = ctypes.c_void_p
user.GetDC.restype = ctypes.c_void_p
user.CreateWindowExW.restype = wt.HWND


def stripes(hwnd, w, h):
    """Fill the window with lines that are one pixel wide."""
    bits = (ctypes.c_uint16*8)(*[0x55]*8)
    dc = ctypes.c_void_p(user.GetDC(wt.HWND(hwnd)))
    brush = ctypes.c_void_p(gdi.CreatePatternBrush(ctypes.c_void_p(gdi.CreateBitmap(8, 8, 1, 1, bits))))
    user.FillRect(dc, ctypes.byref(wt.RECT(0, 0, w, h)), brush)
    user.ReleaseDC(wt.HWND(hwnd), dc)
    gdi.DeleteObject(brush)


def place(h):
    """The corner of a screen that is high enough, or else of the main one."""
    found = [(60, 60)]

    @ctypes.WINFUNCTYPE(ctypes.c_int, ctypes.c_void_p, ctypes.c_void_p, ctypes.POINTER(wt.RECT), ctypes.c_void_p)
    def each(_, __, r, ___):
        if r[0].bottom-r[0].top >= h:
            found.append((r[0].left, r[0].top))
        return 1
    user.EnumDisplayMonitors(None, None, each, None)
    return found[-1]


def record(w, h, keep=None, lines=1080, profile='120,60,15', seconds=4, at=None):
    """A clip of a window of this size: its picture's size and one frame."""
    ident = f'window-{time.time_ns()}'
    folder = ROOT/'runs'/ident
    folder.mkdir(parents=True)
    x, y = at or place(h)
    hwnd = user.CreateWindowExW(0x08000080, 'STATIC', 'Vesper upright check', 0x80000000, x, y, w, h, None, None, None, None)
    user.SetWindowPos(wt.HWND(hwnd), wt.HWND(1), x, y, w, h, 0x50)
    env = dict(os.environ, VESPER_PROFILE=profile, VESPER_LINES=str(lines), VESPER_START='replay', VESPER_GAME_FIRST='0', VESPER_AUDIO='Game',
               VESPER_FRAMING='0,100,50,50', VESPER_CLIP_IMAGE='0', VESPER_CLIP_KEY=str(6 << 8 | 0x78))
    for name in ('VESPER_CLIP_DIR', 'VESPER_AUTO_SWITCH'):
        env.pop(name, None)
    me = os.getpid()
    bridge = sp.Popen([*SESSION, ident, str(hwnd), str(me), str(born(me)), '--owner', str(me)], env=env, cwd=ROOT,
                      creationflags=HIDDEN, stderr=(folder/'errors.txt').open('w'))

    def events():
        try:
            return (folder/'events').read_text().split('\n')
        except OSError:
            return []

    def wait(what, limit):
        start = time.monotonic()
        while not what():
            if time.monotonic()-start > limit or bridge.poll() is not None:
                raise RuntimeError(f'{events()} {(folder/"errors.txt").read_text()}')
            stripes(hwnd, w, h)
            pump(.03)
    try:
        wait(lambda: 'armed' in events(), 15)
        said = next((e for e in events() if e.startswith('canvas ')), '')
        start = time.monotonic()
        wait(lambda: time.monotonic()-start > seconds, seconds+3)
        signal(ident, 'save')
        wait(lambda: any(e.startswith('ready ') for e in events()), 20)
        signal(ident, 'stop')
        bridge.wait(20)
        record.report = json.loads((folder/'replay.json').read_text())
        clip = next(folder.glob('Vesper-*.mp4'))
        about = json.loads(sp.check_output([PROBE, '-v', 'error', '-select_streams', 'v', '-show_entries',
                                            'stream=width,height,avg_frame_rate', '-of', 'json', clip], creationflags=HIDDEN))
        about = about['streams'][0]
        size = about['width'], about['height']
        raw = sp.check_output([FF, '-v', 'error', '-sseof', '-0.5', '-i', clip, '-frames:v', '1', '-pix_fmt', 'gray', '-f',
                               'rawvideo', '-'], creationflags=HIDDEN)
        if keep:
            shutil.copy(clip, Path(keep)/clip.name)
    finally:
        (folder/'stop').touch()
        if bridge.poll() is None:
            bridge.wait(20)
        user.DestroyWindow(wt.HWND(hwnd))
    shutil.rmtree(folder, ignore_errors=True)
    print(f'{w} by {h}: {size[0]} by {size[1]} at {about["avg_frame_rate"]}, "{said}"')
    return size, raw, said


def main():
    size, raw, said = record(1080, 1920, sys.argv[1] if len(sys.argv) > 1 else None)
    assert size == (1080, 1920) and said == 'canvas 1080 1920', (size, said)
    # Every one of the lines is there, at the edges and in the middle. Windows
    # draws nothing beyond a screen, so the last ones need a high one.
    for y in (8, 960, 1911) if place(1920) != (60, 60) else (8, 960):
        row = raw[y*1080:(y+1)*1080]
        apart = [abs(row[x]-row[x+1]) for x in range(1079)]
        assert min(apart) > 120, (y, min(apart))
    print('    every line of one pixel is there')
    size, raw, said = record(1000, 1100)
    assert size == (1920, 1080) and said == 'canvas 1920 1080', (size, said)
    row = raw[540*1920:541*1920]
    shown = [x for x in range(1920) if row[x] > 40]
    assert abs(shown[-1]-shown[0]+1-982) <= 8, (shown[0], shown[-1])
    print('    nearly square keeps its shape in a wide picture')
    size, *_ = record(1280, 720)
    assert size == (1920, 1080)
    print('PASSED')


if __name__ == '__main__':
    main()
