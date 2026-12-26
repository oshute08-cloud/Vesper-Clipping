"""Measures what Vesper costs, the same way every time. About two minutes.

Startup and idle use an empty profile, recording uses a test window at 240 fps,
and clips are made up. Nothing of the user's is read or changed. The window
opens on the desktop, so leave the PC alone meanwhile. Results go to
runs/baseline-<name>.json, and a second name is compared with the first.

    python lab/baseline.py before
    python lab/baseline.py after before
"""
import ctypes as ct
from ctypes import wintypes as wt
import json
import os
from pathlib import Path
import re
import subprocess as sp
import sys
import tempfile
import time

from cost_check import family, usage
from extras_check import wait
from focus_check import BIN, HIDDEN, SESSION, born
from live_check import signal
from replay import FF, PROBE, ROOT

EXE = BIN/'Vesper.exe'
user = ct.WinDLL('user32')
user.GetPropW.restype = ct.c_void_p


def windows(pids):
    found = []

    @ct.WINFUNCTYPE(wt.BOOL, wt.HWND, wt.LPARAM)
    def each(hwnd, _):
        pid = wt.DWORD()
        user.GetWindowThreadProcessId(wt.HWND(hwnd), ct.byref(pid))
        if pid.value in pids and user.IsWindowVisible(wt.HWND(hwnd)):
            found.append(hwnd)
        return True
    user.EnumWindows(each, 0)
    return found


def costs(root, seconds):
    """CPU in percent of one core, and private megabytes, of a whole family."""
    before = {pid: usage(pid)[0] for pid in family(root)}
    start = time.monotonic()
    time.sleep(seconds)
    took, cpu, memory = time.monotonic()-start, 0, 0
    for pid in family(root):
        used, private = usage(pid)
        cpu += (used-before.get(pid, used))/took*100
        memory += private
    return round(cpu, 2), round(memory)


def startup(out):
    """From start to the first picture, and what an open window costs."""
    (out/'Vesper').mkdir()
    (out/'Vesper/tour.txt').write_text('')
    (out/'Vesper/clip-root.json').write_text(json.dumps(str(out)))
    env = {k: v for k, v in os.environ.items() if not k.startswith('VESPER_')} | dict(
        LOCALAPPDATA=str(out), VESPER_COUNT_DRAWS='1')
    times, idle = [], None
    for run in range(3):
        start = time.monotonic()
        app = sp.Popen([EXE], env=env, cwd=ROOT)
        try:
            draws = lambda: max([user.GetPropW(wt.HWND(h), 'VesperDemoDraws') or 0 for h in windows(family(app.pid))] or [0])
            wait(draws, 20, 'window')
            times.append(time.monotonic()-start)
            if run == 2:
                time.sleep(4)
                idle = costs(app.pid, 8)
        finally:
            for pid in family(app.pid):
                sp.run(['taskkill', '/F', '/PID', str(pid)], capture_output=True)
    return dict(startup_s=round(min(times), 2), window_cpu=idle[0], window_mb=idle[1])


def load(seconds, engine):
    """The graphics card's load by one process, where nvidia-smi knows it."""
    try:
        rows = sp.run(['nvidia-smi', 'pmon', '-c', str(seconds), '-s', 'u'], capture_output=True, text=True,
                      creationflags=HIDDEN, timeout=seconds+20).stdout.splitlines()
    except (OSError, sp.TimeoutExpired):
        return None
    sm, enc = [], []
    for row in rows:
        part = row.split()
        if len(part) > 6 and part[1] == str(engine):
            sm.append(0 if part[3] == '-' else int(part[3]))
            enc.append(0 if part[5] == '-' else int(part[5]))
    return (round(sum(sm)/len(sm), 1), round(sum(enc)/len(enc), 1)) if sm else None


def recording(out):
    """One replay session at 1080p120 and 40 Mbps over a window at 240 fps."""
    session = ROOT/'runs'/f'window-{time.time_ns()}'
    session.mkdir()
    counter = sp.Popen([BIN/'counter.exe', '240', '60', out/'trace.csv', '--levels'], stdout=sp.PIPE, text=True,
                       creationflags=HIDDEN)
    worker = None
    log = lambda: (session/'events').read_text() if (session/'events').exists() else ''
    try:
        hwnd = next(int(m[1]) for line in counter.stdout if (m := re.match(r'hwnd=(\d+)', line)))
        env = dict(os.environ, VESPER_CLIP_DIR=str(out), VESPER_PROFILE='120,40,60', VESPER_AUDIO='none',
                   VESPER_CLIP_KEY=str(0x779), VESPER_CLIP_IMAGE='0', VESPER_LIMIT='0', VESPER_START='replay')
        start = time.monotonic()
        worker = sp.Popen([*SESSION, session.name, str(hwnd), str(counter.pid), str(born(counter.pid)), '--owner',
                           str(os.getpid())], env=env, cwd=ROOT, creationflags=HIDDEN)
        wait(lambda: 'armed' in log(), 20, 'capture')
        armed = time.monotonic()-start
        time.sleep(12)
        cpu, memory = costs(worker.pid, 12)
        engine = next(pid for pid, exe in family(worker.pid).items() if exe == 'wgc.exe')
        card = load(8, engine)
        old = set(out.glob('Vesper-*.mp4'))
        start = time.monotonic()
        signal(session.name, 'save')
        clip = wait(lambda: set(out.glob('Vesper-*.mp4'))-old, 30, 'clip').pop()
        saved = time.monotonic()-start
        (session/'stop').touch()
        signal(session.name, 'stop')
        worker.wait(20)
        native = json.loads((session/'replay.json').read_text())['native']
        return clip, dict(armed_s=round(armed, 2), record_cpu=cpu, record_mb=memory, record_gpu=card and card[0],
                          record_encoder=card and card[1], save_s=round(saved, 2), slots=native['slots'],
                          repeated=native['repeated_frames'], recovered=native['recovered_slots'],
                          starved=native['encoder']['starved'])
    finally:
        for child in (worker, counter):
            if child and child.poll() is None:
                for pid in family(child.pid):
                    sp.run(['taskkill', '/F', '/PID', str(pid)], capture_output=True)


