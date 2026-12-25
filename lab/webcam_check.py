"""Record a test window while a stand-in for a webcam films the same window, and
compare both pictures in time.

Takes the focus for about 15 seconds. Needs no camera. With a name, it records
that DirectShow device instead and only checks that a video comes out:

py -3.12 -B lab\\webcam_check.py ["OBS Virtual Camera"]
"""
import ctypes as ct
from ctypes import wintypes as wt
import json
import os
from pathlib import Path
import re
import statistics
import subprocess as sp
import sys
import tempfile
import time

from extras_check import CLIP, press, seconds
from focus_check import BIN, HIDDEN, SESSION, born, focus, pump, user
from replay import FF, PROBE, ROOT

FPS = 60


def pictures(path, crop, start, count, rate):
    """Small grey pictures of a video at an even rate."""
    raw = sp.check_output([FF, '-v', 'error', '-i', path, '-vf', f'{crop}fps={rate}:start_time=0,scale=48:27:flags=area,format=gray',
                           '-f', 'rawvideo', 'pipe:1'], creationflags=HIDDEN)
    size = 48*27
    return [raw[i:i+size] for i in range(0, len(raw)-size+1, size)][start:start+count]


def main():
    device = sys.argv[1] if len(sys.argv) > 1 else None
    clips = Path(tempfile.mkdtemp(prefix='Webcam-', dir=ROOT/'runs'))
    session = ROOT/'runs'/f'window-{time.time_ns()}'
    session.mkdir()
    previous = user.GetForegroundWindow()
    counter = sp.Popen([BIN/'counter.exe', '120', '60', clips/'trace.csv', '--levels'], stdout=sp.PIPE,
                       text=True, creationflags=HIDDEN)
    worker = None
    try:
        hwnd = next(int(m[1]) for line in counter.stdout if (m := re.match(r'hwnd=(\d+)', line)))
        focus(hwnd)
        area, at = wt.RECT(), wt.POINT()
        user.SetProcessDPIAware()
        user.GetClientRect(ct.c_void_p(hwnd), ct.byref(area))
        user.ClientToScreen(ct.c_void_p(hwnd), ct.byref(at))
        w, h = area.right & ~1, area.bottom & ~1
        camera = device or (f'test:-f gdigrab -draw_mouse 0 -framerate 30 -offset_x {at.x} -offset_y {at.y} '
                            f'-video_size {w}x{h} -i desktop')
        env = dict(os.environ, VESPER_WEBCAM=camera, VESPER_NOTES=str(clips/'notes.jsonl'), VESPER_CLIP_DIR=str(clips),
                   VESPER_GAME='Test Game', VESPER_PROFILE=f'{FPS},25,30', VESPER_AUDIO='none', VESPER_CLIP_KEY=str(CLIP),
                   VESPER_CLIP_IMAGE='0', VESPER_LIMIT='0', VESPER_START='replay')
        worker = sp.Popen([*SESSION, session.name, str(hwnd), str(counter.pid), str(born(counter.pid)),
                           '--owner', str(os.getpid())], env=env, cwd=ROOT, creationflags=HIDDEN)
        events = lambda: (session/'events').read_text() if (session/'events').exists() else ''
        for _ in range(200):
            if 'armed' in events():
                break
            pump(.1)
        pump(8)
        press(CLIP)
        for _ in range(100):
            if list(clips.glob('webcam/*.json')):
                break
            pump(.1)
        clip, = clips.glob('Vesper-*.mp4')
        about = json.loads((clips/'webcam'/f'{clip.name}.json').read_text())
        part, = about['parts']
        length = seconds(clip)
        info = json.loads(sp.check_output([PROBE, '-v', 'error', '-count_packets', '-show_streams', '-of', 'json', part['file']]))
        video = info['streams'][0]
        print(f"clip {length:.2f} s, camera {video['width']}x{video['height']}, {video['nb_read_packets']} pictures, "
              f"{os.path.getsize(part['file'])/1e6:.1f} MB, first at {part['at']:.3f} s, shown {part['from']:.2f} to {part['to']:.2f}")
        assert video['codec_name'] == 'h264' and video['avg_frame_rate'] == '30/1' and int(video['nb_read_packets']) > 100
        assert part['to']-part['from'] > length-2.5
        (session/'stop').write_text('')
        worker.wait(20)
        time.sleep(1)
        running = sp.run(['powershell', '-NoProfile', '-Command',
                          "Get-CimInstance Win32_Process -Filter \"name='ffmpeg.exe'\" | % CommandLine"], capture_output=True, text=True,
                         creationflags=HIDDEN).stdout
        assert 'gdigrab' not in running and 'dshow' not in running, 'The camera is still on'
        if device:
            print('PASSED, and the camera is off again')
            return
        # Which clip picture looks like each camera picture?
        shot, cam = pictures(clip, '', 0, 9999, FPS), pictures(part['file'], '', 0, 9999, 30)
        found = []
        for k in range(30, len(cam)-10, 7):
            due = part['at']+k/30
            near = [n for n in range(len(shot)) if abs(n/FPS-due) < .4]
            if len(near) < 40:
                continue
            miss = lambda n: sum(abs(a-b) for a, b in zip(shot[n], cam[k]))
            found.append((min(near, key=miss)/FPS-due)*1000)
        print('camera pictures later than told, ms:', [round(v) for v in found[:12]], '... middle', round(statistics.median(found)))
        assert len(found) > 10 and abs(statistics.median(found)) < 40
        print('PASSED, and the camera is off again')
    finally:
        user.SetForegroundWindow(ct.c_void_p(previous))
        (session/'stop').write_text('')
        if worker and worker.poll() is None:
            try:
                worker.wait(20)
            except sp.TimeoutExpired:
                worker.kill()
        counter.kill()


if __name__ == '__main__':
    main()
