"""Record a test window and use every optional shortcut like a player would.

The clips and notes stay in a new folder under runs. Only that window is
recorded, without sound, so nothing private is captured.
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

from focus_check import BIN, HIDDEN, born
from replay import FF, PROBE

ROOT = Path(__file__).resolve().parent.parent
# Ctrl, Alt and Shift with F-keys that nothing else should use.
KEYS = {name: 0x700 | 0x75+i for i, name in enumerate(('short', 'record', 'mark', 'mute', 'shot'))}
CLIP = 0x700 | 0x74


def press(value):
    """Send one shortcut through Windows, as a keyboard does."""
    keys = [k for bit, k in ((2, 0x11), (1, 0x12), (4, 0x10)) if value >> 8 & bit]+[value & 255]
    for key in keys:
        ct.windll.user32.keybd_event(key, 0, 0, 0)
    time.sleep(.05)
    for key in reversed(keys):
        ct.windll.user32.keybd_event(key, 0, 2, 0)


log = []


def wait(check, seconds, what):
    until = time.monotonic()+seconds
    while time.monotonic() < until:
        value = check()
        if value:
            return value
        time.sleep(.05)
    raise SystemExit(f'FAILED: no {what} after {log}')


def seconds(path):
    out = sp.check_output([PROBE, '-v', 'error', '-select_streams', 'v', '-show_entries', 'stream=nb_frames,duration',
                           '-of', 'json', path], creationflags=HIDDEN)
    return float(json.loads(out)['streams'][0]['duration'])


def picture(path):
    size = sp.check_output([PROBE, '-v', 'error', '-show_entries', 'stream=width,height', '-of', 'csv=p=0', path],
                           creationflags=HIDDEN, text=True).strip()
    return size, sp.check_output([FF, '-v', 'error', '-i', path, '-vf', 'scale=8:8:flags=area,format=gray', '-f', 'rawvideo', '-'],
                                 creationflags=HIDDEN)


def main():
    if len(sys.argv) > 1:
        raise SystemExit('This check takes no arguments')
    runs = ROOT/'runs'
    runs.mkdir(exist_ok=True)
    clips = Path(tempfile.mkdtemp(prefix='Extras-', dir=runs))
    session = runs/f'window-{time.time_ns()}'
    session.mkdir()
    counter = sp.Popen([BIN/'counter.exe', '120', '60', clips/'trace.csv', '--levels'], stdout=sp.PIPE,
                       text=True, creationflags=HIDDEN)
    worker = None
    try:
        hwnd = next(int(m[1]) for line in counter.stdout if (m := re.match(r'hwnd=(\d+)', line)))
        env = dict(os.environ, VESPER_KEYS=','.join(f'{k}={v}' for k, v in KEYS.items()), VESPER_SHORT='10',
                   VESPER_CHIME='0', VESPER_GAME='Test Game', VESPER_NOTES=str(clips/'notes.jsonl'),
                   VESPER_CLIP_DIR=str(clips), VESPER_PROFILE='120,25,30', VESPER_AUDIO='none',
                   VESPER_CLIP_KEY=str(CLIP), VESPER_CLIP_IMAGE='0', VESPER_LIMIT='0', VESPER_START='replay')
        worker = sp.Popen([sys.executable, '-B', ROOT/'lab/selected.py', session.name, str(hwnd), str(counter.pid),
                           str(born(counter.pid)), '--owner', str(os.getpid())], env=env, cwd=ROOT,
                          creationflags=HIDDEN)

        def events():
            try:
                lines = (session/'events').read_text().splitlines()
                if len(lines) > 3 and lines[3] not in log[-1:]:
                    log.append(lines[3])
                return lines
            except OSError:
                return []
        saved = lambda: sorted(clips.glob('*.mp4'))
        wait(lambda: 'armed' in events(), 20, 'capture')
        assert not [e for e in events() if e.startswith('extra-keys')], 'A test shortcut is taken'
        time.sleep(14)
        press(KEYS['mark'])
        time.sleep(3)
        press(KEYS['short'])
        first, = wait(lambda: events() and saved(), 15, 'short clip')
        wait(lambda: 'live 1 ' in '\n'.join(events()), 15, 'finished clip')
        length = seconds(first)
        print(f'Short clip: {length:.2f} s')
        assert 9.9 <= length <= 11.1
        press(CLIP)
        wait(lambda: len(saved()) == 2, 15, 'normal clip')
        wait(lambda: 'live 2 ' in '\n'.join(events()), 15, 'finished clip')
        long = seconds(next(p for p in saved() if p != first))
        print(f'Normal clip: {long:.2f} s')
        assert long > 14
        press(KEYS['mute'])
        wait(lambda: 'mic-muted' in events(), 5, 'mute')
        press(KEYS['mute'])
        wait(lambda: 'mic-on' in events(), 5, 'unmute')
        press(KEYS['shot'])
        shot, = wait(lambda: list((clips/'Screenshots').glob('*.png')), 5, 'screenshot')
        wait(lambda: 'shot' in events(), 5, 'screenshot message')
        size, tone = picture(shot)
        print('Screenshot', size, tone)
        # The size of the window, and not an empty picture.
        assert size == '2240,1260' and max(tone)-min(tone) > 60
        press(KEYS['record'])
        wait(lambda: 'part-on' in events(), 5, 'recording')
        time.sleep(4)
        press(KEYS['record'])
        wait(lambda: len(saved()) == 3, 15, 'recording file')
        wait(lambda: 'live 3 ' in '\n'.join(events()), 15, 'finished recording')
        notes = [json.loads(line) for line in (clips/'notes.jsonl').read_text(encoding='utf-8').splitlines()]
        for note in notes:
            print(note)
        assert len(notes) == 3 and all(n['game'] == 'Test Game' for n in notes)
        # Pressed three seconds before the save.
        marked = notes[0]['marks'][0]
        assert abs(length-marked-3) < 1.2, marked
        assert notes[1]['marks'] and 'marks' not in notes[2]
        print('PASSED', clips)
    finally:
        (session/'stop').touch()
        if worker:
            try:
                worker.wait(20)
            except sp.TimeoutExpired:
                worker.kill()
        counter.kill()


if __name__ == '__main__':
    main()
