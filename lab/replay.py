"""M2 replay transport and MP4 writer. Save marks are inclusive frame slots."""
import argparse
import csv
import ctypes
from collections import deque
import shutil
from datetime import datetime
from fractions import Fraction
import json
import os
from pathlib import Path
import re
import subprocess as sp
import threading
import time
import uuid

from measure import packet_grid
import sound

ROOT = Path(__file__).resolve().parents[1]
BIN = ROOT / 'target' / 'release'
FF = ROOT / '.tools' / 'ffmpeg.exe'
PROBE = FF.with_name('ffprobe.exe')
# Detached helpers need no console host. Each one costs a few megabytes.
HIDDEN = getattr(sp, 'DETACHED_PROCESS', 0)


def writer_flags():
    # Validation, audio encoding and muxing can yield CPU time during play.
    if os.environ.get('VESPER_GAME_FIRST') == '1':
        return HIDDEN | getattr(sp, 'BELOW_NORMAL_PRIORITY_CLASS', 0)
    return HIDDEN


def ticks():
    if os.name != 'nt':
        return time.perf_counter_ns()
    value = ctypes.c_longlong()
    if not ctypes.windll.kernel32.QueryPerformanceCounter(ctypes.byref(value)):
        raise ctypes.WinError()
    return value.value


def validate(path, frames, fps=120):
    info = json.loads(sp.check_output([
        PROBE, '-v', 'error', '-protocol_whitelist', 'file', '-f', 'mov', '-select_streams', 'v:0', '-show_entries',
        'stream=time_base,codec_name,width,height,has_b_frames,duration_ts:packet=pts,dts,duration,flags,pos,size',
        '-of', 'json', path], timeout=20, creationflags=writer_flags()))
    grid = packet_grid(info, Fraction(frames, fps), fps)
    s = grid['stream']
    if (grid['grid_errors'] or not grid['expected_packet_count']
            or (s['codec_name'], s['width'], s['height'], s['has_b_frames']) != ('h264', 1920, 1080, 0)
            or int(s['duration_ts']) * Fraction(s['time_base']) != Fraction(frames, fps)
            or 'K' not in info['packets'][0]['flags']):
        raise ValueError('Unexpected replay stream or timeline')
    limit = path.stat().st_size
    end = 0
    for packet in info['packets']:
        start, size = int(packet['pos']), int(packet['size'])
        if start < end or size <= 0 or start + size > limit:
            raise ValueError('Invalid MP4 packet extent')
        end = start + size
    for index in {0, frames-1}:
        # Seek just before the requested PTS to avoid rounding past the end.
        pixel = sp.check_output([
            FF, '-v', 'error', '-xerror', '-nostdin', '-threads', '1', '-ss', str(max(0, index-.25)/fps),
            '-protocol_whitelist', 'file', '-f', 'mov', '-i', path, '-frames:v', '1', '-vf', 'crop=2:2:0:0,format=gray',
            '-f', 'rawvideo', 'pipe:1'], timeout=15, creationflags=writer_flags())
        if len(pixel) != 4:
            raise ValueError('Replay boundary did not decode')
    return grid


def validate_clip(temp, frames, fps, names):
    report = validate(temp, frames, fps)
    if names:
        streams = json.loads(sp.check_output([
            PROBE, '-v', 'error', '-protocol_whitelist', 'file', '-f', 'mov', '-select_streams', 'a', '-show_streams',
            '-of', 'json', temp], timeout=10, creationflags=writer_flags()))['streams']
        if len(streams) != len(names):
            raise ValueError('Missing audio stream')
        for name, stream in zip(names, streams):
            if (stream['codec_name'] != 'aac' or stream['sample_rate'] != '48000'
                    or stream['channels'] != (1 if name == 'Mic' else 2)
                    or stream['tags']['handler_name'] != name
                    or abs(float(stream['duration'])-frames/fps) > .022
                    or abs(float(stream['start_time'])) > .002):
                raise ValueError('Invalid audio track')
        report['tracks'] = names
    return report


