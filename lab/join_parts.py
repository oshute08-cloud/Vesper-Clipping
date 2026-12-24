"""Join one explicitly selected contiguous run. All source files are read-only."""
from fractions import Fraction
import json
import os
from pathlib import Path
import re
import shutil
import stat
import subprocess as sp
import sys
import tempfile
import uuid
import threading
import time

from replay import FF, PROBE, HIDDEN
from sound import ROUTES

PART = re.compile(r'Recording-([0-9]{1,39})-([0-9]{1,10})-([0-9]{1,10})\.mp4')
FLAGS = HIDDEN | getattr(sp, 'BELOW_NORMAL_PRIORITY_CLASS', 0)
LOCAL = ['-protocol_whitelist', 'file', '-f', 'mov']
ENCODE = [FF, '-v', 'error', '-xerror', '-nostdin', '-n', '-filter_threads', '1']


cancelled = threading.Event()


def monitor():
    # The UI owns the write end. EOF also covers closing the UI to tray.
    try:
        os.read(0, 1)
    finally:
        cancelled.set()


def checkpoint():
    if cancelled.is_set():
        raise InterruptedError()


def run(args, timeout, stdout=sp.PIPE):
    checkpoint()
    deadline = time.monotonic() + timeout
    with sp.Popen(args, stdin=sp.DEVNULL, stdout=stdout, creationflags=FLAGS) as child:
        try:
            while True:
                checkpoint()
                try:
                    out, _ = child.communicate(timeout=.35)
                    break
                except sp.TimeoutExpired:
                    if time.monotonic() >= deadline:
                        raise
            checkpoint()
            if child.returncode:
                raise sp.CalledProcessError(child.returncode, args)
            return out
        finally:
            if child.poll() is None:
                child.kill()
                child.communicate()


def require(condition):
    if not condition:
        raise ValueError('Recording parts or timeline do not match')


def stamp(path):
    s = path.lstat()
    require(stat.S_ISREG(s.st_mode) and not s.st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT)
    return s.st_dev, s.st_ino, s.st_size, s.st_mtime_ns


def streams(path, frames):
    out = run([PROBE, '-v', 'error', *LOCAL, '-show_entries',
        'stream=codec_type,codec_name,width,height,has_b_frames,profile,pix_fmt,time_base,duration_ts,'
        'start_time,duration,avg_frame_rate,channels,sample_rate,channel_layout,extradata_hash:stream_tags=handler_name',
        '-show_data_hash', 'sha256', '-of', 'json', path], timeout=30)
    video, *audio = json.loads(out)['streams']
    fps = Fraction(video['avg_frame_rate'])
    require(fps in (30, 60, 120, 144, 240) and video['codec_name'] == 'h264'
            and video['width'] == 1920 and video['height'] == 1080 and not video['has_b_frames']
            and int(video['duration_ts']) * Fraction(video['time_base']) == frames / fps
            and float(video['start_time']) == 0)
    names = [a['tags']['handler_name'] for a in audio]
    routes = [n for n in ROUTES if n in names]
    require(names == (['Mix'] if len(routes) > 1 else []) + routes)
    for a, name in zip(audio, names):
        require(a['codec_name'] == 'aac' and a['sample_rate'] == '48000'
                and a['channel_layout'] == ('mono' if name == 'Mic' else 'stereo')
                and abs(float(a['duration']) - float(frames / fps)) <= .022
                and abs(float(a['start_time'])) < .002)
    signature = video['profile'], video['pix_fmt'], video['time_base'], video['extradata_hash']
    return int(fps), names, signature


def append_audio(path, work, names, samples):
    # Each MP4 has its own AAC priming and final padding. Decode each part
    # separately, trim exactly on the frame grid and encode each track once.
    args = [*ENCODE, *LOCAL, '-i', path]
    for i in range(len(names)):
        args += ['-map', f'0:a:{i}', '-af', f'atrim=end_sample={samples}',
                 '-c:a', 'pcm_f32le', '-f', 'f32le', work / f'chunk{i}']
    run(args, timeout=60)
    for i, name in enumerate(names):
        chunk = work / f'chunk{i}'
        require(chunk.stat().st_size == samples * (4 if name == 'Mic' else 8))
        with chunk.open('rb') as src, (work / f'track{i}').open('ab') as dst:
            shutil.copyfileobj(src, dst, 262144)
        chunk.unlink()


