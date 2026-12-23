"""Run against our own synthetic window only. No audio or display capture."""
import argparse
import ctypes
from contextlib import nullcontext
import datetime
import json
from pathlib import Path
import re
import subprocess as sp
from measure import measure, packet_grid
from timing import analyse_wgc
from selection import analyse_selection
from levels import analyse_stripes
from geometry import analyse_geometry
from calibration import analyse_clock
from encoded import check_output
import time

root = Path(__file__).resolve().parents[1]
ff = root / '.tools' / 'ffmpeg.exe'
counter = root / 'target' / 'release' / 'counter.exe'


def capture_graph(hwnd, limit, nv12, duplicate):
    if hwnd <= 0 or limit not in (120, 240):
        raise ValueError('Invalid source or acquisition limit')
    source = (f'gfxcapture=hwnd={hwnd}:capture_cursor=0:max_framerate={limit}:'
              f'dup_frames={int(duplicate)}')
    if nv12:
        return source + ',scale_d3d11=width=1920:height=1080:format=nv12'
    return source + ':width=1920:height=1080:resize_mode=scale'


def run(args):
    folder = root / 'runs' / datetime.datetime.now().strftime('P03-%Y%m%d-%H%M%S-%f')
    folder.mkdir(parents=True)
    print(folder, flush=True)
    trace = folder / 'trace.csv'
    clip = folder / ('native.h264' if args.nvenc else 'motion.mp4')
    ids = folder / 'ids.bin'
    duration = args.seconds + (4 + args.warmup + int(args.paced or args.every) if args.preset or args.wgc else 0)
    source_cmd = [counter, str(args.hz), str(duration), trace]
    if args.geometry:
        source_cmd.extend(['--geometry', str(args.geometry)])
    elif args.inspect or args.nvenc:
        source_cmd.append('--levels')
    clock = nullcontext()
    if args.silent_clock:
        clock = sp.Popen([counter.with_name('silent-clock.exe'), str(duration), folder / 'clock.csv'],
                         stdout=sp.PIPE, creationflags=sp.CREATE_NO_WINDOW)
    with clock as audio, sp.Popen(source_cmd, stdout=sp.PIPE,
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
        if args.preset or args.wgc:
            time.sleep(1)
            owner = ctypes.c_ulong()
            ctypes.windll.user32.GetWindowThreadProcessId(ctypes.c_void_p(hwnd), ctypes.byref(owner))
            if not hwnd or owner.value != src.pid or src.poll() is not None:
                raise RuntimeError('Counter window identity lost')
        if args.wgc:
            command = [counter.with_name('wgc.exe'), str(hwnd), str(src.pid), str(args.seconds),
                       str(args.buffers), str(args.interval), folder / 'wgc.csv']
            if args.convert:
                command.append('--convert')
            if args.every:
                command.append('--every')
            if args.nvenc:
                command.extend(['--nvenc',str(args.slots),args.nvenc[1:],'30' if args.reconfigure else '0'])
                if args.transform:
                    command.append(args.transform)
            elif args.geometry:
                command.append('--geometry')
            elif args.paced:
                command.append('--inspect' if args.inspect else '--arrivals' if args.arrivals else '--paced')
            meta = json.loads(sp.check_output(command, timeout=duration + 5))
            (folder / 'session.json').write_text(json.dumps(meta, indent=2))
            if f"luid={meta['luid']}\n" not in ''.join(info):
                raise RuntimeError('Capture and source adapters differ')
        if args.preset:
            graph = capture_graph(hwnd, args.limit, args.nv12, args.duplicate)
            seek = ['-ss', str(args.warmup)] if args.warmup else []
            cmd = [ff, '-nostdin', '-hide_banner', '-n', '-benchmark', '-filter_complex', graph, *seek,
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
        if audio:
            raw, _ = audio.communicate(timeout=5)
            if audio.returncode:
                raise RuntimeError('Silent render clock probe failed')
            clock_meta = json.loads(raw)
            (folder / 'clock.json').write_bytes(raw)
    if args.preset or args.nvenc:
        sp.run([ff, '-nostdin', '-xerror', '-v', 'error', '-n', '-i', clip, '-vf',
                'crop=1920:64:0:508,scale=20:1:flags=neighbor,format=gray,settb=1/120,setpts=N',
                '-enc_time_base', 'filter', '-fps_mode', 'passthrough', '-f', 'rawvideo', ids],
               check=True, timeout=90)
    report = measure(folder, duration, args.hz, args.seconds if args.preset or args.nvenc else 0)
    report['options'] = vars(args)
    if args.wgc:
        report['wgc'] = analyse_wgc(folder / 'wgc.csv', meta)
    if args.silent_clock:
        report['render_clock'] = analyse_clock(folder / 'clock.csv', clock_meta, meta)
    if args.paced:
        report['selection'] = analyse_selection(folder, meta)
    if args.nvenc:
        report['native'] = check_output(folder, ff, meta, args.hz)
    if args.inspect:
        report['stripes'] = analyse_stripes(folder, args.hz, meta['frequency'])
    if args.geometry:
        if (meta['width'], meta['height']) != (args.geometry, 1440):
            raise RuntimeError('WGC visible crop differs from requested geometry')
        report['geometry'] = analyse_geometry((folder / 'geometry.nv12').read_bytes(), args.geometry)
    if args.preset:
        probe = [ff.with_name('ffprobe.exe'), '-v', 'error', '-select_streams', 'v:0',
                 '-show_entries', 'stream=time_base,width,height,codec_name,has_b_frames:packet=pts,dts,duration',
                 '-of', 'json', clip]
        packets = sp.check_output(probe, timeout=30)
        (folder / 'packets.json').write_bytes(packets)
        report['media'] = packet_grid(json.loads(packets), args.seconds)
    (folder / 'summary.json').write_text(json.dumps(report, indent=2))
    print(report)


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--hz', type=int, choices=[120, 240], default=120)
    parser.add_argument('--seconds', type=int, choices=range(1, 121), default=60, metavar='1..120')
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument('--preset', choices=['p1', 'p3', 'p5'])
    mode.add_argument('--wgc', action='store_true', help='native selected-window trace, optionally with --nvenc')
    parser.add_argument('--silent-clock', action='store_true',
                        help='compare WGC and shared WASAPI render clocks with silent output only')
    parser.add_argument('--interval', type=int, choices=[0, 10000, 20000, 30000, 41667, 83333], default=0,
                        help='WGC only, 100 ns units. Zero leaves the OS default.')
    parser.add_argument('--buffers', type=int, choices=[2, 3], default=2)
    conversion = parser.add_mutually_exclusive_group()
    conversion.add_argument('--convert', action='store_true', help='WGC GPU copy and NV12 blit test')
    conversion.add_argument('--every', action='store_true', help='P13 convert every arrival after one second of warm-up')
    conversion.add_argument('--paced', action='store_true', help='WGC 120 Hz deadline selection after 1 s warm-up')
    parser.add_argument('--arrivals', action='store_true', help='P14 let arrival events alone wake the deadline picker')
    parser.add_argument('--nvenc', choices=['p1','p3','p5'], help='native WGC to D3D11 H.264 with --paced')
    parser.add_argument('--slots', type=int, choices=[4,6,8])
    parser.add_argument('--transform', choices=['video','rgb','cs8','cs16'],
                        help='sample GPU timestamps for a native NVENC input transform')
    parser.add_argument('--reconfigure', action='store_true', help='change native bitrate every 30 submissions')
    parser.add_argument('--inspect', action='store_true',
                        help='read small test strips for ID and color checks, only with --wgc --paced')
    parser.add_argument('--geometry', type=int, choices=[1920, 2293, 2560],
                        help='P18 input width at 1440p, read the final synthetic NV12 frame with --inspect')
    parser.add_argument('--nv12', action='store_true')
    parser.add_argument('--warmup', type=int, choices=range(0, 6), default=0,
                        help='seconds to acquire before the start of the full output interval')
    parser.add_argument('--limit', type=int, choices=[120, 240], default=120,
                        help='gfxcapture acquisition ceiling, independent of the 120 fps output')
    parser.add_argument('--duplicate', action=argparse.BooleanOptionalAction, default=True,
                        help='allow gfxcapture to repeat a frame before FFmpeg CFR pacing')
    options = parser.parse_args()
    if options.arrivals and (not options.paced or options.inspect or options.nvenc):
        parser.error('--arrivals requires --wgc --paced without --inspect or --nvenc')
    if options.nvenc and (not options.paced or not options.wgc or options.inspect):
        parser.error('--nvenc requires --wgc --paced without staging readback')
    if not options.nvenc and (options.slots or options.reconfigure or options.transform):
        parser.error('--slots, --transform and --reconfigure require --nvenc')
    if options.nvenc and not options.slots:
        options.slots = 4
    if options.silent_clock and not options.wgc:
        parser.error('--silent-clock requires --wgc')
    if options.geometry and not options.inspect:
        parser.error('--geometry requires --wgc --paced --inspect')
    if options.inspect and not options.paced:
        parser.error('--inspect requires --wgc --paced')
    if options.wgc and options.seconds < 2:
        parser.error('WGC requires at least 2 seconds including one second of warm-up')
    if not options.wgc and (options.interval or options.buffers != 2 or options.convert or options.paced or options.every):
        parser.error('--interval, --buffers, --paced, --every and --convert are native WGC settings')
    if not options.preset and (options.warmup or options.nv12 or options.limit != 120 or not options.duplicate):
        parser.error('Encoder options require --preset')
    run(options)
