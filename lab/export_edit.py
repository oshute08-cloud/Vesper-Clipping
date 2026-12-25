"""Export one Studio edit to a new file. The source is only ever read.

Spans are half-open ranges of source frames, in order. Exact mode encodes the
picture again only where a cut falls between keyframes, and everywhere if that
is not possible. Copy mode keeps the recorded packets, so every span must start
on a keyframe. Sound is cut on the sample grid and encoded once in both modes.
A look renders one finished video for sharing instead.
"""
from array import array
import hashlib
import json
from operator import mul
import os
from pathlib import Path
import shutil
import subprocess as sp
import sys
import tempfile
import threading
import uuid

import looks
import smart_cut
from join_parts import (ENCODE, FLAGS, LOCAL, cancelled, checkpoint, monitor, require, run, stamp,
                        streams, validate_grid)
from replay import FF, PROBE
from sound import QUIETER, RATE, ROUTES

MOST_SPANS = 64


def sample(frame, fps):
    return round(frame*RATE/fps)


def recorded_mix(path, names):
    """Measure how loud each isolated track is in the recorded Mix.

    The mixer levels used while recording are not stored in the clip. Without
    them a rebuilt Mix would change tracks that the edit left alone.
    """
    weights = [.5 if name in QUIETER and 'Game' in names else 1. for name in names]
    tracks = []
    for i, name in enumerate(['Mix', *names]):
        # Average both sides explicitly. FFmpeg's own downmix changes the level.
        mono = 'anull' if name == 'Mic' else 'pan=mono|c0=.5*c0+.5*c1'
        pcm = array('h')
        pcm.frombytes(run([FF, '-v', 'error', '-nostdin', *LOCAL, '-i', path, '-map', f'0:a:{i}',
                           '-af', mono, '-ar', '2000', '-f', 's16le', 'pipe:1'], timeout=300))
        tracks.append(pcm)
    count = min(map(len, tracks))
    mix, *tracks = (t[:count] for t in tracks)
    dot = lambda a, b: float(sum(map(mul, a, b)))
    # A track that is practically silent says nothing about its level.
    heard = [i for i, t in enumerate(tracks) if count and dot(t, t)/count > 100]
    rows = [[dot(tracks[i], tracks[j]) for j in heard] + [dot(tracks[i], mix)] for i in heard]
    for c in range(len(rows)):
        pivot = max(range(c, len(rows)), key=lambda r: abs(rows[r][c]))
        rows[c], rows[pivot] = rows[pivot], rows[c]
        if abs(rows[c][c]) < 1:
            return weights
        rows[c] = [v/rows[c][c] for v in rows[c]]
        for r in range(len(rows)):
            if r != c:
                rows[r] = [a-rows[r][c]*b for a, b in zip(rows[r], rows[c])]
    for i, row in zip(heard, rows):
        weights[i] = min(2., max(0., round(row[-1], 2)))
    return weights