def validate_grid(path, work, fps, frames, boundaries, base, timeout):
    # Stream packet metadata via disk rather than materialising hours of JSON.
    with (work / 'grid').open('w+b') as grid:
        run([PROBE, '-v', 'error', *LOCAL, '-select_streams', 'v:0',
                '-show_entries', 'packet=pts,dts,duration,flags', '-of', 'compact=p=0:nk=0', path],
               stdout=grid, timeout=timeout)
        grid.seek(0)
        step = 1 / (Fraction(base) * fps)
        require(step.denominator == 1)
        step = int(step)
        count = 0
        for line in grid:
            if count % 4096 == 0:
                checkpoint()
            if not line.strip():
                continue
            packet = dict(field.split(b'=', 1) for field in line.strip().split(b'|') if b'=' in field)
            require(int(packet[b'pts']) == int(packet[b'dts']) == count * step
                    and int(packet[b'duration']) == step
                    and (count not in boundaries or b'K' in packet[b'flags']))
            count += 1
        require(count == frames)
    for index in (0, frames - 1):
        pixel = run([FF, '-v', 'error', '-xerror', '-nostdin', '-ss',
            str(max(0, index - .25) / fps), *LOCAL, '-i', path, '-frames:v', '1',
            '-vf', 'crop=2:2:0:0,format=gray', '-f', 'rawvideo', 'pipe:1'],
            timeout=30)
        require(len(pixel) == 4)


def join(folder, items):
    require(os.name == 'nt' and folder.is_absolute() and len(items) >= 2)
    parts = []
    for name, size in items:
        match = PART.fullmatch(name)
        require(match)
        session, first, last = match.groups()
        first, last = int(first), int(last)
        require(first <= last < 2**31 and (not parts or
                (session == recording and first == parts[-1][2] + 1)))
        recording = session
        path = folder / name
        key = stamp(path)
        require(0 < size == key[2] <= 510_000_000)
        parts.append((path, first, last, key))
    start, end = parts[0][1], parts[-1][2]
    frames = end - start + 1
    target = folder / f'Joined-{recording}-{start}-{end}.mp4'
    if target.exists():
        raise FileExistsError(target)
    fps, names, signature = streams(parts[0][0], parts[0][2] - start + 1)
    size = sum(key[2] for _, _, _, key in parts)
    pcm = sum(1 if name == 'Mic' else 2 for name in names)*4*48000*frames//fps
    if shutil.disk_usage(folder).free < size + pcm + 256*1024*1024 + size//10:
        raise OSError(28, 'Insufficient space')
    manifest = folder / f'.join-{uuid.uuid4().hex}.ffconcat'
    with tempfile.TemporaryDirectory(dir=folder, prefix='.vesper-join-') as temp:
        work = Path(temp)
        output = work / 'joined.partial'
        with manifest.open('x', encoding='ascii', newline='\n') as listing:
            listing.write('ffconcat version 1.0\n')
        try:
            with manifest.open('a', encoding='ascii', newline='\n') as listing:
                for i, (path, first, last, key) in enumerate(parts):
                    count = last-first+1
                    require(first % fps == 0 and count <= fps*10 and stamp(path) == key)
                    if i:
                        require(streams(path, count) == (fps, names, signature))
                    if names:
                        append_audio(path, work, names, round(Fraction(count*48000, fps)))
                    # Only the numeric Vesper basenames accepted above enter this list.
                    listing.write(f'file {path.name}\nduration {count/fps:.9f}\n')
                    print(f'Preparing parts {i+1} / {len(parts)}', flush=True)
            print('Joining video and audio', flush=True)
            args = [*ENCODE, '-protocol_whitelist', 'file', '-f', 'concat', '-safe', '1', '-auto_convert', '0', '-i', manifest]
            maps = ['-map', '0:v:0', '-c:v', 'copy', '-video_track_timescale', str(fps*1000)]
            for i, name in enumerate(names):
                args += ['-f', 'f32le', '-ar', '48000', '-ac', '1' if name=='Mic' else '2',
                         '-i', work / f'track{i}']
                maps += ['-map', f'{i+1}:a:0', f'-metadata:s:a:{i}', 'handler_name='+name,
                         f'-b:a:{i}', '128k' if name=='Mic' else '192k',
                         f'-disposition:a:{i}', 'default' if i==0 else '0']
            if names:
                maps += ['-c:a', 'aac']
            timeout = 120 + frames//fps
            run([*args, *maps, '-f', 'mp4', output], timeout=timeout)
            print('Checking joined recording', flush=True)
            out_fps, out_names, info = streams(output, frames)
            require((out_fps, out_names) == (fps, names))
            validate_grid(output, work, fps, frames, {first-start for _,first,_,_ in parts}, info[2], timeout)
            require(all(stamp(path) == key for path,_,_,key in parts))
            with output.open('r+b') as saved:
                os.fsync(saved.fileno())
            checkpoint()
            output.rename(target)  # Same volume, non-replacing on Windows.
        finally:
            manifest.unlink(missing_ok=True)


if __name__ == '__main__':
    try:
        request = json.loads(sys.stdin.buffer.readline())
        threading.Thread(target=monitor, daemon=True).start()
        join(Path(sys.argv[1]), request)
    except InterruptedError:
        sys.exit(6)
    except FileExistsError:
        sys.exit(2)
    except OSError as e:
        sys.exit(3 if e.errno == 28 else 4)
    except (ValueError, KeyError, TypeError, ArithmeticError, sp.SubprocessError):
        sys.exit(5)
