"""What the open window costs on each page while a replay runs. About a minute.

Uses an empty profile of its own and records the desktop into memory only.

    python lab/window_cost.py [seconds for each page]
"""
import ctypes as ct
from ctypes import wintypes as wt
import json
import os
from pathlib import Path
import subprocess as sp
import sys
import tempfile
import threading
import time

from baseline import EXE, ROOT, family, usage, user, windows
from extras_check import wait

# Where the pages are in a new window, 1400 x 892 points.
PAGES = dict(Home=470, Library=575, Capture=695, Studio=830, Live=940)


def click(hwnd, x, y):
    area = wt.RECT()
    user.GetClientRect(wt.HWND(hwnd), ct.byref(area))
    place = int(y*area.bottom/892) << 16 | int(x*area.right/1400)
    for message, keys in ((0x200, 0), (0x201, 1), (0x202, 0), (0x200, 0)):
        # At once, because Windows says that the real pointer left the window.
        user.PostMessageW(wt.HWND(hwnd), message, keys, wt.LPARAM(place))
    time.sleep(.2)
    # Nothing under the pointer glows meanwhile.
    user.PostMessageW(wt.HWND(hwnd), 0x200, 0, wt.LPARAM(int(25*area.bottom/892) << 16 | int(300*area.right/1400)))


def noise(folder, over):
    """A quiet microphone, whose level never stands still."""
    step = 0
    while not over.wait(.25):
        step += 1
        try:
            (folder/'levels').write_text(f'0 {(step % 2)*3} 0 -2')
        except OSError:
            pass


def main():
    span = float(sys.argv[1]) if len(sys.argv) > 1 else 6
    with tempfile.TemporaryDirectory(prefix='Window-', dir=ROOT/'runs', ignore_cleanup_errors=True) as temp:
        out, over = Path(temp), threading.Event()
        settings, clips = out/'Vesper', out/'Clips'
        settings.mkdir()
        clips.mkdir()
        (settings/'clip-root.json').write_text(json.dumps(str(clips)))
        (settings/'advanced.json').write_text(json.dumps(dict(begin=True)))
        (settings/'capture-automation.json').write_text(json.dumps(dict(detect=True, follow=True)))
       
        (settings/'tour.txt').write_text('')
        # Ctrl+Alt+Shift+F10, because a running Vesper may have F8.
        (settings/'clip-key.txt').write_text(str(0x779))
        # Another look can be tried: a folder with settings to copy.
        for file in ('background.json', 'glass.json', 'ui-scale.txt', 'workspace.json', 'mix.json'):
            source = Path(os.environ.get('VESPER_LOOK', '.'))/file
            if source.is_file():
                (settings/file).write_bytes(source.read_bytes())
        env = {k: v for k, v in os.environ.items() if not k.startswith('VESPER_')} | dict(
            LOCALAPPDATA=str(out), VESPER_COUNT_DRAWS='1')
        app = sp.Popen([EXE, '--tray'], env=env, cwd=ROOT)
        try:
            wait(lambda: 'wgc.exe' in family(app.pid).values(), 20, 'replay')
            sp.run([EXE], env=env, cwd=ROOT, timeout=10)
            prop = lambda h: user.GetPropW(wt.HWND(h), 'VesperDemoDraws') or 0
            # Versions up to 0.9.3 do not count. Then only the load is measured.
            def titled(h):
                name = ct.create_unicode_buffer(20)
                user.GetWindowTextW(wt.HWND(h), name, 20)
                return name.value == 'Vesper'
            hwnd = wait(lambda: next((h for h in windows(family(app.pid)) if titled(h)), None), 20, 'window')
            pid = wt.DWORD()
            user.GetWindowThreadProcessId(wt.HWND(hwnd), ct.byref(pid))
            session = max((ROOT/'runs').glob('window-*'), key=lambda p: p.stat().st_mtime)
            wait(lambda: 'armed' in (session/'events').read_text().split(), 20, 'recording')
            threading.Thread(target=noise, args=(session, over), daemon=True).start()
            for number, (name, x) in enumerate(PAGES.items()):
                click(hwnd, x, 60)
                time.sleep(3)
                page = user.GetPropW(wt.HWND(hwnd), 'VesperPage') or 0
                assert not prop(hwnd) or page == number+1, (name, page)
                (cpu, _), draws, start = usage(pid.value), prop(hwnd), time.monotonic()
                time.sleep(span)
                took = time.monotonic()-start
                now, memory = usage(pid.value)
                rate = (prop(hwnd)-draws)/took
                if os.environ.get('VESPER_SHOT'):
                    sp.run([sys.executable, os.environ['VESPER_SHOT'], hex(hwnd), str(ROOT/'runs'/f'cost-{name}.png')])
                # The same while the pointer moves, which draws every frame.
                area = wt.RECT()
                user.GetClientRect(wt.HWND(hwnd), ct.byref(area))
                first, before, start = usage(pid.value)[0], prop(hwnd), time.monotonic()
                while time.monotonic()-start < 3:
                    x = int((.2+.1*((time.monotonic()-start) % 1))*area.right)
                    user.PostMessageW(wt.HWND(hwnd), 0x200, 0, wt.LPARAM(int(.03*area.bottom) << 16 | x))
                    time.sleep(.004)
                each = (usage(pid.value)[0]-first)/max(1, prop(hwnd)-before)*1000
                print(f'{name:8} {rate:6.1f} draws a second  {(now-cpu)/took*100:5.2f}% of a core  {memory:4.0f} MB  {each:4.1f} ms a draw', flush=True)
        finally:
            over.set()
            for pid in family(app.pid):
                sp.run(['taskkill', '/F', '/PID', str(pid)], capture_output=True)


if __name__ == '__main__':
    main()
