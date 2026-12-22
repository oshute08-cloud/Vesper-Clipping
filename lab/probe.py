"""Run against our own synthetic window only. No audio or display capture."""
import argparse
import ctypes
import datetime
import json
from pathlib import Path
import re
import subprocess as sp
from measure import measure
import time

root = Path(__file__).resolve().parents[1]
ff = root / '.tools' / 'ffmpeg.exe'
counter = root / 'target' / 'release' / 'counter.exe'


def run(args):
    folder = root / 'runs' / datetime.datetime.now().strftime('P03-%Y%m%d-%H%M%S-%f')
    folder.mkdir(parents=True)
    print(folder, flush=True)
    trace = folder / 'trace.csv'
    clip = folder / 'motion.mp4'
    ids = folder / 'ids.bin'
    duration = args.seconds + (4 if args.preset else 0)
    with sp.Popen([counter, str(args.hz), str(duration), trace], stdout=sp.PIPE,
                  creationflags=sp.CREATE_NO_WINDOW, text=True) as src:
        info = []
        for line in src.stdout:
            info.append(line)
            if line.startswith('hwnd='):
                break
        (folder / 'source.txt').write_text(''.join(info))
        print(''.join(info), flush=True)
        if not info or not info[-1].startswith('hwnd='):
            raise RuntimeError('Counter did not initialise')
        hwnd = int(re.match(r'hwnd=(\d+)', info[-1])[1])
        if args.preset:
            time.sleep(1)
            owner = ctypes.c_ulong()
            ctypes.windll.user32.GetWindowThreadProcessId(ctypes.c_void_p(hwnd), ctypes.byref(owner))
            if not hwnd or owner.value != src.pid or src.poll() is not None:
                raise RuntimeError('Counter window identity lost')
            graph = (f'gfxcapture=hwnd={hwnd}:capture_cursor=0:max_framerate=120:dup_frames=1,'
                     'scale_d3d11=width=1920:height=1080:format=nv12' if args.nv12 else
                     f'gfxcapture=hwnd={hwnd}:capture_cursor=0:max_framerate=120:dup_frames=1:'
                     'width=1920:height=1080:resize_mode=scale')
            cmd = [ff, '-nostdin', '-hide_banner', '-n', '-benchmark', '-filter_complex', graph,
                   '-an', '-t', str(args.seconds), '-r', '120', '-fps_mode', 'cfr', '-c:v', 'h264_nvenc',
                   '-preset', args.preset, '-tune', 'll', '-multipass', 'disabled', '-g', '120',
                   '-bf', '0', '-rc-lookahead', '0', '-rc', 'cbr', '-b:v', '40M', clip]
            (folder / 'command.txt').write_text(sp.list2cmdline(cmd))
            with (folder / 'encode.log').open('w') as log:
                with sp.Popen(cmd, stdout=log, stderr=log) as encoder:
                    limit = time.monotonic() + duration + 5
                    with (folder / 'gpu.csv').open('w') as gpu:
                        gpu.write('timestamp,gpu_pct,encode_pct,used_MiB,temp_C\n')
                        gpu.flush()
                        while encoder.poll() is None:
                            if time.monotonic() > limit:
                                encoder.terminate()
                                raise TimeoutError('Probe exceeded duration')
                            sp.run(['nvidia-smi', '--query-gpu=timestamp,utilization.gpu,utilization.encoder,memory.used,temperature.gpu',
                                    '--format=csv,noheader,nounits'], stdout=gpu, timeout=5)
                            try:
                                encoder.wait(timeout=2)
                            except sp.TimeoutExpired:
                                pass
                    if encoder.returncode:
                        raise RuntimeError(f'Encoder failed. See {folder / "encode.log"}')
        if src.wait(timeout=duration+5):
            raise RuntimeError('Source incomplete. Inspect trace.')
    if args.preset:
        sp.run([ff, '-nostdin', '-v', 'error', '-n', '-i', clip, '-vf',
                'crop=1920:64:0:508,scale=20:1:flags=neighbor,format=gray,settb=1/120,setpts=N',
                '-fps_mode', 'passthrough', '-f', 'rawvideo', ids], check=True, timeout=90)
    report = measure(folder, duration, args.hz, args.seconds if args.preset else 0)
    (folder / 'summary.json').write_text(json.dumps(report, indent=2))
    print(report)


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--hz', type=int, choices=[120, 240], default=120)
    parser.add_argument('--seconds', type=int, choices=range(1, 121), default=60, metavar='1..120')
    parser.add_argument('--preset', choices=['p1', 'p3', 'p5'])
    parser.add_argument('--nv12', action='store_true')
    run(parser.parse_args())
