"""Changes between a game and the desktop many times, quickly and slowly.

About a minute. Takes focus, so leave the PC alone. The clip shows the desktop,
so it is deleted after a few pixels have been sampled.

    python lab/source_check.py [rapid] [dark] [hidden] [ends]
"""
import json
import os
from pathlib import Path
import random
import re
import shutil
import subprocess as sp
import sys
import time

import focus_check
from focus_check import SESSION, born, pump, signal, spans, user
from replay import BIN, FF, HIDDEN, PROBE, ROOT

FPS = 60


def focus(hwnd):
    """Both input queues are joined, so that Windows allows quick changes."""
    wt = focus_check.wt
    mine = focus_check.kernel.GetCurrentThreadId()
    for _ in range(40):
        front = user.GetWindowThreadProcessId(wt.HWND(user.GetForegroundWindow()), None)
        threads = {t for t in (front, user.GetWindowThreadProcessId(wt.HWND(hwnd), None)) if t and t != mine}
        for t in threads:
            user.AttachThreadInput(mine, t, True)
        user.BringWindowToTop(wt.HWND(hwnd))
        user.SetForegroundWindow(wt.HWND(hwnd))
        for t in threads:
            user.AttachThreadInput(mine, t, False)
        pump(.02)
        if user.GetForegroundWindow() == hwnd:
            return
        pump(.05)
    raise RuntimeError('Windows refused the focus change. Leave the PC idle and retry.')


def look(clip):
    """Each picture is the game, the desktop or black, and whether it moved."""
    raw = sp.check_output([FF, '-v', 'error', '-i', clip, '-vf', 'crop=1920:20:0:260,scale=96:1:flags=area,format=rgb24',
                           '-f', 'rawvideo', '-'], creationflags=HIDDEN)
    found = []
    for at in range(0, len(raw), 288):
        row = raw[at:at+288]
        red, green, blue, white = (row[3*x:3*x+3] for x in (8, 24, 40, 88))
        game = (red[0] > 180 and red[1] < 70 and green[1] > 180 and green[0] < 70 and blue[2] > 180 and blue[0] < 70
                and min(white) > 200)
        found.append('game' if game else 'black' if max(row) < 6 else 'desktop')
    return found


def session(name, act, env={}, seconds=45):
    """Runs one session around a test game. `act` gets its helpers."""
    ident = f'window-{time.time_ns()}'
    folder = ROOT/'runs'/ident
    folder.mkdir(parents=True)
    previous = user.GetForegroundWindow()
    other = user.CreateWindowExW(0, 'STATIC', 'Vesper source check', 0x10CF0000, 40, 700, 360, 120, None, None, None, None)
    full = dict(os.environ, VESPER_AUTO_SWITCH='1', VESPER_PROFILE=f'{FPS},25,60', VESPER_START='replay', VESPER_GAME_FIRST='0',
                VESPER_AUDIO='', VESPER_FRAMING='0,100,50,50', VESPER_CLIP_IMAGE='0', VESPER_CLIP_KEY=str(6 << 8 | 0x78))
    full.pop('VESPER_CLIP_DIR', None)
    bridge = None

    def events():
        try:
            return (folder/'events').read_text().split('\n')
        except OSError:
            return []

    def expect(what, limit=3):
        start = time.monotonic()
        while what not in events():
            if time.monotonic()-start > limit:
                raise RuntimeError(f'{name}: no {what} after {limit} s: {events()}')
            pump(.01)
        return time.monotonic()-start
    counter = sp.Popen([BIN/'counter.exe', '120', str(seconds), folder/'trace.csv', '--levels'], stdout=sp.PIPE, text=True,
                       creationflags=HIDDEN, env=dict(os.environ, **env))
    try:
        game = next(int(m[1]) for line in counter.stdout if (m := re.match(r'hwnd=(\d+)', line)))
        pump(.4)
        focus(other)
        bridge = sp.Popen([*SESSION, ident, str(game), str(counter.pid), str(born(counter.pid)), '--owner', str(os.getpid())],
                          env=full, cwd=ROOT, creationflags=HIDDEN, stderr=(folder/'errors.txt').open('w'))
        expect('armed', 15)
        pump(1)
        act(game, other, expect, counter)
        old = set(folder.glob('Vesper-*.mp4'))
        signal(ident, 'save')
        start = time.monotonic()
        while not set(folder.glob('Vesper-*.mp4'))-old or not any(e.startswith('ready ') for e in events()):
            if time.monotonic()-start > 20:
                raise RuntimeError(f'{name}: no clip: {events()}')
            pump(.05)
        signal(ident, 'stop')
        bridge.wait(20)
    finally:
        (folder/'stop').touch()
        if bridge and bridge.poll() is None:
            bridge.wait(20)
        counter.kill()
        counter.wait()
        user.DestroyWindow(focus_check.wt.HWND(other))
        if previous:
            user.SetForegroundWindow(focus_check.wt.HWND(previous))
    clip = next(folder.glob('Vesper-*.mp4'))
    try:
        frames = look(clip)
        times = sp.check_output([PROBE, '-v', 'error', '-select_streams', 'v', '-show_entries', 'packet=duration', '-of', 'csv=p=0',
                                 clip], text=True, creationflags=HIDDEN).split()
    finally:
        clip.unlink()
    native = json.loads((folder/'replay.json').read_text())['native']
    log = (folder/'switches.txt').read_text().split('\n')[:-1] if (folder/'switches.txt').exists() else []
    took = {k: sorted(int(line.split()[2]) for line in log if line.split()[1] == k) for k in ('game', 'desktop')}
    print(f'{name}: {native["view_switches"]} switches, {native["switch_failures"]} failed, {native["switch_fallbacks"]} fallbacks, '
          f'{native["dark_views"]} dark, {native["repeated_frames"]} repeated and {native["recovered_slots"]} late of {native["slots"]}')
    for k, v in took.items():
        if v:
            print(f'    to {k}: middle {v[len(v)//2]} ms, slowest {v[-1]} ms')
    print('   ', ' '.join(f'{n} {c/FPS:.1f}s' for n, c in spans(frames))[:300])
    # The clock of the clip has no gap or jump, whatever was shown.
    assert len(set(times)) == 1, set(times)
    shutil.rmtree(folder, ignore_errors=True)
    return frames, native, took


