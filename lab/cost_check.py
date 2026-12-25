"""What replay costs, and what going live adds. Uses a test window only.

The stream is a rehearsal, so nothing is sent anywhere.
"""
import ctypes as ct
import csv
import json
import os
from pathlib import Path
import re
import subprocess as sp
import sys
import tempfile
import time

from extras_check import wait
from focus_check import BIN, HIDDEN, born
from live_check import signal

ROOT = Path(__file__).resolve().parent.parent
SPAN = 15


class Entry(ct.Structure):
    _fields_ = [('size', ct.c_uint32), ('usage', ct.c_uint32), ('pid', ct.c_uint32), ('heap', ct.c_size_t),
                ('module', ct.c_uint32), ('threads', ct.c_uint32), ('parent', ct.c_uint32), ('priority', ct.c_long),
                ('flags', ct.c_uint32), ('exe', ct.c_wchar*260)]


class Memory(ct.Structure):
    _fields_ = [('size', ct.c_uint32), ('faults', ct.c_uint32)]+[(n, ct.c_size_t) for n in
                ('peak', 'working', 'a', 'b', 'c', 'd', 'pagefile', 'peakfile', 'private')]


kernel = ct.WinDLL('kernel32')
kernel.CreateToolhelp32Snapshot.restype = kernel.OpenProcess.restype = ct.c_void_p


def family(root):
    """The processes that a worker started, and itself."""
    snap = ct.c_void_p(kernel.CreateToolhelp32Snapshot(2, 0))
    entry, rows = Entry(size=ct.sizeof(Entry)), []
    more = kernel.Process32FirstW(snap, ct.byref(entry))
    while more:
        rows.append((entry.pid, entry.parent, entry.exe))
        more = kernel.Process32NextW(snap, ct.byref(entry))
    kernel.CloseHandle(snap)
    found = {root: 'python.exe'}
    for _ in range(4):
        found |= {pid: exe for pid, parent, exe in rows if parent in found}
    return found


def usage(pid):
    handle = ct.c_void_p(kernel.OpenProcess(0x1000, False, pid))
    if not handle.value:
        return 0, 0
    times = [ct.c_uint64() for _ in range(4)]
    memory = Memory(size=ct.sizeof(Memory))
    kernel.GetProcessTimes(handle, *map(ct.byref, times))
    kernel.K32GetProcessMemoryInfo(handle, ct.byref(memory), memory.size)
    kernel.CloseHandle(handle)
    return (times[2].value+times[3].value)/1e7, memory.private/1e6


def measure(name, root):
    before = {pid: usage(pid)[0] for pid in (family(root) if root else {})}
    start, gpu, enc = time.monotonic(), [], []
    begin = ct.c_int64()
    kernel.QueryPerformanceCounter(ct.byref(begin))
    while time.monotonic()-start < SPAN:
        row = sp.check_output(['nvidia-smi', '--query-gpu=utilization.gpu,utilization.encoder',
                               '--format=csv,noheader,nounits'], text=True, creationflags=HIDDEN).split(',')
        gpu.append(int(row[0]))
        enc.append(int(row[1]))
        time.sleep(.5)
    end = ct.c_int64()
    kernel.QueryPerformanceCounter(ct.byref(end))
    parts = {}
    if root:
        for pid, exe in family(root).items():
            cpu, private = usage(pid)
            old = parts.get(exe, (0, 0))
            parts[exe] = (old[0]+(cpu-before.get(pid, 0))/(time.monotonic()-start)*100, old[1]+private)
    print(f"{name}: CPU {sum(c for c, _ in parts.values()):.1f}% of one core, private {sum(m for _, m in parts.values()):.0f} MB, "
          f"GPU {sum(gpu)/len(gpu):.0f}%, encoder {sum(enc)/len(enc):.0f}%", flush=True)
    for exe, (cpu, private) in parts.items():
        print(f'    {exe:14} {cpu:5.1f}%  {private:5.0f} MB')
    return name, begin.value, end.value


def main():
    out = Path(tempfile.mkdtemp(prefix='Cost-', dir=ROOT/'runs'))
    session = ROOT/'runs'/f'window-{time.time_ns()}'
    session.mkdir()
    counter = sp.Popen([BIN/'counter.exe', '240', '95', out/'trace.csv', '--levels'], stdout=sp.PIPE, text=True,
                       creationflags=HIDDEN)
    worker = None
    text = lambda: (session/'events').read_text() if (session/'events').exists() else ''
    state = lambda: json.loads((session/'air.state').read_text()) if (session/'air.state').exists() else {}
    spans = []
    try:
        hwnd = next(int(m[1]) for line in counter.stdout if (m := re.match(r'hwnd=(\d+)', line)))
        time.sleep(2)
        spans.append(measure('Nothing', 0))
        env = dict(os.environ, VESPER_CLIP_DIR=str(out), VESPER_PROFILE='120,40,60', VESPER_AUDIO='none',
                   VESPER_CLIP_KEY=str(0x779), VESPER_CLIP_IMAGE='0', VESPER_LIMIT='0', VESPER_START='replay')
        worker = sp.Popen([sys.executable, '-B', ROOT/'lab/selected.py', session.name, str(hwnd), str(counter.pid),
                           str(born(counter.pid)), '--owner', str(os.getpid())], env=env, cwd=ROOT, creationflags=HIDDEN)
        wait(lambda: 'armed' in text(), 20, 'capture')
        time.sleep(2)
        spans.append(measure('Replay', worker.pid))
        wish = dict(on=True, start=1, file=str(out/'live.mp4'), seconds=60, kilobits=6000, routes={},
                    scene=dict(game=True, mode=1))
        (session/'air.json').write_text(json.dumps(wish))
        wait(lambda: state().get('state') == 'live', 15, 'rehearsal')
        time.sleep(2)
        spans.append(measure('Replay and live', worker.pid))
        print('    stream', {k: state().get(k) for k in ('frames', 'repeated')})
        (session/'air.json').write_text(json.dumps(wish | dict(on=False)))
        wait(lambda: state().get('state') == 'ended', 15, 'end')
        time.sleep(1)
        spans.append(measure('Replay again', worker.pid))
        (session/'stop').touch()
        signal(session.name, 'stop')
        worker.wait(20)
        native = json.loads((session/'replay.json').read_text())['native']
        print('Replay', {k: native[k] for k in ('slots', 'recovered_slots', 'repeated_frames')}, native['encoder']['starved'])
        counter.wait(60)
        with open(out/'trace.csv') as file:
            rows = list(csv.DictReader(file))
        key = 'after_qpc'
        stamps = [int(r[key]) for r in rows]
        freq = ct.c_int64()
        kernel.QueryPerformanceFrequency(ct.byref(freq))
        for name, a, b in spans:
            gaps = sorted((y-x)/freq.value*1000 for x, y in zip(stamps, stamps[1:]) if a <= x and y <= b)
            print(f'{name}: game {1000*len(gaps)/sum(gaps):.1f} fps, p99 {gaps[len(gaps)*99//100]:.2f} ms, '
                  f'p99.9 {gaps[len(gaps)*999//1000]:.2f} ms')
    finally:
        if worker and worker.poll() is None:
            (session/'stop').touch()
            try:
                worker.wait(15)
            except sp.TimeoutExpired:
                worker.kill()
        counter.kill()
        counter.wait()


if __name__ == '__main__':
    main()
