"""Measure recorder memory with real footage playing in a window.

Plays a local 1080p clip in ffplay, records that window through the desktop
bridge and samples every recorder process. Saves twice after the history fills.
Needs a clip which actually fills the bitrate: the motion counter compresses to
a few megabytes and hides the cost of the buffer.
"""
import argparse
import ctypes as ct
from ctypes import wintypes as w
import json
import os
from pathlib import Path
import statistics
import subprocess as sp
import sys
import tempfile
import time

from independent_check import created
from replay import HIDDEN, ROOT

kernel, user = ct.WinDLL('kernel32', use_last_error=True), ct.WinDLL('user32')
kernel.OpenEventW.restype = kernel.OpenProcess.restype = kernel.CreateToolhelp32Snapshot.restype = ct.c_void_p
MB = 1000000


class Counters(ct.Structure):
    _fields_ = [('cb', w.DWORD), ('faults', w.DWORD)] + [(n, ct.c_size_t) for n in (
        'peak_ws', 'ws', 'q1', 'q2', 'q3', 'q4', 'pagefile', 'peak_pagefile',
        'commit', 'private_ws')] + [('shared', ct.c_ulonglong)]


class Entry(ct.Structure):
    _fields_ = [('size', w.DWORD), ('usage', w.DWORD), ('pid', w.DWORD), ('heap', ct.c_size_t),
                ('module', w.DWORD), ('threads', w.DWORD), ('parent', w.DWORD),
                ('priority', w.LONG), ('flags', w.DWORD), ('exe', w.WCHAR*260)]


def tree(root):
    """The bridge and everything it started, by image name."""
    snap = ct.c_void_p(kernel.CreateToolhelp32Snapshot(2, 0))
    item, rows = Entry(), []
    item.size = ct.sizeof(item)
    more = kernel.Process32FirstW(snap, ct.byref(item))
    while more:
        rows.append((item.pid, item.parent, item.exe))
        more = kernel.Process32NextW(snap, ct.byref(item))
    kernel.CloseHandle(snap)
    wanted, found = {root}, {}
    for _ in range(4):
        for pid, parent, exe in rows:
            if pid == root or parent in wanted:
                wanted.add(pid)
                found[pid] = exe
    return found


def memory(pid):
    handle = ct.c_void_p(kernel.OpenProcess(0x1000, False, pid))
    if not handle.value:
        return None
    info = Counters()
    info.cb = ct.sizeof(info)
    times = [ct.c_ulonglong() for _ in range(4)]
    ok = kernel.K32GetProcessMemoryInfo(handle, ct.byref(info), info.cb)
    kernel.GetProcessTimes(handle, *map(ct.byref, times))
    kernel.CloseHandle(handle)
    return (info.private_ws/MB, info.commit/MB, info.ws/MB, (times[2].value+times[3].value)/1e7) if ok else None


def sample(root):
    row = {}
    for pid, exe in tree(root).items():
        values = memory(pid)
        if values:
            total = row.setdefault(exe, [0, 0, 0, 0])
            for i, value in enumerate(values):
                total[i] += value
    return row


def summary(rows):
    names = sorted({name for row in rows for name in row})
    table = {name: [statistics.median(row.get(name, [0]*4)[i] for row in rows) for i in range(3)] for name in names}
    table['total'] = [statistics.median(sum(v[i] for v in row.values()) for row in rows) for i in range(3)]
    return {k: dict(zip(('private_ws', 'commit', 'ws'), (round(x, 1) for x in v))) for k, v in table.items()}


def run(clip, profile, audio, extra, settle, quick):
    fps, mbps, history = map(int, profile.split(','))
    result = dict(profile=profile, audio=audio, clip=clip.name)
    with tempfile.TemporaryDirectory(dir=ROOT/'runs') as work:
        title = f'Vesper memory probe {os.getpid()}'
        player = sp.Popen([ROOT/'.tools/ffplay.exe', '-v', 'error', '-loop', '0', '-noborder', '-x', '1920', '-y', '1080',
                           '-volume', '0', '-window_title', title, clip],
                          creationflags=HIDDEN, stdin=sp.DEVNULL)
        bridge = None
        try:
            for _ in range(100):
                hwnd = user.FindWindowW(None, title)
                if hwnd:
                    break
                time.sleep(.1)
            time.sleep(2)
            name = f'window-{time.time_ns()}'
            folder = ROOT/'runs'/name
            folder.mkdir()
            env = dict(os.environ, VESPER_PROFILE=profile, VESPER_AUDIO=audio, VESPER_CLIP_DIR=work,
                       VESPER_CLIP_KEY=str(3 << 8 | ord('J')), **extra)
            bridge = sp.Popen([sys.executable, '-B', ROOT/'lab/selected.py', name, str(hwnd), str(player.pid),
                               str(created(player.pid)), '--owner', str(os.getpid())],
                              env=env, creationflags=HIDDEN, stderr=sp.PIPE, text=True)

            def collect(seconds):
                rows = []
                until = time.monotonic()+seconds
                while time.monotonic() < until:
                    if bridge.poll() is not None:
                        raise RuntimeError('Bridge ended: '+bridge.stderr.read())
                    rows.append(sample(bridge.pid))
                    time.sleep(.25)
                return rows

            def signal(action):
                handle = ct.c_void_p(kernel.OpenEventW(2, False, f'Local\\Vesper-{name}-{action}'))
                if not handle.value or not kernel.SetEvent(handle):
                    raise RuntimeError('Cannot signal '+action)
                kernel.CloseHandle(handle)

            early = collect(4)
            result['empty'] = summary(early[-4:])
            if quick:
                return result
            # The audio window is longer than the video history.
            collect(history+settle)
            before = collect(6)
            result['full'] = summary(before)
            cpu = [sum(v[3] for v in row.values()) for row in (before[0], before[-1])]
            result['cpu_core_pct'] = round(100*(cpu[1]-cpu[0])/6, 2)
            signal('save')
            burst = collect(.3)
            signal('save')
            burst += collect(9)
            peak = max(burst, key=lambda r: sum(v[0] for v in r.values()))
            result['save_peak'] = summary([peak])
            result['after_saves'] = summary(collect(4))
            signal('stop')
            if bridge.wait(20):
                raise RuntimeError(bridge.stderr.read())
            report = json.loads((folder/'replay.json').read_text())
            result.update(session=name, saved=report['saved'], failed=report['failed'],
                          allocated=report['allocated']/MB, live=report['live']/MB,
                          clips=[(c['last']-c['first']+1, c['bytes'], round(c['timing_ms']['dispatch_to_ready']))
                                 for c in report['clips']],
                          native={k: report['native'].get(k) for k in ('slots', 'repeated_frames', 'recovered_slots',
                                                                      'before_pool', 'before_drain', 'after_release')},
                          starved=report['native']['encoder']['starved'])
        finally:
            for process in (bridge, player):
                if process and process.poll() is None:
                    process.kill()
    return result


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('clip', type=Path)
    parser.add_argument('--profile', default='120,40,60')
    parser.add_argument('--audio', default='Game', help="'Video only' or a comma-separated route list")
    parser.add_argument('--settle', type=int, default=8,
                        help='Seconds to wait beyond the video history')
    parser.add_argument('--quick', action='store_true', help='Only measure the cost before the buffer fills')
    parser.add_argument('--env', action='append', default=[], help='NAME=value for the bridge')
    args = parser.parse_args()
    print(json.dumps(run(args.clip, args.profile, args.audio, dict(v.split('=', 1) for v in args.env), args.settle, args.quick), indent=1))