def rapid():
    def act(game, other, expect, _):
        dice = random.Random(4)
        for _ in range(12):
            focus(game)
            pump(dice.uniform(.05, .5))
            focus(other)
            pump(dice.uniform(.05, .5))
        for _ in range(5):
            focus(game)
            expect('view-game')
            pump(1)
            focus(other)
            expect('view-desktop')
            pump(1)
    frames, native, took = session('Rapid', act)
    assert 'black' not in frames and not native['switch_failures'] and not native['switch_fallbacks']
    assert max(took['game']+took['desktop']) < 450, took
    # Focus that is gone again within 150 ms changes nothing.
    assert native['view_switches'] <= 34
    assert not native['recovered_slots'], native['recovered_slots']


def dark():
    def act(game, other, expect, _):
        for _ in range(2):
            focus(game)
            expect('view-game')
            pump(1.5)
            focus(other)
            expect('view-desktop')
            pump(1)
    _, native, took = session('Dark for 0.4 s', act, dict(VESPER_COUNTER_DARK='400'))
    assert not native['dark_views'] and min(took['game']) > 330, took
    _, native, took = session('Dark for 3 s', act, dict(VESPER_COUNTER_DARK='3000'))
    # A scene that stays dark is shown all the same.
    assert native['dark_views'] == 2 and max(took['game']) < 1200, took


def hidden():
    def act(game, other, expect, _):
        focus(game)
        pump(5)
    frames, native, _ = session('Not to be captured', act, dict(VESPER_COUNTER_HIDDEN='1'))
    print('   ', native['switch_fallbacks'], 'fallbacks')
    assert frames[-1] != 'black', 'the clip ends in the dark'


def ends():
    def act(game, other, expect, counter):
        focus(game)
        expect('view-game')
        pump(1.5)
        counter.kill()
        took = expect('view-desktop')
        assert took < .6, took
        pump(1.5)
    frames, _, _ = session('Game crashes', act)
    assert 'black' not in frames

    def minimise(game, other, expect, _):
        focus(game)
        expect('view-game')
        pump(1)
        for _ in range(3):
            user.ShowWindow(focus_check.wt.HWND(game), 6)
            expect('view-desktop')
            pump(.7)
            user.ShowWindow(focus_check.wt.HWND(game), 9)
            focus(game)
            expect('view-game')
            pump(.7)
        for size in ((1601, 901), (1280, 720), (2240, 1260)):
            user.SetWindowPos(focus_check.wt.HWND(game), None, 0, 0, *size, 0x14)
            pump(1)
    frames, native, _ = session('Minimised and resized', minimise)
    assert 'black' not in frames and not native['switch_failures']


if __name__ == '__main__':
    for name in sys.argv[1:] or ('rapid', 'dark', 'hidden', 'ends'):
        globals()[name]()
    print('PASSED')