def mux(source, size, path, frames, batch=262144, tracks=None, fps=120):
    stamps = {'writer': ticks()}
    if path.exists():
        raise FileExistsError(path)
    live = re.fullmatch(r'(?:Vesper|Recording-[0-9]+)-[0-9]+-[0-9]+', path.stem)
    mask = sum(1 << i for i, name in enumerate(sound.ROUTES) if name in (tracks or {}))
    metadata = f'-v1-{frames}-{fps}-{mask}' if live else ''
    temp = path.with_name(f'.{path.stem}{metadata}-{uuid.uuid4().hex}.partial')
    started = time.perf_counter()
    checked = False
    try:
        with sound.inputs(tracks or {}) as (inputs, maps, names), sp.Popen([
                       FF, '-v', 'error', '-xerror', '-nostdin', '-n', '-f', 'h264',
                       '-r', str(fps), '-i', 'pipe:0', *inputs, '-map', '0:v:0', *maps, '-c:v', 'copy',
                       '-video_track_timescale', str(fps*1000), '-f', 'mp4', temp],
                      stdin=sp.PIPE, creationflags=writer_flags()) as writer:
            watchdog = threading.Timer(30, writer.kill)
            watchdog.start()
            try:
                with writer.stdin as pipe:
                    while size:
                        block = source.read(min(batch, size))
                        if not block:
                            raise EOFError('Truncated snapshot')
                        pipe.write(block)
                        size -= len(block)
                if writer.wait(timeout=30):
                    raise RuntimeError('MP4 stream copy failed')
            finally:
                watchdog.cancel()
        stamps['muxed'] = ticks()
        with temp.open('r+b') as file:
            os.fsync(file.fileno())
        stamps['flushed'] = ticks()
        report = validate_clip(temp, frames, fps, names)
        stamps['validated'] = ticks()
        checked = True
        # Windows rename is non-replacing. Preserve validated partials on failure.
        if os.name == 'nt':
            temp.rename(path)
        else:
            os.link(temp, path)
            temp.unlink()
        stamps['published'] = ticks()
        return dict(report, file=path.name, qpc=stamps, ready_ms=round((time.perf_counter()-started)*1000, 2))
    finally:
        # A completed mux may still need validation after a drive interruption.
        if not checked and not (live and 'muxed' in stamps):
            temp.unlink(missing_ok=True)


def check_receipts(native, clips):
    frequency = native['frequency']
    origin = native['origin']
    accepted = []
    for i, event in enumerate(native['hotkeys'], 1):
        elapsed = event['qpc'] - origin
        expected = -1 if elapsed < 0 else (elapsed*120 + frequency-1)//frequency
        if event['id'] != i or event['slot'] != expected or event['ack_qpc'] < event['qpc']:
            raise ValueError('Invalid F8 timestamp or sequence')
        event['admission_ms'] = (event['ack_qpc'] - event['qpc'])*1000/frequency
        if event['status'] == 'accepted':
            accepted.append(event['slot'])
    if accepted != [clip['last'] for clip in clips]:
        raise ValueError('F8 acknowledgements do not match saved clips')


def measure_saves(native, clips, rows):
    events = {e['slot']: e for e in native.get('hotkeys', []) if e['status'] == 'accepted'}
    by_slot = {clip['last']: clip for clip in clips}
    frequency = native['frequency']
    for row in rows:
        slot = int(row['slot'])
        clip = by_slot.pop(slot, None)
        if clip is None:
            continue
        event = events.get(slot)
        packet = int(row['ready_qpc'])
        stages = [('queue', packet)]
        if event:
            if event.get('ack_qpc', event['qpc']) > packet:
                raise ValueError('Encoder completion predates F8 admission')
            stages.insert(0, ('final_packet', event['qpc']))
        stamps = clip['qpc']
        stages.extend((name, stamps[key]) for name, key in [
            ('stream_copy', 'writer'), ('flush', 'muxed'), ('validation', 'flushed'),
            ('publish', 'validated'), ('end', 'published')])
        durations = {}
        for (name, start), (_, end) in zip(stages, stages[1:]):
            if end < start:
                raise ValueError('Out-of-order replay timings')
            durations[name] = round((end-start)*1000/frequency, 4)
        if event:
            durations['dispatch_to_ready'] = round((stamps['published']-event['qpc'])*1000/frequency, 4)
        clip['timing_ms'] = durations
    if by_slot:
        raise ValueError('Missing encoder completion for replay')


class Payload:
    """A failed mux may leave part of this clip ahead of the next header."""
    def __init__(self, source, size):
        self.source = source
        self.remaining = size

    def read(self, size):
        if not self.remaining:
            return b''
        data = self.source.read(min(size, self.remaining))
        if not data:
            raise EOFError('Truncated live snapshot')
        self.remaining -= len(data)
        return data

    def drain(self):
        while self.remaining:
            self.read(262144)