def sound_graph(path, source, names, sounds, parts, fps, frames):
    """Return filters and the names of the tracks they produce.

    Parts are (start, end, fades by track name). They cover the same frames as
    the picture, but adjoining ones stay separate so each keeps its own fades.
    """
    routes = [n for n in names if n != 'Mix']
    kept = [n for n in routes if not sounds[n]['muted']]
    changed = any(sounds[n]['muted'] or sounds[n]['level'] != 100
                  or any(any(fades.get(n, ())) for *_, fades in parts) for n in routes)
    graph, labels = [], {}

    def cut(name, label):
        pads = [f'{label}{k}' for k in range(len(parts))]
        graph.append(f'[{source}:a:{names.index(name)}]apad,atrim=end_sample={sample(frames, fps)},'
                     f'asplit={len(parts)}' + ''.join(f'[{p}]' for p in pads))
        for pad, (a, b, fades) in zip(pads, parts):
            start, end = sample(a, fps), sample(b, fps)
            rise, fall = fades.get(name, (0, 0))
            shape = ''
            if rise:
                shape += f',afade=t=in:ss=0:ns={sample(a+rise, fps)-start}'
            if fall:
                at = sample(b-fall, fps)
                shape += f',afade=t=out:ss={at-start}:ns={end-at}'
            graph.append(f'[{pad}]atrim=start_sample={start}:end_sample={end},'
                         f'asetpts=PTS-STARTPTS{shape}[{pad}c]')
        graph.append(''.join(f'[{p}c]' for p in pads) + f'concat=n={len(parts)}:v=0:a=1[{label}]')

    rebuilt = 'Mix' in names and changed and len(kept) > 1
    weights = dict(zip(routes, recorded_mix(path, routes))) if rebuilt else {}
    for i, name in enumerate(kept):
        cut(name, f't{i}x')
        level = sounds[name]['level']/100
        gain = f'volume={level}:precision=float' + (',alimiter=latency=1' if level > 1 else '')
        labels[name] = f'[t{i}]'
        if rebuilt:
            wide = 'pan=stereo|c0=c0|c1=c0,' if name == 'Mic' else ''
            graph.append(f'[t{i}x]asplit=2[t{i}y][t{i}z]')
            graph.append(f'[t{i}y]{gain}[t{i}]')
            graph.append(f'[t{i}z]{wide}volume={weights[name]*level}:precision=float[m{i}]')
        else:
            graph.append(f'[t{i}x]{gain}[t{i}]')
    if len(kept) > 1:
        if rebuilt:
            graph.append(''.join(f'[m{i}]' for i in range(len(kept)))
                         + f'amix=inputs={len(kept)}:normalize=0,alimiter=latency=1[mix]')
        else:
            cut('Mix', 'mix')
        kept.insert(0, 'Mix')
        labels['Mix'] = '[mix]'
    return graph, kept, labels


def faded_parts(found, names, spans):
    """Check that the parts cover exactly the picture's spans."""
    require(len(found) <= MOST_SPANS)
    parts, joined = [], []
    for part in found:
        (a, b), fades = map(int, part['span']), part['fades']
        require(a < b and len(fades) == len(names))
        fades = {n: (int(rise), int(fall)) for n, (rise, fall) in zip(names, fades)}
        require(all(min(f) >= 0 and sum(f) <= b-a for f in fades.values()))
        parts.append((a, b, fades))
        if joined and joined[-1][1] == a:
            joined[-1] = (joined[-1][0], b)
        else:
            joined.append((a, b))
    require(joined == spans)
    return parts


def keyframes(path):
    out = run([PROBE, '-v', 'error', *LOCAL, '-select_streams', 'v:0', '-show_entries',
               'packet=flags', '-of', 'csv=p=0', path], timeout=300)
    return {i for i, line in enumerate(out.split()) if b'K' in line}


