"""One replay session with no game, then two games that come and go.

Starts on the desktop, opens a synthetic game, alt-tabs, opens a second game,
closes both and ends on the desktop. Detection is the real one, so the games
are copies in a store folder. Runs for about 50 seconds and takes focus. The
clip shows the desktop, so it is deleted after a few pixels have been sampled.
"""
import json
import os
import shutil
import subprocess as sp
import sys
import tempfile
import time
import wave
import struct
import math
from pathlib import Path

import focus_check
from focus_check import born, pump, signal, spans, user, views
from replay import BIN, FF, HIDDEN, PROBE, ROOT

FPS = 60


def focus(hwnd):
    """Windows may refuse while a new window is still opening."""
    for left in range(9, -1, -1):
        try:
            return focus_check.focus(hwnd)
        except RuntimeError:
            if not left:
                raise
            pump(.2)


def tone(path, hertz):
    """A quiet tone, so the test can tell the sound sources apart."""
    with wave.open(str(path), 'wb') as out:
        out.setnchannels(1)
        out.setsampwidth(2)
        out.setframerate(48000)
        out.writeframes(b''.join(struct.pack('<h', int(500*math.sin(2*math.pi*hertz*i/48000)))
                                 for i in range(48000)))


def loudness(clip, hertz):
    """Level of one tone in each second of the Game track, in decibels."""
    raw = sp.check_output([FF, '-v', 'error', '-i', clip, '-map', '0:a:0', '-ac', '1', '-ar', '8000', '-f', 's16le', '-'],
                          creationflags=HIDDEN)
    data = struct.unpack(f'<{len(raw)//2}h', raw)
    result = []
    for at in range(0, len(data)-7999, 8000):
        a = b = 0
        for i, value in enumerate(data[at:at+8000]):
            a += value*math.cos(2*math.pi*hertz*i/8000)
            b += value*math.sin(2*math.pi*hertz*i/8000)
        result.append(round(20*math.log10(max(1e-3, math.hypot(a, b)/4000))))
    return result


