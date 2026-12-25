"""Stream a test window to a receiver on this computer while clips are saved.

Nothing leaves the PC. The window shows motion and plays no sound. The check
connects, stops the receiver, brings it back, hides the picture, and then
compares what arrived with what the clips contain.
"""
import ctypes as ct
from ctypes import wintypes as wt
import json
import os
from pathlib import Path
import re
import socket
import subprocess as sp
import sys
import tempfile
import time

from focus_check import BIN, HIDDEN, born, signal
from live_stream import FFMPEG
from replay import PROBE

ROOT = Path(__file__).resolve().parent.parent
KEY = 'live_test:with\\odd=characters&x'
TARGET = 'Vesper/live/custom'


class Credential(ct.Structure):
    _fields_ = [('flags', wt.DWORD), ('type', wt.DWORD), ('name', wt.LPWSTR), ('comment', wt.LPWSTR),
                ('written', wt.FILETIME), ('size', wt.DWORD), ('blob', ct.c_char_p), ('persist', wt.DWORD),
                ('count', wt.DWORD), ('attributes', ct.c_void_p), ('alias', wt.LPWSTR), ('user', wt.LPWSTR)]


def wait(check, seconds, what):
    until = time.monotonic()+seconds
    while time.monotonic() < until:
        value = check()
        if value:
            return value
        time.sleep(.05)
    raise SystemExit(f'FAILED: no {what}')


def probe(path):
    return json.loads(sp.check_output([PROBE, '-v', 'error', '-count_packets', '-show_streams', '-of', 'json', path],
                                      creationflags=HIDDEN))['streams']


def brightness(path, at):
    data = sp.check_output([FFMPEG, '-v', 'error', '-ss', str(at), '-i', path, '-frames:v', '1', '-vf',
                            'scale=16:9:flags=area,format=gray', '-f', 'rawvideo', 'pipe:1'], creationflags=HIDDEN)
    return sum(data)/max(1, len(data))


def main():
    api = ct.WinDLL('advapi32', use_last_error=True)
    old = ct.c_void_p()
    if api.CredReadW(TARGET, 1, 0, ct.byref(old)):
        raise SystemExit('A real custom key is saved on this PC. This check does not touch it.')
    with socket.socket() as probe_socket:
        probe_socket.bind(('127.0.0.1', 0))
        port = probe_socket.getsockname()[1]
    out = Path(tempfile.mkdtemp(prefix='Live-', dir=ROOT/'runs'))
    session = ROOT/'runs'/f'window-{time.time_ns()}'
    session.mkdir()
    counter = sp.Popen([BIN/'counter.exe', '120', '110', out/'trace.csv', '--levels'], stdout=sp.PIPE,
                       text=True, creationflags=HIDDEN)
    worker = receiver = None

    def listen(name):
        # Listening on the loopback address needs no firewall rule.
        return sp.Popen([FFMPEG, '-v', 'verbose', '-y', '-listen', '1', '-i', f'rtmp://127.0.0.1:{port}/live/x',
                         '-c', 'copy', '-flush_packets', '1', out/name], stdin=sp.PIPE, creationflags=HIDDEN,
                        stderr=(out/(name+'.txt')).open('w'))

    def ask(**values):
        wish = dict(on=True, start=1, service='custom', server=f'rtmp://127.0.0.1:{port}/live', kilobits=6000,
                    routes={}, scene=dict(game=True, mode=1)) | values
        (session/'air.new2').write_text(json.dumps(wish))
        (session/'air.new2').replace(session/'air.json')

    def air():
        try:
            return json.loads((session/'air.state').read_text())
        except (OSError, ValueError):
            return {}
    data = KEY.encode()
    credential = Credential(type=1, name=TARGET, size=len(data), blob=data, persist=1, user='Vesper check')
    if not api.CredWriteW(ct.byref(credential), 0):
        raise ct.WinError(ct.get_last_error())
    try:
        hwnd = next(int(m[1]) for line in counter.stdout if (m := re.match(r'hwnd=(\d+)', line)))
        env = dict(os.environ, VESPER_CLIP_DIR=str(out), VESPER_PROFILE='120,40,30', VESPER_AUDIO='none',
                   VESPER_CLIP_KEY=str(0x779), VESPER_CLIP_IMAGE='0', VESPER_LIMIT='0', VESPER_START='replay')
        worker = sp.Popen([sys.executable, '-B', ROOT/'lab/selected.py', session.name, str(hwnd), str(counter.pid),
                           str(born(counter.pid)), '--owner', str(os.getpid())], env=env, cwd=ROOT, creationflags=HIDDEN)
        events = lambda: (session/'events').read_text() if (session/'events').exists() else ''
        wait(lambda: 'armed' in events(), 20, 'capture')
        receiver = listen('first.flv')
        time.sleep(1)
        ask()
        wait(lambda: air().get('state') == 'live', 15, 'live state')
        print('Live', air())
        commands = sp.check_output(['powershell', '-NoProfile', '-Command',
                                    'Get-CimInstance Win32_Process | % CommandLine'], creationflags=HIDDEN)
        assert b'odd=' not in commands, 'The key is on a command line'
        time.sleep(6)
        signal(session.name, 'save')
        wait(lambda: 'live 1 ' in events(), 15, 'clip while live')
        receiver.kill()
        receiver.wait()
        wait(lambda: air().get('state') == 'reconnecting', 20, 'lost connection')
        signal(session.name, 'save')
        wait(lambda: 'live 2 ' in events(), 15, 'clip while disconnected')
        receiver = listen('second.flv')
        wait(lambda: air().get('state') == 'live', 25, 'new connection')
        print('Again', air())
        time.sleep(4)
        ask(hide=True)
        wait(lambda: air().get('view') == 'hidden', 3, 'hidden picture')
        time.sleep(4)
        signal(session.name, 'save')
        wait(lambda: 'live 3 ' in events(), 15, 'clip while hidden')
        ask(on=False)
        final = wait(lambda: air().get('state') == 'ended' and air(), 12, 'end')
        print('Ended', final)
        receiver.wait(10)
        first, second = probe(out/'first.flv'), probe(out/'second.flv')
        for streams in (first, second):
            print([(s['codec_name'], s.get('width'), s.get('r_frame_rate'), s['nb_read_packets']) for s in streams])
            assert {s['codec_name'] for s in streams} == {'h264', 'aac'}
        clips = sorted(out.glob('Vesper-*.mp4'))
        assert len(clips) == 3
        # The game in the clip is bright. Viewers saw the dark card.
        hidden = float(second[0].get('duration') or 0) or int(second[0]['nb_read_packets'])/60
        stream, clip = brightness(out/'second.flv', max(0, hidden-1)), brightness(clips[-1], 2)
        print(f'Hidden stream {stream:.0f}, clip {clip:.0f}')
        assert stream < 30 < clip
        logs = ''.join(p.read_text(errors='ignore') for p in session.iterdir() if p.is_file())
        assert 'odd=' not in logs, 'The key is in a session file'
        assert 'odd=characters&x' in (out/'first.flv.txt').read_text(), 'The key changed on its way'
        assert final['repeated'] < 30, final
        print('PASSED', out)
    finally:
        api.CredDeleteW(TARGET, 1, 0)
        (session/'stop').touch()
        if worker:
            try:
                worker.wait(25)
            except sp.TimeoutExpired:
                worker.kill()
        for child in (receiver, counter):
            if child and child.poll() is None:
                child.kill()


if __name__ == '__main__':
    main()
