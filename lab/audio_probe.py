"""Manual desktop test. Capture only our own quiet, short synthetic render process."""
import ctypes as ct
import math
import os
import subprocess as sp

from replay import BIN, FF, HIDDEN
from sound import Audio


def main():
    os.environ['VESPER_AUDIO'] = 'Game'
    audio = Audio()
    with sp.Popen([FF.with_name('ffplay.exe'), '-v', 'error', '-nodisp', '-autoexit',
                   '-f', 'lavfi', '-i', 'sine=frequency=600:sample_rate=48000:duration=3,volume=0.01'],
                  creationflags=HIDDEN, stdin=sp.DEVNULL) as render:
        times = (ct.c_uint64*4)()
        if not ct.windll.kernel32.GetProcessTimes(ct.c_void_p(int(render._handle)), *(
                ct.byref(times, n*8) for n in range(4))):
            raise ct.WinError()
        try:
            audio.start(BIN/'audio.exe', render.pid, times[0], render.pid)
            if render.wait(timeout=12):
                raise RuntimeError('Render failed')
        finally:
            audio.close()
    track, = audio.tracks
    if not track.opened:
        raise RuntimeError('Loopback did not start')
    pcm, padded = track.cut(track.end-48000, 48000)
    samples = memoryview(pcm).cast('h')[::2]
    def magnitude(hz):
        phase = math.tau*hz/48000
        return abs(sum(s*complex(math.cos(phase*i), math.sin(phase*i))
                       for i,s in enumerate(samples)))/24000
    tone, control = magnitude(600), magnitude(900)
    print(f'600Hz={tone:.2f} control={control:.2f} padded={padded} rejected={track.missing}')
    if tone < 1 or tone <= control*5:
        raise RuntimeError('Test signal missing')


if __name__ == '__main__':
    main()
