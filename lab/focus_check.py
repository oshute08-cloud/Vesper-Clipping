"""Alt-tab a synthetic game during one replay session and inspect the saved clip.

Runs for about 35 seconds and briefly takes focus. The clip shows the desktop,
so it is deleted after a few pixels have been sampled. Needs NVENC.
"""
import ctypes as ct
from ctypes import wintypes as wt
import json
import os
import re
import subprocess as sp
import time

from replay import BIN, FF, HIDDEN, ROOT

SESSION = [BIN/'Vesper.exe', '--work', 'session']

user, kernel = ct.WinDLL('user32'), ct.WinDLL('kernel32')
user.GetForegroundWindow.restype = wt.HWND
user.CreateWindowExW.restype = wt.HWND
kernel.OpenProcess.restype = wt.HANDLE
kernel.OpenEventW.restype = wt.HANDLE
FPS = 60


def pump(seconds):
    """Keep our own window responsive while waiting."""
    until = time.monotonic()+seconds
    message = wt.MSG()
    while time.monotonic() < until:
        while user.PeekMessageW(ct.byref(message), None, 0, 0, 1):
            user.DispatchMessageW(ct.byref(message))
        time.sleep(.01)


def focus(hwnd):
    """Join the foreground thread's input queue so Windows allows the change."""
    mine = kernel.GetCurrentThreadId()
    front = user.GetWindowThreadProcessId(wt.HWND(user.GetForegroundWindow()), None)
    joined = front and front != mine and user.AttachThreadInput(mine, front, True)
    user.SetForegroundWindow(wt.HWND(hwnd))
    if joined:
        user.AttachThreadInput(mine, front, False)
    pump(.1)
    if user.GetForegroundWindow() != hwnd:
        raise RuntimeError('Windows refused the focus change. Leave the PC idle and retry.')


def born(pid):
    handle = wt.HANDLE(kernel.OpenProcess(0x1000, False, pid))
    times = [wt.FILETIME() for _ in range(4)]
    if not kernel.GetProcessTimes(handle, *map(ct.byref, times)):
        raise ct.WinError()
    kernel.CloseHandle(handle)
    return times[0].dwHighDateTime << 32 | times[0].dwLowDateTime


def signal(session, action):
    handle = kernel.OpenEventW(2, False, f'Local\\Vesper-{session}-{action}')
    if not handle:
        raise RuntimeError(f'No {action} event')
    kernel.SetEvent(wt.HANDLE(handle))
    kernel.CloseHandle(wt.HANDLE(handle))


def views(clip):
    """Classify each frame from the counter's swatch row, scaled to 96 columns."""
    raw = sp.check_output([FF, '-v', 'error', '-i', clip, '-vf',
                           'crop=1920:20:0:260,scale=96:1:flags=area,format=rgb24',
                           '-f', 'rawvideo', '-'], creationflags=HIDDEN)
    result = []
    for at in range(0, len(raw), 288):
        row = raw[at:at+288]
        patch = [row[3*x:3*x+3] for x in (8, 24, 40, 88)]
        red, green, blue, white = patch
        full = (red[0] > 180 and red[1] < 70 and green[1] > 180 and green[0] < 70
                and blue[2] > 180 and blue[0] < 70 and min(white) > 200)
        result.append('game' if full else 'desktop')
    return result


def spans(frames):
    found = []
    for name in frames:
        if found and found[-1][0] == name:
            found[-1][1] += 1
        else:
            found.append([name, 1])
    return found


