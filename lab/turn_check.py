"""A session that follows the focus, with an upright window as its game.

The game gets an upright picture soon after it comes to the front. The desktop
only gets its wide one back once nothing of the game is left in the replay, and
a recording to disk is never interrupted. Under two minutes. Takes focus, so
leave the PC alone. Nothing it records is kept.

    python lab/turn_check.py
"""
import os
import shutil
import subprocess as sp
import sys
import time

from focus_check import SESSION, born, pump, signal, user, wt
from replay import HIDDEN, PROBE, ROOT
from source_check import focus
from upright_check import place, stripes

OTHER = '''
import ctypes
from ctypes import wintypes as wt
user = ctypes.windll.user32
user.CreateWindowExW.restype = wt.HWND
print(user.CreateWindowExW(0, 'STATIC', 'Vesper turn check desktop', 0x10CF0000, 900, 700, 360, 120, None, None, None, None), flush=True)
m = wt.MSG()
while user.GetMessageW(ctypes.byref(m), None, 0, 0) > 0:
    user.DispatchMessageW(ctypes.byref(m))
'''


def main():
    ident = f'window-{time.time_ns()}'
    folder = ROOT/'runs'/ident
    folder.mkdir(parents=True)
    previous = user.GetForegroundWindow()
    x, y = place(1920)
    game = user.CreateWindowExW(0, 'STATIC', 'Vesper turn check', 0x90000000, x, y, 720, 1280, None, None, None, None)
    # Belongs to another program, so the game is really left.
    away = sp.Popen([sys.executable, '-c', OTHER], stdout=sp.PIPE, text=True, creationflags=HIDDEN)
    other = int(away.stdout.readline())
    env = dict(os.environ, VESPER_AUTO_SWITCH='1', VESPER_PROFILE='60,25,15', VESPER_START='replay', VESPER_GAME_FIRST='0',
               VESPER_AUDIO='', VESPER_FRAMING='0,100,50,50', VESPER_CLIP_IMAGE='0', VESPER_CLIP_KEY=str(6 << 8 | 0x78), VESPER_SCREEN='0')
    env.pop('VESPER_CLIP_DIR', None)
    me = os.getpid()
    focus(other)
    # The window's screen decides which desktop is shown, and that one can be
    # upright itself. So start with the main one.
    user.SetWindowPos(wt.HWND(game), None, 40, 40, 720, 1280, 0x14)
    bridge = sp.Popen([*SESSION, ident, str(game), str(me), str(born(me)), '--owner', str(me)], env=env, cwd=ROOT,
                      creationflags=HIDDEN, stderr=(folder/'errors.txt').open('w'))

    def lines():
        try:
            return (folder/'events').read_text().split('\n')
        except OSError:
            return []

    def until(what, limit, why):
        start = time.monotonic()
        while not what():
            if time.monotonic()-start > limit or bridge.poll() is not None:
                raise RuntimeError(f'{why}: {lines()} {(folder/"errors.txt").read_text()}')
            stripes(game, 720, 1280)
            pump(.03)
        return time.monotonic()-start

    def shape():
        return next((e for e in lines() if e.startswith('canvas ')), '')

    def hold(seconds, wanted, why):
        start = time.monotonic()
        while time.monotonic()-start < seconds:
            stripes(game, 720, 1280)
            pump(.03)
            assert shape() == wanted and 'recovering' not in lines(), (why, lines())

    def save():
        old = set(folder.glob('Vesper-*.mp4'))
        signal(ident, 'save')
        until(lambda: set(folder.glob('Vesper-*.mp4'))-old, 20, 'no clip')
        clip, = set(folder.glob('Vesper-*.mp4'))-old
        pump(.5)
        size = sp.check_output([PROBE, '-v', 'error', '-select_streams', 'v', '-show_entries', 'stream=width,height', '-of', 'csv=p=0',
                                clip], text=True, creationflags=HIDDEN).strip()
        clip.unlink()
        return size
    try:
        until(lambda: 'armed' in lines(), 15, 'not armed')
        assert shape() == 'canvas 1920 1080', shape()
        focus(game)
        until(lambda: 'view-game' in lines(), 4, 'no game')
        took = until(lambda: shape() == 'canvas 1080 1920' and 'armed' in lines(), 12, 'the game stays small')
        print(f'the game had an upright picture after {took:.1f} s')
        hold(2, 'canvas 1080 1920', 'game')
        focus(other)
        until(lambda: 'view-desktop' in lines(), 4, 'no desktop')
        hold(8, 'canvas 1080 1920', 'a look at the desktop')
        assert save() == '1080,1920'
        print('a look at the desktop kept the replay of the game')
        focus(game)
        until(lambda: 'view-game' in lines(), 4, 'no game')
        hold(1, 'canvas 1080 1920', 'back in the game')
        focus(other)
        took = until(lambda: shape() == 'canvas 1920 1080' and 'armed' in lines(), 30, 'the desktop stays small')
        assert took > 14, took
        print(f'the desktop had its wide picture back after {took:.1f} s')
        signal(ident, 'record')
        until(lambda: 'part-on' in lines(), 6, 'no recording')
        focus(game)
        until(lambda: 'view-game' in lines(), 4, 'no game')
        hold(8, 'canvas 1920 1080', 'recording')
        assert save() == '1920,1080'
        print('a recording to disk went on through the change')
        signal(ident, 'stop')
        until(lambda: 'ended' in lines(), 20, 'not ended')
        print('PASSED')
    finally:
        (folder/'stop').touch()
        try:
            bridge.wait(20)
        except sp.TimeoutExpired:
            bridge.kill()
        away.kill()
        user.DestroyWindow(wt.HWND(game))
        if previous:
            user.SetForegroundWindow(wt.HWND(previous))
        for f in folder.glob('*.mp4'):
            f.unlink()
    shutil.rmtree(folder, ignore_errors=True)


if __name__ == '__main__':
    main()