def job(name, wish):
    start = time.monotonic()
    child = sp.Popen([EXE, '--work', name], stdin=sp.PIPE, stdout=sp.PIPE, creationflags=HIDDEN)
    child.stdin.write(json.dumps(wish).encode()+b'\n')
    child.stdin.flush()
    child.stdout.read()
    code = child.wait(120)
    assert code == 0, (name, code)
    return round(time.monotonic()-start, 2)


def studio(out):
    """Adding and exporting made up clips of 30 seconds."""
    def make(path, args, sounds):
        names = [x for i, n in enumerate(sounds) for x in (f'-metadata:s:a:{i}', f'handler_name={n}')]
        tones = [x for i in range(len(sounds)) for x in ('-f', 'lavfi', '-i', f'sine={220*(i+1)}:r=48000:d=30')]
        maps = [x for i in range(len(sounds)) for x in ('-map', f'{i+1}:a')]
        kinds = [x for i, n in enumerate(sounds) for x in (f'-ac:a:{i}', '1' if n == 'Mic' else '2')]
        sp.run([FF, '-v', 'error', '-y', '-f', 'lavfi', '-i', 'testsrc2=s=1920x1080:r=120:d=30', *tones, '-map', '0:v',
                *maps, *kinds, '-c:v', 'h264_nvenc', '-b:v', '40M', *args, '-c:a', 'aac', *names, path], check=True,
               creationflags=HIDDEN)
    plain = ['-bf', '0', '-g', '120', '-profile:v', 'high', '-pix_fmt', 'yuv420p', '-video_track_timescale', '120000']
    one, two, odd = out/'Vesper-1-1.mp4', out/'Vesper-1-2.mp4', out/'Replay.mp4'
    for path in (one, two):
        make(path, plain, ['Mix', 'Game', 'Mic'])
    make(odd, ['-bf', '2', '-g', '240', '-pix_fmt', 'yuvj420p', '-color_range', 'pc'], ['SoundHandler'])
    frames = int(sp.check_output([PROBE, '-v', 'error', '-select_streams', 'v', '-show_entries', 'stream=nb_frames', '-of',
                                  'csv=p=0', one], text=True))
    add = lambda name, nexts: job('append', dict(first=str(one), next=[str(p) for p in nexts], target=str(out/name)))
    sounds = [dict(name=n, muted=False, level=100) for n in ('Game', 'Mic')]
    order = dict(source=str(one), folder=str(out), bytes=one.stat().st_size, title='', fps=120, frames=frames,
                 spans=[[7, 1207]], copy=False, sounds=sounds, parts=[])
    return dict(add_vesper_s=add('a.mp4', [two]), add_foreign_s=add('b.mp4', [odd]), cut_10s_s=job('export', order),
                share_10s_s=job('export', order | dict(look=dict(blur=100))),
                share_4k_s=job('export', order | dict(look=dict(height=2160))))


def window():
    """What the open window adds to a replay, see window_cost.py."""
    text = sp.run([sys.executable, ROOT/'lab/window_cost.py', '6'], capture_output=True, text=True).stdout
    found = re.findall(r'(\w+) +[\d.]+ draws a second +([\d.]+)%', text)
    assert len(found) == 5, text
    return dict(window_replay_cpu=round(sum(float(v) for _, v in found)/5, 2))


def main():
    name = sys.argv[1]
    if not re.fullmatch(r'[\w.-]+', name):
        raise SystemExit('A name of letters and digits')
    with tempfile.TemporaryDirectory(prefix='Baseline-', dir=ROOT/'runs', ignore_cleanup_errors=True) as temp:
        out = Path(temp)
        found = startup(out)
        found |= recording(out)[1]
        found |= studio(out)
        found |= window()
    file = ROOT/'runs'/f'baseline-{name}.json'
    file.write_text(json.dumps(found, indent=1))
    old = json.loads((ROOT/'runs'/f'baseline-{sys.argv[2]}.json').read_text()) if len(sys.argv) > 2 else {}
    for key, value in found.items():
        print(f'{key:16} {value!s:>10}'+(f'   was {old[key]}' if key in old else ''))


if __name__ == '__main__':
    main()