class Trimmed:
    """The last whole seconds of a snapshot. Earlier groups are skipped.

    Every group starts with a sequence header, so nothing is decoded.
    """
    def __init__(self, source, size, skip, batch=1 << 20):
        self.source = source
        self.held = b''
        left = size
        found = 0
        tail = b''
        while True:
            data = source.read(min(batch, left))
            if not data:
                raise ValueError('The snapshot has fewer keyframes than expected')
            left -= len(data)
            block = tail+data
            at = 0
            while True:
                at = block.find(b'\x00\x00\x01', at)
                if at < 0 or at+3 >= len(block):
                    break
                if block[at+3] & 31 == 7:
                    found += 1
                    if found == skip+1:
                        break
                at += 3
            if found == skip+1:
                start = at
                # A start code can have one more zero, and a delimiter before it.
                while start and block[start-1] == 0:
                    start -= 1
                mark = block.rfind(b'\x00\x00\x01\x09', max(0, start-8), start)
                if mark >= 0:
                    start = mark
                    while start and block[start-1] == 0:
                        start -= 1
                self.held = block[start:]
                self.remaining = len(self.held)+left
                return
            # A header or its delimiter can continue in the next block.
            tail = block[-16:]
            # Do not count the same header again.
            if at < 0:
                last = tail.rfind(b'\x00\x00\x01')
                if last >= 0 and last+3 < len(tail) and tail[last+3] & 31 == 7:
                    found -= 1

    def read(self, size):
        if self.held:
            data, self.held = self.held[:size], self.held[size:]
        else:
            data = self.source.read(min(size, self.remaining))
        self.remaining -= len(data)
        return data


