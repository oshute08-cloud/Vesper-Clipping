"""Records moving noise at the highest bitrate, so the replay fills its memory,
and saves the largest clip there can be. A little over a minute, no focus.

    VESPER_BIN=target/work python -B lab/memory_check.py
"""
import ctypes
import os
import struct
import threading
import time

import upright_check as uc
from focus_check import user, wt

W, H = 2560, 1440
HEAD = struct.pack('<IiiHHIIiiII', 40, W, -H, 1, 32, 0, 0, 0, 0, 0, 0)


def main():
    noise = [os.urandom(W*H*4) for _ in range(6)]
    gdi, stop, plain = ctypes.windll.gdi32, threading.Event(), uc.stripes
    started = []

    def paint(hwnd):
        n = 0
        while not stop.is_set():
            dc = ctypes.c_void_p(user.GetDC(wt.HWND(hwnd)))
            gdi.SetDIBitsToDevice(dc, 0, 0, W, H, 0, 0, 0, H, noise[n % 6], HEAD, 0)
            user.ReleaseDC(wt.HWND(hwnd), dc)
            n += 1
            time.sleep(.012)

    def stripes(hwnd, w, h):
        plain(hwnd, w, h)
        if not started:
            started.append(threading.Thread(target=paint, args=(hwnd,), daemon=True))
            started[0].start()
    uc.stripes = stripes
    os.environ['VESPER_QUALITY'] = '0'
    try:
        size, _, _ = uc.record(W, H, lines=1440, seconds=58, profile='60,120,60', at=(0, 0))
    finally:
        stop.set()
    report = uc.record.report
    memory = report['allocated']/1e6
    print(f'    {memory:.0f} MB kept, {report["saved"]} clip saved')
    assert size == (W, H) and memory > 600 and report['saved'] == 1 and not report['failed']
    print('PASSED')


if __name__ == '__main__':
    main()
