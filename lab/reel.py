"""Make one highlight reel from the best seconds of several clips.

The clips are only read. Each gives its best moment: the one the Library knows
about, or else the loudest. The reel is a new 1080p60 file with short blends.
"""
from array import array
import hashlib
import json
import math
from pathlib import Path
import shutil
import subprocess as sp
import sys
import tempfile
import threading

from export_edit import encode, publish
from join_parts import LOCAL, monitor, require, run, stamp, streams
from replay import FF, PROBE
from sound import RATE

FPS = 60
BLEND = 18  # frames, or 0.3 s
MOST = 12
# Quiet cuts between most clips, with one that moves now and then.
STYLES = ('fade', 'smoothleft', 'fade', 'smoothup')


def about(path):
    found = json.loads(run([PROBE, '-v', 'error', *LOCAL, '-show_entries',
                            'stream=codec_type,duration:format=duration', '-of', 'json', path], timeout=30))
    kinds = [s['codec_type'] for s in found['streams']]
    require('video' in kinds)
    return float(found['format']['duration']), 'audio' in kinds


def loudest(path, length):
    """The middle of the loudest second. The start and end count less."""
    pcm = array('h')
    pcm.frombytes(run([FF, '-v', 'error', '-nostdin', *LOCAL, '-i', path, '-map', '0:a:0', '-ac', '1', '-ar', '2000',
                       '-f', 's16le', 'pipe:1'], timeout=120))
    best, at = -1., length/2
    for i in range(0, len(pcm)-1999, 500):
        second = pcm[i:i+2000]
        level = sum(v*v for v in second)
        if level > best*1.05:
            best, at = level, i/2000+.5
    return at


def window(at, length, each):
    """Where to cut, in seconds. Most of it leads up to the moment."""
    each = min(each, length)
    start = min(max(0., at-each*.65), length-each)
    return start, each


def graph(parts):
    """Filters for (start, frames, sound) parts, already sought to the start."""
    out = []
    for i, (_, frames, sound) in enumerate(parts):
        seconds = frames/FPS
        # Later code expects every part to have exactly this many frames.
        out.append(f'[{i}:v]fps={FPS}:start_time=0,scale=1920:1080:force_original_aspect_ratio=decrease:flags=lanczos,'
                   f'pad=1920:1080:-1:-1,setsar=1,format=yuv420p,tpad=stop_mode=clone:stop=-1,'
                   f'trim=end_frame={frames},setpts=PTS-STARTPTS,settb=1/{FPS}[v{i}]')
        samples = frames*RATE//FPS
        source = f'[{i}:a:0]' if sound else f'anullsrc=r={RATE}:cl=stereo,'
        out.append(f'{source}aresample={RATE},aformat=sample_fmts=fltp:channel_layouts=stereo,apad,'
                   f'atrim=end_sample={samples},asetpts=PTS-STARTPTS[a{i}]')
    video, audio, total = 'v0', 'a0', parts[0][1]
    for i, (_, frames, _) in enumerate(parts[1:], 1):
        out.append(f'[{video}][v{i}]xfade=transition={STYLES[(i-1) % len(STYLES)]}:duration={BLEND/FPS}:'
                   f'offset={(total-BLEND)/FPS}[x{i}]')
        out.append(f'[{audio}][a{i}]acrossfade=ns={BLEND*RATE//FPS}:c1=qsin:c2=qsin[y{i}]')
        video, audio, total = f'x{i}', f'y{i}', total+frames-BLEND
    out.append(f'[{video}]fade=t=in:d=0.3,fade=t=out:st={total/FPS-.5}:d=0.5[v]')
    out.append(f'[{audio}]afade=t=in:d=0.2,afade=t=out:st={total/FPS-.6}:d=0.6,alimiter=limit=0.95:latency=1[a]')
    return ';'.join(out), total


def make(folder, request):
    clips, each = request['clips'], float(request['each'])
    require(2 <= len(clips) <= MOST and 2 <= each <= 20)
    sources, parts = [], []
    for i, clip in enumerate(clips):
        print(f'Finding highlights {i+1} / {len(clips)}', flush=True)
        path = Path(clip['path'])
        require(path.is_absolute() and path.suffix.lower() == '.mp4')
        key = stamp(path)
        length, sound = about(path)
        at = clip.get('at')
        if at is None:
            at = loudest(path, length) if sound else length/2
        require(math.isfinite(at) and at >= 0)
        start, span = window(at, length, each)
        frames = int(span*FPS)
        if frames < BLEND*3:
            continue
        sources.append((path, key))
        parts.append((start, frames, sound))
    require(len(parts) > 1)
    name = hashlib.sha256(json.dumps([[str(p), k, s] for (p, k), s in zip(sources, parts)]).encode()).hexdigest()[:16]
    target = folder/f'Reel-{name}.mp4'
    if target.exists():
        raise FileExistsError(target)
    text, total = graph(parts)
    if shutil.disk_usage(folder).free < total/FPS*4e6+256e6:
        raise OSError(28, 'Insufficient space')
    with tempfile.TemporaryDirectory(dir=folder, prefix='.vesper-reel-') as temp:
        output = Path(temp)/'reel.partial'
        args = [FF, '-v', 'error', '-nostdin', '-n']
        for (path, _), (start, frames, _) in zip(sources, parts):
            args += ['-ss', f'{start:.6f}', '-t', f'{frames/FPS+.5:.6f}', *LOCAL, '-i', path]
        args += ['-filter_complex', text, '-map', '[v]', '-map', '[a]', '-frames:v', str(total),
                 '-c:v', 'h264_nvenc', '-preset', 'p5', '-tune', 'hq', '-profile:v', 'high', '-rc', 'vbr', '-cq', '20',
                 '-b:v', '0', '-maxrate', '30M', '-bufsize', '60M', '-bf', '0', '-g', str(FPS),
                 '-color_range', 'tv', '-colorspace', 'bt709', '-color_primaries', 'bt709', '-color_trc', 'bt709',
                 '-video_track_timescale', str(FPS*1000), '-c:a', 'aac', '-b:a', '192k',
                 '-metadata:s:a:0', 'handler_name=Game', '-movflags', '+faststart', '-f', 'mp4', output]
        encode(args, total, FPS, 120+total)
        print('Checking the reel', flush=True)
        fps, names, _ = streams(output, total)
        require((fps, names) == (FPS, ['Game']))
        require(all(stamp(path) == key for path, key in sources))
        publish(*sources[0], output, target)


if __name__ == '__main__':
    try:
        wish = json.loads(sys.stdin.buffer.readline())
        threading.Thread(target=monitor, daemon=True).start()
        make(Path(sys.argv[1]), wish)
    except InterruptedError:
        sys.exit(6)
    except FileExistsError:
        sys.exit(2)
    except OSError as e:
        sys.exit(3 if e.errno == 28 else 4)
    except (ValueError, KeyError, TypeError, ArithmeticError, sp.SubprocessError):
        sys.exit(5)