def encode(args, frames, fps, timeout, feed=None, cwd=None, source=None):
    """Run FFmpeg, printing progress and stopping when the UI goes away.

    `feed` writes the input video to its pipe. `source` is a finished pipe.
    """
    checkpoint()
    with sp.Popen([*args[:-1], '-progress', 'pipe:1', '-nostats', args[-1]],
                  stdin=sp.PIPE if feed else source or sp.DEVNULL,
                  stdout=sp.PIPE, creationflags=FLAGS, cwd=cwd) as child:
        broken = []

        def supply():
            try:
                with child.stdin as pipe:
                    feed(pipe)
            except InterruptedError:
                pass
            except Exception as error:
                broken.append(error)
                child.kill()
        if feed:
            supplier = threading.Thread(target=supply, daemon=True)
            supplier.start()
        finished = threading.Event()
        late = threading.Event()

        def guard():
            waited = 0
            while not finished.wait(.25):
                waited += .25
                if cancelled.is_set() or waited > timeout:
                    if waited > timeout:
                        late.set()
                    child.kill()
                    return
        watcher = threading.Thread(target=guard, daemon=True)
        watcher.start()
        try:
            shown = -1
            for line in child.stdout:
                key, _, value = line.strip().partition(b'=')
                if key == b'out_time_us' and value.lstrip(b'-').isdigit():
                    done = max(0, min(99, int(value)*fps//(frames*10000)))
                    if done > shown:
                        shown = done
                        print(f'Exporting {done}%', flush=True)
            child.wait()
        finally:
            finished.set()
            watcher.join()
        checkpoint()
        if late.is_set():
            raise sp.TimeoutExpired(args, timeout)
        if feed:
            supplier.join(5)
        if child.returncode or broken:
            raise sp.CalledProcessError(child.returncode or 1, args) from (broken or [None])[0]


def cut_video(source, spans, fps):
    """Filters that join exact frame ranges as [v], and their inputs."""
    graph, inputs = [], []
    for i, (a, b) in enumerate(spans):
        if a:
            inputs += ['-ss', f'{(a-.5)/fps:.6f}']
        inputs += ['-t', f'{(b-a+2)/fps:.6f}', *LOCAL, '-i', source]
        graph.append(f'[{i}:v:0]trim=end_frame={b-a},setpts=N/({fps}*TB)[v{i}]')
    # Number frames after joining. A one-frame span has no known duration, so
    # the next one would otherwise replace it.
    graph.append(''.join(f'[v{i}]' for i in range(len(spans))) + f'concat=n={len(spans)}:v=1:a=0,'
                 f'setpts=N/({fps}*TB),fps={fps}[v]')
    return graph, inputs


class ToolFailed(Exception):
    """The GPU tool could not make the pictures."""


class Finisher:
    """Decoded frames through the GPU tool, as a pipe for the encoder."""

    def __init__(self, inputs, graph, args):
        base = [a if a != '1' else '4' for a in ENCODE]
        self.children = []
        try:
            self.children.append(sp.Popen(
                [*base, *inputs, '-filter_complex', ';'.join([*graph, '[v]format=nv12[raw]']), '-map', '[raw]',
                 '-f', 'rawvideo', 'pipe:1'], stdin=sp.DEVNULL, stdout=sp.PIPE, stderr=sp.DEVNULL,
                creationflags=FLAGS))
            try:
                self.children.append(sp.Popen(args, stdin=self.children[0].stdout, stdout=sp.PIPE,
                                              stderr=sp.DEVNULL, creationflags=FLAGS))
            except OSError:
                raise ToolFailed() from None
            self.children[0].stdout.close()
            self.pipe = self.children[1].stdout
        except BaseException:
            self.__exit__()
            raise

    def __enter__(self):
        return self

    def finish(self):
        """Raise unless the tool made every frame it was asked for."""
        self.pipe.close()
        if self.children[1].wait(30):
            raise ToolFailed()

    def __exit__(self, *_):
        for child in reversed(self.children):
            if child.poll() is None:
                child.kill()
            child.wait()
            if child.stdout:
                child.stdout.close()


def render(*job):
    """One finished video with a single sound track."""
    try:
        finish_video(*job)
    except ToolFailed:
        checkpoint()
        print('Finishing without the GPU tool', flush=True)
        job[-2].unlink(missing_ok=True)
        finish_video(*job, simple=True)


def finish_video(look, source, spans, names, sounds, parts, fps, frames, work, output, timeout, simple=False):
    count = sum(b-a for a, b in spans)
    seconds = count/fps/(look['speed']/100)
    kilobits, short, rate = 0, look['height'], int(min(look['rate'], fps))
    if look['megabytes']:
        kilobits, short, best = looks.budget(look['megabytes'], seconds)
        short, rate = min(short, look['height']), min(rate, best)
    size = looks.canvas(look['shape'], short)
    total = max(1, round(seconds*rate))
    args, inner = looks.finisher(look, size, spans, fps, rate, total, work)
    pictures, cuts = cut_video(source, spans, fps)
    stand_in = ''
    if args and simple:
        stand_in, args = looks.plain(args, work)+',', None
    if args:
        graph = []
        inputs = ['-f', 'rawvideo', '-pix_fmt', 'nv12', '-s', f'{inner[0]}x{inner[1]}', '-r', str(rate),
                  '-color_range', 'tv', '-colorspace', 'bt709', '-i', 'pipe:0']
        first = '[0:v]'
    else:
        graph, inputs = pictures, cuts
        first = f"[v]{stand_in}setpts=PTS/{look['speed']/100},fps={rate},"
    first_audio = 1 if args else len(spans)
    graph.append(first + looks.frame_filters(look, size, inner, work) + '[out]')
    sound = []
    if names:
        inputs += [*LOCAL, '-i', source]
        audio, made, labels = sound_graph(source, first_audio, names, sounds, parts, fps, frames)
        graph += audio
        if made:
            pace = f"{looks.tempo(look['speed']/100)}," if look['speed'] != 100 else ''
            graph.append(f"{labels[made[0]]}{pace}pan=stereo|c0=c0|c1=c{int(made[0] != 'Mic')}[heard]")
            graph += [f'{labels[n]}anullsink' for n in made[1:]]
            sound = ['-map', '[heard]', '-c:a', 'aac', '-b:a', f'{looks.AUDIO if kilobits else 192}k',
                     '-ar', str(RATE)]
    limit = look['megabytes']*1000000
    # Filters may use more threads here. Capture is off during exports.
    base = [a if a != '1' else '6' for a in ENCODE]
    command = lambda: [*base, *inputs, '-filter_complex', ';'.join(graph), '-map', '[out]', *(sound or ['-an']),
                       *looks.encoder(kilobits, rate, short, look['av1']), '-colorspace', 'bt709', '-color_primaries', 'bt709',
                       '-color_trc', 'bt709', '-color_range', 'tv', '-movflags', '+faststart', '-f', 'mp4', output]
    for _ in range(3):
        if args:
            with Finisher(cuts, pictures, args) as frames_in:
                try:
                    encode(command(), total, rate, timeout, cwd=work, source=frames_in.pipe)
                except sp.CalledProcessError:
                    # Without pictures the encoder fails too. Blame the first.
                    frames_in.finish()
                    raise
                frames_in.finish()
        else:
            encode(command(), total, rate, timeout, cwd=work)
        made_size = output.stat().st_size
        if not limit or made_size <= limit:
            break
        kilobits = int(kilobits*limit/made_size*.95)
        output.unlink()
    else:
        raise looks.TooLong()
    print('Checking export', flush=True)
    looks.check(output, size, rate, total, bool(sound), look['av1'])


def publish(source, key, output, target):
    require(stamp(source) == key)
    with output.open('r+b') as saved:
        os.fsync(saved.fileno())
    checkpoint()
    output.rename(target)  # Same volume, non-replacing on Windows.


def export(request):
    source, folder = Path(request['source']), Path(request['folder'])
    fps, frames, copy = int(request['fps']), int(request['frames']), bool(request['copy'])
    spans = [(int(a), int(b)) for a, b in request['spans']]
    require(source.is_absolute() and folder.is_absolute() and folder.is_dir())
    require(0 < len(spans) <= MOST_SPANS and frames > 0)
    end = 0
    for a, b in spans:
        require(end <= a < b <= frames)
        end = b
    key = stamp(source)
    require(key[2] == int(request['bytes']))
    found, names, _ = streams(source, frames)
    require(found == fps)
    sounds = {s['name']: s for s in request['sounds']}
    for name in names:
        if name != 'Mix':
            require(name in ROUTES and 0 <= int(sounds[name]['level']) <= 200)
    parts = [(a, b, {}) for a, b in spans]
    # The same edit always gets the same name, so a repeat cannot duplicate it.
    choices = [source.name, key[2], key[3], fps, spans, copy,
               [(n, bool(sounds[n]['muted']), int(sounds[n]['level'])) for n in names if n != 'Mix']]
    if request.get('parts'):
        parts = faded_parts(request['parts'], [s['name'] for s in request['sounds']], spans)
        choices.append(parts)
    look = looks.read(request['look']) if request.get('look') else None
    if look:
        require(not copy)
        choices.append(look)
    identity = json.dumps(choices)
    kind = 'Edit' if not look else 'Vertical' if look['shape'] == 'tall' else 'Share'
    target = folder / f'{kind}-{hashlib.sha256(identity.encode()).hexdigest()[:16]}.mp4'
    if target.exists():
        raise FileExistsError(target)
    count = sum(b-a for a, b in spans)
    seconds = count/fps
    # Room for a copy, or for the encoder's ceiling.
    room = key[2] if copy else int(seconds*110e6/8)
    if shutil.disk_usage(folder).free < room + 256*1024*1024:
        raise OSError(28, 'Insufficient space')
    print('Preparing export', flush=True)
    graph, inputs, starts = [], [], {0}
    timeout = 180 + int(seconds)*20
    listing = folder / f'.edit-{uuid.uuid4().hex}.ffconcat'
    with tempfile.TemporaryDirectory(dir=folder, prefix='.vesper-edit-') as temp:
        work = Path(temp)
        output = work / 'edit.partial'
        try:
            if look:
                render(look, source, spans, names, sounds, parts, fps, frames, work, output, timeout)
                publish(source, key, output, target)
                return target
            cutter = None
            if copy:
                keys = keyframes(source)
                require(all(a in keys for a, _ in spans))
                # Only this absolute path enters the list. Escape its quotes.
                name = str(source).replace('\\', '/').replace("'", "'\\''")
                with listing.open('x', encoding='utf-8', newline='\n') as f:
                    f.write('ffconcat version 1.0\n')
                    at = 0
                    for a, b in spans:
                        f.write(f"file '{name}'\ninpoint {(a+.25)/fps:.6f}\n"
                                f"outpoint {(b-.25)/fps:.6f}\n")
                        starts.add(at)
                        at += b-a
                inputs = ['-protocol_whitelist', 'file', '-f', 'concat', '-safe', '0',
                          '-auto_convert', '0', '-i', listing]
                step = f'N/({fps}*TB)'
                video = ['-map', '0:v:0', '-c:v', 'copy', '-bsf:v',
                         f'setts=pts={step}:dts={step}:duration=1/({fps}*TB)']
                used = 1
            else:
                try:
                    cutter = smart_cut.Cutter(source, fps, spans)
                    cutter.prepare()
                    starts = cutter.starts()
                except (smart_cut.Unsupported, sp.SubprocessError):
                    checkpoint()
                    cutter = None
            if cutter:
                inputs = ['-f', 'h264', '-r', str(fps), '-i', 'pipe:0']
                video = ['-map', '0:v:0', '-c:v', 'copy']
                used = 1
            elif not copy:
                graph, inputs = cut_video(source, spans, fps)
                used = len(spans)
                video = ['-map', '[v]', '-c:v', 'h264_nvenc', '-preset', 'p4', '-tune', 'hq',
                         '-rc', 'vbr', '-cq', '21', '-b:v', '0', '-maxrate', '100M', '-bufsize', '200M',
                         '-bf', '0', '-g', str(fps), '-profile:v', 'high', '-pix_fmt', 'yuv420p',
                         '-colorspace', 'bt709', '-color_primaries', 'bt709', '-color_trc', 'bt709',
                         '-color_range', 'tv']
            made, maps = [], []
            if names:
                inputs += [*LOCAL, '-i', source]
                audio, made, labels = sound_graph(source, used, names, sounds, parts, fps, frames)
                graph += audio
                for i, name in enumerate(made):
                    maps += ['-map', labels[name], f'-metadata:s:a:{i}', 'handler_name='+name,
                             f'-b:a:{i}', '128k' if name == 'Mic' else '192k',
                             f'-ac:a:{i}', '1' if name == 'Mic' else '2',
                             f'-disposition:a:{i}', 'default' if i == 0 else '0']
                if made:
                    maps += ['-c:a', 'aac', '-ar', str(RATE)]
            if not made:
                maps = ['-an']
            encode([*ENCODE, *inputs, *(['-filter_complex', ';'.join(graph)] if graph else []),
                    *video, *maps, '-video_track_timescale', str(fps*1000), '-f', 'mp4', output],
                   count, fps, timeout, cutter and cutter.feed)
            print('Checking export', flush=True)
            out_fps, out_names, info = streams(output, count)
            require((out_fps, out_names) == (fps, made))
            validate_grid(output, work, fps, count, starts, info[2], timeout)
            publish(source, key, output, target)
        finally:
            listing.unlink(missing_ok=True)
    return target


if __name__ == '__main__':
    if sys.argv[1:2] == ['--weights']:
        # Studio plays the separate tracks at the levels an export would use.
        threading.Thread(target=monitor, daemon=True).start()
        print(json.dumps(recorded_mix(sys.argv[2], sys.argv[3:])))
        sys.exit()
    try:
        order = json.loads(sys.stdin.buffer.readline())
        threading.Thread(target=monitor, daemon=True).start()
        print(f'Saved {export(order).name}', flush=True)
    except InterruptedError:
        sys.exit(6)
    except FileExistsError:
        sys.exit(2)
    except OSError as e:
        sys.exit(3 if e.errno == 28 else 4)
    except looks.TooLong:
        sys.exit(7)
    except (ValueError, KeyError, TypeError, ArithmeticError, sp.SubprocessError):
        sys.exit(5)