def main():
    session = f'window-{time.time_ns()}'
    folder = ROOT/'runs'/session
    folder.mkdir(parents=True)
    app = Path(os.environ.get('VESPER_TEST_APP', ROOT/'target/release/Vesper.exe'))
    store = Path(tempfile.mkdtemp(prefix='Follow-', dir=ROOT/'runs'))
    previous = user.GetForegroundWindow()
    other = user.CreateWindowExW(0, 'STATIC', 'Vesper follow check', 0x10CF0000, 40, 40, 360, 120,
                                 None, None, None, None)
    env = dict(os.environ, VESPER_AUTO_SWITCH='1', VESPER_PROFILE=f'{FPS},25,60', VESPER_START='replay',
               VESPER_GAME_FIRST='0', VESPER_AUDIO='Game', VESPER_FRAMING='0,100,50,50', VESPER_CLIP_IMAGE='0',
               VESPER_CLIP_KEY=str(6 << 8 | 0x78), VESPER_APP=str(app), VESPER_NOTES=str(folder/'notes.jsonl'))
    env.pop('VESPER_CLIP_DIR', None)
    log, games, bridge = [], [], None
    # Plays all the time, from a program which is not a game.
    tone(folder/'pc.wav', 440)
    player = sp.Popen([sys.executable, '-c', 'import winsound,sys,time;'
                       'winsound.PlaySound(sys.argv[1], 0x20009); time.sleep(120)', str(folder/'pc.wav')],
                      creationflags=HIDDEN)

    def events():
        try:
            return (folder/'events').read_text().split('\n')
        except OSError:
            return []

    def expect(what, limit=4):
        start = time.monotonic()
        while not all(any(e == w or w.endswith(' ') and e.startswith(w) for e in events()) for w in what):
            if time.monotonic()-start > limit:
                raise RuntimeError(f'Not {what} after {limit} s: {events()}')
            pump(.02)
        log.append((what[0], round(time.monotonic()-start, 2)))

    def play(name):
        """Start a game the way a store would install it. It opens in front."""
        place = store/'steamapps/common'/name
        place.mkdir(parents=True)
        shutil.copy(BIN/'counter.exe', place/f'{name}.exe')
        game = sp.Popen([place/f'{name}.exe', '120', '60', place/'trace.csv', '--levels'], stdout=sp.PIPE,
                        text=True, creationflags=HIDDEN)
        games.append(game)
        hwnd = next(int(line.split('=')[1].split()[0]) for line in game.stdout if line.startswith('hwnd='))
        pump(.4)
        # Windows does not let one busy game hand its focus to another.
        focus(other)
        focus(hwnd)
        return game, hwnd

    try:
        focus(other)
        bridge = sp.Popen([sys.executable, '-B', ROOT/'lab/selected.py', session, '0', '0', '0',
                           '--owner', str(os.getpid())], env=env, cwd=ROOT, creationflags=HIDDEN,
                          stderr=(folder/'errors.txt').open('w'))
        expect(['armed', 'view-desktop'], 15)
        pump(4)
        one, first = play('FirstGame')
        expect(['view-game', f'game {first} {one.pid} {born(one.pid)}'])
        pump(4)
        focus(other)
        expect(['view-desktop'])
        pump(3)
        focus(first)
        expect(['view-game'])
        pump(3)
        two, second = play('SecondGame')
        expect([f'game {second} {two.pid} {born(two.pid)}', 'view-game'])
        pump(3)
        two.kill()
        expect(['game none', 'view-desktop'])
        focus(other)
        pump(4)
        # The first game is still open.
        focus(first)
        expect([f'game {first} {one.pid} {born(one.pid)}', 'view-game'])
        pump(2)
        signal(session, 'save')
        start = time.monotonic()
        while not events()[0].startswith('live 1 '):
            if time.monotonic()-start > 20:
                raise RuntimeError(f'No clip: {events()}')
            pump(.05)
        one.kill()
        expect(['game none', 'view-desktop'])
        if bridge.poll() is not None:
            raise RuntimeError('The session ended with the game')
        signal(session, 'stop')
        bridge.wait(timeout=20)
    finally:
        (folder/'stop').touch()
        if bridge and bridge.poll() is None:
            bridge.wait(timeout=20)
        for game in games:
            game.kill()
            game.wait()
        player.kill()
        user.DestroyWindow(focus_check.wt.HWND(other))
        if previous:
            user.SetForegroundWindow(focus_check.wt.HWND(previous))
        shutil.rmtree(store, ignore_errors=True)
    clip = next(folder.glob('Vesper-*.mp4'))
    try:
        frames = views(clip)
        sound = loudness(clip, 440)
        length = float(sp.check_output([PROBE, '-v', 'error', '-show_entries', 'format=duration', '-of', 'csv=p=0',
                                        clip], creationflags=HIDDEN))
    finally:
        clip.unlink()
    report = json.loads((folder/'replay.json').read_text())
    notes = [json.loads(line) for line in (folder/'notes.jsonl').read_text(encoding='utf-8').splitlines()]
    native = report['native']
    result = dict(views=log, spans=spans(frames), tone=sound, seconds=length, notes=notes,
                  reconnections=report['reconnections'],
                  **{k: native[k] for k in ('view_switches', 'switch_failures', 'slowest_switch_ms',
                                            'recovered_slots', 'repeated_frames', 'slots')})
    (folder/'follow.json').write_text(json.dumps(result, indent=2))
    print(json.dumps(result), folder, sep='\n')
    long = [name for name, count in spans(frames) if count >= FPS]  # Longer than the test's own hop between games.
    order = [n for i, n in enumerate(long) if not i or long[i-1] != n]
    # The PC is heard on the desktop at the start, never during the first game.
    audio = report['clips'][0]['audio']['Game']
    print(audio)
    assert audio['padded'] < 4800, audio
    heard = [i for i, level in enumerate(sound) if level > 20]
    assert not report['reconnections'] and not native['switch_failures']
    assert order == ['desktop', 'game', 'desktop', 'game', 'desktop', 'game'], order
    assert 0 in heard and 1 in heard and max(sound[7:16]) < 0, sound
    assert notes[0]['game'] == 'First Game'
    print('PASSED')


if __name__ == '__main__':
    main()
