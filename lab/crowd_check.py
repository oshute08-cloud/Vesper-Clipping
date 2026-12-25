"""Check which programs the Game and Media routes hear with no game open.

Four copies of a small player, named like real programs, each play their own
quiet tone. Nothing is saved.
"""
import ctypes as ct
import math
import os
from pathlib import Path
import shutil
import struct
import subprocess as sp
import sys
import tempfile
import threading
import time
import wave

from replay import BIN, HIDDEN, ROOT
from sound import RATE, Track

TONES = {'Spotify': 500, 'SomeTool': 900, 'Discord': 1300, 'chrome': 1700}


def level(pcm, hertz):
    data = struct.unpack(f'<{len(pcm)//2}h', pcm)[::2]
    a = sum(v*math.cos(2*math.pi*hertz*i/RATE) for i, v in enumerate(data))
    b = sum(v*math.sin(2*math.pi*hertz*i/RATE) for i, v in enumerate(data))
    return round(20*math.log10(max(1e-3, 2*math.hypot(a, b)/len(data))))


def main():
    folder = Path(tempfile.mkdtemp(prefix='Crowd-', dir=ROOT/'runs'))
    base = Path(sys.base_prefix)
    children = []
    now, freq = ct.c_int64(), ct.c_int64()
    ct.windll.kernel32.QueryPerformanceFrequency(ct.byref(freq))
    try:
        # Programs started by the session itself are never heard. The players
        # below are ours, so another process stands in for the session.
        session = sp.Popen([sys.executable, '-c', 'import time; time.sleep(60)'], creationflags=HIDDEN)
        children.append(session)
        tracks = {}
        for name in ('Game', 'Media'):
            child = sp.Popen([BIN/'audio.exe', name, '0', '0', str(session.pid), str(session.pid)],
                             stdout=sp.PIPE, stdin=sp.DEVNULL, creationflags=HIDDEN)
            children.append(child)
            track = tracks[name] = Track(name, 30)
            threading.Thread(target=track.read, args=(child,), daemon=True).start()
        time.sleep(1)
        for name, hertz in TONES.items():
            place = folder/name
            place.mkdir()
            for file in ('python.exe', 'python3.dll', 'python312.dll', 'vcruntime140.dll'):
                if (base/file).exists():
                    shutil.copy(base/file, place/(f'{name}.exe' if file == 'python.exe' else file))
            with wave.open(str(place/'tone.wav'), 'wb') as out:
                out.setnchannels(1)
                out.setsampwidth(2)
                out.setframerate(RATE)
                out.writeframes(b''.join(struct.pack('<h', int(400*math.sin(2*math.pi*hertz*i/RATE)))
                                         for i in range(RATE)))
            children.append(sp.Popen([place/f'{name}.exe', '-c', 'import winsound,sys,time;'
                                      'winsound.PlaySound(sys.argv[1], 0x20009); time.sleep(60)', str(place/'tone.wav')],
                                     env=dict(os.environ, PYTHONHOME=str(base)), creationflags=HIDDEN))
        time.sleep(4)
        ct.windll.kernel32.QueryPerformanceCounter(ct.byref(now))
        start = now.value*RATE//freq.value-RATE*3//2
        heard = {}
        for name, track in tracks.items():
            pcm, missing = track.cut(start, RATE)
            heard[name] = {who: level(pcm, hertz) for who, hertz in TONES.items()}
            print(name, heard[name], 'missing', missing, 'live', track.live)
            assert not missing and track.live
    finally:
        for child in children:
            child.kill()
            child.wait()
        time.sleep(.3)
        shutil.rmtree(folder, ignore_errors=True)
    for name, mine in (('Game', {'SomeTool'}), ('Media', {'Spotify', 'chrome'})):
        for who, value in heard[name].items():
            assert value > 30 if who in mine else value < 12, (name, who, value)
    print('PASSED')


if __name__ == '__main__':
    main()
