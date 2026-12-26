"""Records a window at each resolution. The size of the clip, whether lines of
one pixel survive, and what it cost. About a minute, takes no focus.

    python -B lab/size_check.py
"""
import subprocess as sp
import threading
import time

import upright_check as uc
from replay import HIDDEN


def encoder(done, seen):
    while not done.wait(.4):
        out = sp.check_output(['nvidia-smi', '--query-gpu=utilization.encoder,utilization.gpu,clocks.video', '--format=csv,noheader,nounits'],
                              text=True, creationflags=HIDDEN)
        seen.append([int(v) for v in out.split(',')])


def main():
    #        window       chosen  wanted size    fps
    tests = [((2560, 1440), 720, (1280, 720), 120), ((2560, 1440), 1080, (1920, 1080), 120), ((2560, 1440), 1440, (2560, 1440), 120),
             ((2560, 1440), 2160, (2560, 1440), 60), ((1920, 1080), 1440, (1920, 1080), 120), ((3840, 2160), 2160, (3840, 2160), 60),
             ((3840, 2160), 2160, (3840, 2160), 120), ((1440, 2560), 1440, (1440, 2560), 120)]
    mbps = {720: 25, 1080: 40, 1440: 60, 2160: 120}
    for (w, h), lines, wanted, fps in tests:
        done, seen = threading.Event(), []
        watch = threading.Thread(target=encoder, args=(done, seen))
        watch.start()
        try:
            size, raw, said = uc.record(w, h, lines=lines, profile=f'{fps},{mbps[lines]},15', seconds=3, at=(0, 0))
        finally:
            done.set()
            watch.join()
        report = uc.record.report
        native = report['native']
        assert size == wanted, (size, wanted)
        # Windows only draws what is on a screen, so look near the corner.
        if (w, h) == wanted:
            for y in (8, 400, 1000):
                row = raw[y*size[0]:y*size[0]+1000]
                assert min(abs(row[x]-row[x+1]) for x in range(999)) > 110, (lines, y)
        busy = sorted(s[0] for s in seen)[-3:]
        lost = {k: native.get(k) for k in ('starved', 'recovered_slots', 'repeated_frames', 'busy') if native.get(k) is not None}
        print(f'    chosen {lines}, {fps} fps: encoder {busy[0]}-{busy[-1]}% at {max(s[2] for s in seen)} MHz, {lost} of {native["slots"]}')
        time.sleep(.3)
    print('PASSED')


if __name__ == '__main__':
    main()