def receive_live(source, folder, event, batch=262144, session=None, audio=None, fps=120, history=60,
                 extras=None):
    recent = deque(maxlen=128)
    saved = failed = 0
    previous = part_end = -1
    while True:
        header = source.readline(192)
        end = re.fullmatch(rb'END (\d+) (\d+)\n', header)
        if end:
            break
        part = header.startswith(b'PART ')
        match = re.fullmatch(rb'(?:LIVE|PART) (\d+) (\d+) (\d+) (\d+) (\d+) (\d+) (\d+)(?: (\d+))?\n', header)
        if not match:
            raise ValueError('Invalid live replay stream')
        # Replay can restart during a recording. Clips begin no earlier than that.
        first, last, size, mark, ready, origin, freq, floor = (int(v or 0) for v in match.groups())
        if part:
            valid = (session and part_end < first <= last and first % fps == 0
                     and last-first < 10*fps)
            part_end = last
        else:
            valid = (previous < last and floor % fps == 0 and floor <= last
                     and first == max(floor, max(0, last+1-history*fps)//fps*fps))
            previous = last
        if (not valid or last >= 2**31
                or not 0 < size <= 480000000 or freq <= 0 or not origin <= mark <= ready
                or (mark-origin)*fps > last*freq or (mark-origin)*fps <= (last-1)*freq):
            raise ValueError('Invalid live replay timing or extent')
        if part and audio:
            audio.hold()
        snapshot = payload = Payload(source, size)
        kept = extras.shorten(first, last, fps) if extras and not part else first
        # Keep UI events ASCII-only. The destination folder can contain Unicode.
        filename = (f'Vesper-{session}-{last}.mp4' if session else f'replay-{last}.mp4')
        if part:
            filename = f'Recording-{session}-{first}-{last}.mp4'
        path = folder / filename
        try:
            if kept > first:
                payload = Trimmed(snapshot, size, (kept-first)//fps)
                first, size = kept, payload.remaining
            # Budget every AAC stream, including Mix, for the actual save length.
            routes = len(audio.tracks) if audio else 0
            seconds = (last-first+fps)//fps
            reserve = 2_000_000 + (routes+int(routes>1))*seconds*32_000
            if shutil.disk_usage(folder).free < size+reserve:
                raise OSError(28, 'Insufficient free space')
            if audio and audio.tracks:
                tracks, diagnostics = audio.snapshot(first,last,origin,freq,fps)
                clip = mux(payload, size, path, last-first+1, batch, tracks, fps)
                clip['audio'] = diagnostics
                del tracks
            else:
                clip = mux(payload, size, path, last-first+1, batch, fps=fps)
        except (OSError, sp.SubprocessError, ValueError, RuntimeError, KeyError) as error:
            # Keep the reader aligned without retaining a second copy of the clip.
            snapshot.drain()
            failed += 1
            if part:
                event('part-failed')
            else:
                event('low-space' if getattr(error, 'errno', None) == 28 else 'save-failed')
            continue
        if payload.remaining or snapshot.remaining:
            raise ValueError('Writer returned without consuming the snapshot')
        clip.update(first=first, last=last, bytes=size)
        measure_saves(dict(frequency=freq, hotkeys=[dict(status='accepted', slot=last, qpc=mark)]), [clip],
                      [dict(slot=last, ready_qpc=ready)])
        saved += 1
        recent.append(clip)
        if extras:
            extras.note(path.name, first, last, origin, freq, fps)
        event('ready '+path.name)
        # Keep failures visible even if a disconnected source recovered by save time.
        gaps = [name for name, info in clip.get('audio', {}).items()
                if info.get('unavailable') or info.get('padded', 0) >= 4800]
        if gaps:
            event('audio-gap '+' '.join(gaps))
    allocated, live = map(int, end.groups())
    native = json.load(source)
    if (native['converted'] != native['encoder']['packets'] or native['converted'] != native['slots']
            or not 0 <= live <= allocated <= 504000000):
        raise ValueError('Incomplete live session')
    return dict(clips=list(recent), saved=saved, failed=failed, allocated=allocated,
                live=live, native=native, mode='continuous')


def receive(source, folder, marks, batch, published=None):
    clips = []
    while True:
        header = source.readline(128)
        end = re.fullmatch(rb'END (\d+) (\d+)\n', header)
        if end:
            break
        match = re.fullmatch(rb'CLIP (\d+) (\d+) (\d+)\n', header)
        if not match:
            raise ValueError('Incomplete replay stream')
        first, last, size = map(int, match.groups())
        if (len(clips) >= 128 or last >= 14400 or (clips and last <= clips[-1]['last'])
                or (marks is not None and len(clips) >= len(marks))):
            raise ValueError('Unexpected replay sequence')
        mark = last if marks is None else marks[len(clips)]
        if (first != max(0, mark+1-7200)//120*120 or last != mark
                or not 0 < size <= 480000000):
            raise ValueError('Unexpected save range')
        report = mux(source, size, folder / f'replay-{mark}.mp4', last-first+1, batch)
        clips.append(dict(report, first=first, last=last, bytes=size))
        if published:
            published(report['file'])
        print('Ready', clips[-1], flush=True)
    if marks is not None and len(clips) != len(marks):
        raise ValueError('Incomplete replay session')
    allocated, live = map(int, end.groups())
    native = json.load(source)
    if marks is None:
        check_receipts(native, clips)
    return dict(clips=clips, allocated=allocated, live=live, native=native)


def run(seconds, marks, batch, mode=None):
    folder = ROOT / 'runs' / datetime.now().strftime('M2-%Y%m%d-%H%M%S-%f')
    folder.mkdir(parents=True)
    print(folder, flush=True)
    with sp.Popen([BIN / 'counter.exe', '240', str(seconds+5), folder / 'trace.csv', '--levels'],
                  stdout=sp.PIPE, text=True, creationflags=HIDDEN) as counter:
        for line in counter.stdout:
            match = re.match(r'hwnd=(\d+)', line)
            if match:
                break
        else:
            raise RuntimeError('Synthetic counter unavailable')
        time.sleep(1)
        command = [BIN / 'wgc.exe', match[1], str(counter.pid), str(seconds), '2', '20000',
                   folder / 'wgc.csv', '--replay', '6', '1', '0', 'cs16', mode or ','.join(map(str, marks))]
        with sp.Popen(command, stdout=sp.PIPE, creationflags=HIDDEN) as capture:
            watchdog = threading.Timer(seconds+65, capture.kill)
            watchdog.start()
            try:
                report = receive(capture.stdout, folder, None if mode else marks, batch)
                report['mode'] = mode or 'scheduled'
                if mode == 'test-f8' and len(report['clips']) != 2:
                    raise RuntimeError('Expected two simulated F8 saves')
                if capture.wait(timeout=5) or report['native']['converted'] != seconds*120:
                    raise RuntimeError('Incomplete native session')
            finally:
                watchdog.cancel()
        if counter.wait(timeout=10) or (folder / 'native.h264').exists():
            raise RuntimeError('Unexpected counter or continuous output')
    with (folder / 'encode.csv').open() as trace:
        measure_saves(report['native'], report['clips'], csv.DictReader(trace))
    (folder / 'replay.json').write_text(json.dumps(report, indent=2))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--seconds', type=int, default=5)
    group = parser.add_mutually_exclusive_group()
    group.add_argument('--marks', type=int, nargs='+', default=[239, 269])
    group.add_argument('--f8', dest='mode', action='store_const', const='f8',
                       help='Temporarily register global F8 while capturing only the synthetic window')
    group.add_argument('--test-f8', dest='mode', action='store_const', const='test-f8',
                       help='Send two local test messages without registering a global key')
    parser.add_argument('--batch', type=int, choices=[262144, 1048576], default=262144)
    args = parser.parse_args()
    if args.mode:
        if not 2 <= args.seconds <= 120:
            parser.error('Use 2–120 seconds for F8 mode')
    elif not (1 <= args.seconds <= 120 and args.marks == sorted(set(args.marks))
            and 0 <= args.marks[0] <= args.marks[-1] < args.seconds*120 and len(args.marks) <= 32):
        parser.error('Specify 1–120 seconds and up to 32 increasing slot numbers in that range')
    run(args.seconds, args.marks, args.batch, args.mode)
