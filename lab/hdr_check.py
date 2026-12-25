"""Captures known colours in SDR and, with --hdr, on a screen in HDR mode.

--hdr switches the main screen to HDR for about half a minute and back again.
A strip of colours shows at the top left without taking focus. The clips go to
a temporary folder that is removed at the end.
"""
import ctypes as ct
from ctypes import wintypes as w
import os
from pathlib import Path
import subprocess as sp
import sys
import tempfile
import time

from replay import BIN, FF, HIDDEN, ROOT

user, gdi = ct.WinDLL('user32'), ct.WinDLL('gdi32')
user.SetProcessDpiAwarenessContext(ct.c_void_p(-4))
COLOURS = [(255, 255, 255), (192, 192, 192), (128, 128, 128), (64, 64, 64), (220, 40, 40), (40, 200, 60), (50, 80, 230),
           (240, 150, 30)]
SIDE = 110


class Luid(ct.Structure):
    _fields_ = [('low', w.DWORD), ('high', w.LONG)]


class Path_(ct.Structure):
    _fields_ = [('source_adapter', Luid), ('source', w.UINT), ('a', w.UINT*2), ('adapter', Luid), ('target', w.UINT),
                ('b', w.UINT*10)]


class Header(ct.Structure):
    _fields_ = [('type', w.UINT), ('size', w.UINT), ('adapter', Luid), ('id', w.UINT)]


class Info(ct.Structure):
    _fields_ = [('header', Header), ('value', w.UINT), ('encoding', w.UINT), ('bits', w.UINT)]


class Name(ct.Structure):
    _fields_ = [('header', Header), ('name', w.WCHAR*32)]


class State(ct.Structure):
    _fields_ = [('header', Header), ('value', w.UINT)]


def main_screen():
    """The adapter and target of the main screen, and whether it is in HDR."""
    paths, modes = w.UINT(), w.UINT()
    user.GetDisplayConfigBufferSizes(2, ct.byref(paths), ct.byref(modes))
    path, mode = (Path_*paths.value)(), (ct.c_byte*(64*modes.value))()
    assert ct.sizeof(Path_) == 72
    assert not user.QueryDisplayConfig(2, ct.byref(paths), path, ct.byref(modes), mode, None)
    info = (w.DWORD*26)(104)  # MONITORINFOEXW
    monitor = user.MonitorFromPoint(w.POINT(0, 0), 1)
    user.GetMonitorInfoW.argtypes = [ct.c_void_p, ct.c_void_p]
    user.MonitorFromPoint.restype = ct.c_void_p
    monitor = user.MonitorFromPoint(w.POINT(0, 0), 1)
    assert user.GetMonitorInfoW(monitor, info)
    wanted = ct.wstring_at(ct.addressof(info)+40)
    for p in path[:paths.value]:
        name = Name(Header(1, ct.sizeof(Name), p.source_adapter, p.source))
        if user.DisplayConfigGetDeviceInfo(ct.byref(name)) or name.name != wanted:
            continue
        found = Info(Header(9, ct.sizeof(Info), p.adapter, p.target))
        assert not user.DisplayConfigGetDeviceInfo(ct.byref(found))
        return p.adapter, p.target, bool(found.value & 1), bool(found.value & 2) and not found.value & 4
    raise RuntimeError('main screen not found')


def switch(on):
    adapter, target, able, now = main_screen()
    if now == on:
        return
    assert able, 'this screen has no HDR'
    # Newer builds of Windows 11 have a call for HDR alone.
    for kind in 16, 10:
        if not user.DisplayConfigSetDeviceInfo(ct.byref(State(Header(kind, ct.sizeof(State), adapter, target), int(on)))):
            break
    for _ in range(40):
        time.sleep(.25)
        if main_screen()[3] == on:
            time.sleep(2)
            return
    raise RuntimeError(f'HDR did not turn {"on" if on else "off"}')


def pump(seconds):
    message, until = w.MSG(), time.monotonic()+seconds
    while time.monotonic() < until:
        while user.PeekMessageW(ct.byref(message), None, 0, 0, 1):
            user.DispatchMessageW(ct.byref(message))
        time.sleep(.01)