def main():
    session = f'window-{time.time_ns()}'
    folder = ROOT/'runs'/session
    folder.mkdir(parents=True)
    previous = user.GetForegroundWindow()
    other = user.CreateWindowExW(0, 'STATIC', 'Vesper focus check', 0x10CF0000, 40, 40, 360, 120,
                                 None, None, None, None)
    env = dict(os.environ, VESPER_AUTO_SWITCH='1', VESPER_PROFILE=f'{FPS},25,60', VESPER_START='replay',
               VESPER_GAME_FIRST='0', VESPER_AUDIO='', VESPER_FRAMING='0,100,50,50', VESPER_CLIP_IMAGE='0',
               VESPER_CLIP_KEY=str(6 << 8 | 0x78))
    env.pop('VESPER_CLIP_DIR', None)
    log = []
    bridge = None

    def events():
        try:
            return (folder/'events').read_text().split('\n')
        except OSError:
            return []

    def expect(view, limit=2.5):
        start = time.monotonic()
        while f'view-{view}' not in events():
            if time.monotonic()-start > limit:
                raise RuntimeError(f'No {view} view after {limit} s: {events()}')
            pump(.02)
        log.append((view, round(time.monotonic()-start, 2)))

    with sp.Popen([BIN/'counter.exe', '120', '40', folder/'trace.csv', '--levels'], stdout=sp.PIPE,
                  text=True, creationflags=HIDDEN) as counter:
        try:
            game = next(int(m[1]) for line in counter.stdout if (m := re.match(r'hwnd=(\d+)', line)))
            pump(.5)
            focus(other)
            bridge = sp.Popen([*SESSION, session, str(game), str(counter.pid),
                               str(born(counter.pid)), '--owner', str(os.getpid())], env=env, cwd=ROOT,
                              creationflags=HIDDEN, stderr=(folder/'errors.txt').open('w'))
            start = time.monotonic()
            while 'armed' not in events():
                if bridge.poll() is not None or time.monotonic()-start > 15:
                    raise RuntimeError(f'Did not start: {events()}')
                pump(.05)
            expect('desktop')
            pump(1)
            for _ in range(2):
                focus(game); expect('game'); pump(2)
                focus(other); expect('desktop'); pump(2)
            focus(game); expect('game')
            # An odd size takes the padded conversion path.
            user.SetWindowPos(wt.HWND(game), None, 0, 0, 1601, 901, 0x14); pump(1.5)
            user.SetWindowPos(wt.HWND(game), None, 0, 0, 2240, 1260, 0x14); pump(1.5)
            # Exclusive fullscreen games minimise. The desktop may then be still.
            user.ShowWindow(wt.HWND(game), 6); expect('desktop'); pump(3)
            user.ShowWindow(wt.HWND(game), 9); focus(game); expect('game'); pump(1.5)
            signal(session, 'save')
            start = time.monotonic()
            while not any(e.startswith('ready ') for e in events()):
                if time.monotonic()-start > 15:
                    raise RuntimeError(f'No clip: {events()}')
                pump(.05)
            signal(session, 'stop')
            bridge.wait(timeout=20)
        finally:
            (folder/'stop').touch()
            if bridge and bridge.poll() is None:
                bridge.wait(timeout=20)
            counter.kill()
            user.DestroyWindow(wt.HWND(other))
            if previous:
                user.SetForegroundWindow(wt.HWND(previous))
    clip = next(folder.glob('Vesper-*.mp4'))
    try:
        frames = views(clip)
    finally:
        clip.unlink()
    report = json.loads((folder/'replay.json').read_text())
    native = report['native']
    result = dict(views=log, spans=spans(frames), frames=len(frames), clip=report['clips'][0]['frames']
                  if 'frames' in report['clips'][0] else None, reconnections=report['reconnections'],
                  **{k: native[k] for k in ('view_switches', 'switch_failures', 'slowest_switch_ms',
                                            'recovered_slots', 'repeated_frames', 'slots')})
    (folder/'focus.json').write_text(json.dumps(result, indent=2))
    print(json.dumps(result), folder, sep='\n')
    long = [name for name, count in spans(frames) if count >= FPS//2]
    wanted = ['desktop', 'game']*4
    if report['reconnections'] or native['switch_failures'] or [
            n for i, n in enumerate(long) if not i or long[i-1] != n] != wanted:
        raise SystemExit('FAILED')
    print('PASSED')


if __name__ == '__main__':
    main()
