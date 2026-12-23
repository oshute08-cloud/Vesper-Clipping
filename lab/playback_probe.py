"""Windows desktop regression check. Measure only the test player's quiet tones."""
import ctypes as ct
import math
import os
from pathlib import Path
import struct
import subprocess as sp
import sys
import tempfile

from replay import BIN, FF, HIDDEN
from sound import Audio, inputs

TONES = {'Game': 440, 'Mic': 880, 'Discord': 1320}


def fixture(path, names):
    def signal(hz):
        return bytearray().join(struct.pack('<hh', *([round(40*math.sin(math.tau*hz*i/48000))]*2))
                        for i in range(48000))*14
    with inputs({name: signal(TONES[name]) for name in names}) as (args, maps, _):
        sp.run([FF, '-v', 'error', '-f', 'lavfi', '-i', 'color=s=640x360:d=14',
                *args, '-map', '0:v', *maps, '-c:v', 'libx264', '-preset', 'ultrafast',
                path], creationflags=HIDDEN, check=True, timeout=20)


def measure(track):
    pcm, _ = track.cut(track.end-24000, 24000)
    samples = memoryview(pcm).cast('h')[::2]
    def magnitude(hz):
        phase = math.tau*hz/48000
        return abs(sum(s*complex(math.cos(phase*i), math.sin(phase*i))
                       for i, s in enumerate(samples)))/12000
    return {name: round(magnitude(hz), 2) for name, hz in TONES.items()}


def check(binary, path, names):
    fixture(path, names)
    audio = Audio()
    labels = []
    valid = True
    env = dict(os.environ, VESPER_PLAYER_TEST=str(path), VESPER_TONE_TEST='1')
    with sp.Popen([binary, 'desktop_playback', '--ignored', '--nocapture'], env=env,
                  creationflags=HIDDEN, stdout=sp.PIPE, text=True) as player:
        times = (ct.c_uint64*4)()
        if not ct.windll.kernel32.GetProcessTimes(ct.c_void_p(int(player._handle)), *(
                ct.byref(times, n*8) for n in range(4))):
            raise ct.WinError()
        try:
            audio.start(BIN/'audio.exe', player.pid, times[0], player.pid)
            for line in player.stdout:
                if 'SIGNAL ' in line:
                    label = line.split('SIGNAL ')[1].strip()
                    labels.append(label)
                    levels = measure(audio.tracks[0])
                    print(label, levels, flush=True)
                    expected = set(names) if label == 'Mix' else {label}
                    valid &= {k for k, v in levels.items() if v > 2} == expected
            player.wait(timeout=10)
        finally:
            audio.close()
    return not player.returncode and valid and labels == ['Mix', *names, 'Mix']


if __name__ == '__main__':
    os.environ['VESPER_AUDIO'] = 'Game'
    with tempfile.TemporaryDirectory() as temp:
        results = [check(sys.argv[1], Path(temp)/f'{i}.mp4', names)
                   for i, names in enumerate([('Game', 'Mic'), tuple(TONES), ('Game', 'Discord')])]
    if not all(results):
        raise SystemExit('Playback routing failed')