def strip():
    user.CreateWindowExW.restype = ct.c_void_p
    user.CreateWindowExW.argtypes = [w.DWORD, w.LPCWSTR, w.LPCWSTR, w.DWORD]+[ct.c_int]*4+[ct.c_void_p]*4
    user.GetDC.restype = ct.c_void_p
    # On top, in no list, and never in focus.
    hwnd = user.CreateWindowExW(0x08000088, 'STATIC', '', 0x90000000, 0, 0, SIDE*len(COLOURS), SIDE, None, None, None, None)
    pump(.3)
    dc = ct.c_void_p(user.GetDC(ct.c_void_p(hwnd)))
    gdi.CreateSolidBrush.restype = ct.c_void_p
    for i, (r, g, b) in enumerate(COLOURS):
        area = w.RECT(i*SIDE, 0, (i+1)*SIDE, SIDE)
        user.FillRect(dc, ct.byref(area), ct.c_void_p(gdi.CreateSolidBrush(r | g << 8 | b << 16)))
    gdi.GdiFlush()
    return ct.c_void_p(hwnd)


def capture(place, mode, bright=False):
    from focus_check import signal
    session = f'window-{time.time_ns()}'
    folder = ROOT/'runs'/session
    folder.mkdir()
    env = dict(os.environ, VESPER_AUTO_SWITCH='1', VESPER_PROFILE='60,60,15', VESPER_START='replay', VESPER_GAME_FIRST='0',
               VESPER_AUDIO='', VESPER_FRAMING='0,100,50,50', VESPER_CLIP_IMAGE='0', VESPER_CLIP_KEY=str(6 << 8 | 0x78),
               VESPER_DETECT='0', VESPER_CLIP_DIR=str(place), VESPER_HDR=mode)
    light = hwnd = None
    if bright:
        light = sp.Popen([BIN/'hdr_strip.exe'], stdout=sp.PIPE, text=True, creationflags=HIDDEN)
        light.stdout.readline()
    else:
        hwnd = strip()
    work = sp.Popen([BIN/'Vesper.exe', '--work', 'session', session, '0', '0', '0', '--owner', str(os.getpid())], env=env,
                    creationflags=HIDDEN, stderr=sp.DEVNULL)
    try:
        pump(4)
        signal(session, 'save')
        pump(2.5)
    finally:
        (folder/'stop').write_text('')
        work.wait(30)
        if light:
            light.kill()
            light.wait()
        else:
            user.DestroyWindow(hwnd)
    clip = max(place.glob('*.mp4'), key=lambda p: p.stat().st_mtime)
    wide, high = user.GetSystemMetrics(0), user.GetSystemMetrics(1)
    scale = min(1920/wide, 1080/high)
    left, top = (1920-wide*scale)/2, (1080-high*scale)/2
    raw = sp.run([FF, '-v', 'error', '-sseof', '-1', '-i', clip, '-frames:v', '1', '-vf',
                  'scale=in_color_matrix=bt709:in_range=tv,format=rgb24', '-f', 'rawvideo', '-'], stdout=sp.PIPE, check=True,
                 creationflags=HIDDEN).stdout
    clip.unlink()
    seen = []
    for i in range(len(COLOURS)):
        x, y = round(left+(i+.5)*SIDE*scale), round(top+SIDE*scale/2)
        at = (y*1920+x)*3
        seen.append(tuple(raw[at:at+3]))
    return seen


def show(name, seen):
    worst = max(abs(a-b) for s, c in zip(seen, COLOURS) for a, b in zip(s, c))
    print(f'{name:28} largest error {worst:3}  ', *('%3d,%3d,%3d' % s for s in seen))
    return worst


def main():
    print(f'{"what was shown":28}{"":19}', *('%3d,%3d,%3d' % c for c in COLOURS))
    before = main_screen()[3]
    with tempfile.TemporaryDirectory() as place:
        place = Path(place)
        assert before or show('SDR screen', capture(place, '')) <= 6
        assert before or show('SDR screen, HDR path', capture(place, 'test')) <= 6
        if '--hdr' in sys.argv:
            try:
                switch(True)
                show('HDR screen, not converted', capture(place, '0'))
                assert show('HDR screen', capture(place, '')) <= 6
                print(f'{"brighter than white":47}', *('%11s' % c for c in ('half', 'white', '1.5', '2', '3', '4', 'orange', 'blue')))
                for name, mode in ('not converted', '0'), ('converted', ''):
                    seen = capture(place, mode, True)
                    print(f'{name:47}', *('%3d,%3d,%3d' % s for s in seen))
                greys = [s[1] for s in seen[:6]]
                assert abs(greys[0]-188) < 4 and greys[1] > 238 and greys == sorted(greys), greys
                assert seen[6][0] > 240 and seen[6][2] < 120 and seen[7][2] > 240 and seen[7][0] < 120
            finally:
                switch(before)
                print('HDR is', 'on' if main_screen()[3] else 'off', 'again, as before')
    print('PASSED')


if __name__ == '__main__':
    main()
