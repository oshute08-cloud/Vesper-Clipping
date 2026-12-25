"""Timestamped, bounded replay audio. Only named, explicitly enabled routes."""
from collections import deque
import contextlib
import ctypes as ct
import os
import struct
import subprocess as sp
import threading
import time
import uuid

RATE = 48000
# New routes go last. Unfinished files name their routes by position.
ROUTES = ('Game', 'Mic', 'Discord', 'Media')
QUIETER = ('Discord', 'Media')
# No console host process for each hidden helper.
DETACHED = getattr(sp, 'DETACHED_PROCESS', 0)
# A save can wait behind another one. Keep the older audio only while it may.
SAVE_DELAY = 40
# Covers keyframe alignment, the trailing audio event and save admission.
MARGIN = 4


class Track:
    def __init__(self, name, retention=100, longest=None, muted=None):
        self.muted = muted
        self.retention = retention
        self.name = name
        self.packets = deque(maxlen=(longest or retention)*200)
        self.silence = {}
        self.lock = threading.Lock()
        self.end = self.missing = self.discontinuities = 0
        self.live = False
        self.opened = self.retrying = False
        self.reconnects = self.adjusted = self.ppm = 0
        self.peak = 0
        self.buffered = 0
        # The process that fills this track. Another one takes over once
        # it is connected, so changing the source leaves no real gap.
        self.child = self.next = None
        self.handover = False
        # Sound of the whole PC, while no game is open. Never streamed.
        self.system = False
        self.private = 0

    def quiet(self, size):
        # Reference one copy of silence per packet length. Clock correction
        # varies the length by a few samples only.
        if len(self.silence) < 64:
            return self.silence.setdefault(size, bytes(size))
        return self.silence.get(size) or bytes(size)

    def take(self, child, system):
        with self.lock:
            if system:
                self.private = float('inf')
            elif self.system:
                count, rate = ct.c_int64(), ct.c_int64()
                ct.windll.kernel32.QueryPerformanceCounter(ct.byref(count))
                ct.windll.kernel32.QueryPerformanceFrequency(ct.byref(rate))
                self.private = count.value*RATE//rate.value
            self.handover = self.child is not None
            self.child, self.system = child, system

    def append(self, stamp, position, flags, data, peak=None):
        # Audio timestamps use QPC in 100 ns units. Ignore packets the
        # endpoint explicitly labels untrustworthy instead of shifting time.
        if not stamp or flags & 4:
            self.missing += len(data)//4
            return
        start = (stamp*RATE+5000000)//10000000
        count = len(data)//4
        with self.lock:
            if self.handover:
                # Nothing plays between two sources. That is not lost sound.
                self.handover = False
                gap = start-self.end
                if self.packets and 0 < gap < 5*RATE:
                    self.packets.append((self.end, 0, bytes(gap*4)))
                    self.buffered += gap*4
                    self.end = start
            if self.packets:
                prev, pos, pcm = self.packets[-1]
                # Some process loopbacks return a fixed zero device position.
                if flags & 1 or ((pos or position) and pos+len(pcm)//4 != position):
                    self.discontinuities += 1
                elif abs(start-self.end) <= 2:
                    start = self.end
                if start < prev:
                    self.missing += count
                    return
            self.end = start+count
            if len(self.packets)==self.packets.maxlen:
                self.buffered -= len(self.packets.popleft()[2])
            self.packets.append((start, position, data))
            self.buffered += len(data)
            while self.packets and (self.packets[0][0] < start-self.retention*RATE or self.buffered>self.retention*RATE*4):
                self.buffered -= len(self.packets.popleft()[2])
            if peak is None:  # Compatibility with PCM1 helpers.
                samples = memoryview(data).cast('h')
                peak = max(max(samples), -min(samples))
            self.peak = max(self.peak, peak)

    def read(self, child, system=False):
        if self.child is None:
            self.take(child, system)
        with child.stdout as source:
            version = source.read(4)
            if version not in (b'PCM1', b'PCM2', b'PCM3'):
                return
            packet = struct.Struct({b'PCM1': '<QQII', b'PCM2': '<QQIIQ',
                                    b'PCM3': '<QQIIQQq'}[version])
            if self.child is child:
                self.opened = self.live = version != b'PCM3'
            try:
                while True:
                    header = source.read(packet.size)
                    if len(header) != packet.size:
                        break
                    stamp, position, frames, flags, *peak = packet.unpack(header)
                    if version == b'PCM3':
                        if frames == 0:
                            if peak[0] and self.next is child:
                                self.take(child, system)
                            if self.child is not child:
                                continue
                            with self.lock:
                                self.live = bool(peak[0])
                                self.retrying = not self.live
                                self.peak = 0
                                if self.live:
                                    self.reconnects += int(self.opened)
                                    self.opened = True
                            continue
                        level, raw, ppm = peak
                        if self.child is child:
                            self.ppm = ppm
                            self.adjusted += frames-raw
                        if (self.child is child and not self.live) or not 0 < raw <= RATE or abs(raw-frames)>16:
                            break
                        # Native position counts input frames before correction.
                        position = 0
                        peak = [level]
                    if peak and peak[0] > 32768:
                        break
                    if not 0 < frames <= RATE + (16 if version == b'PCM3' else 0):
                        break
                    pcm = source.read(frames*4)
                    if len(pcm) != frames*4:
                        break
                    if self.child is not child:
                        break  # A newer source has taken over.
                    if self.muted and self.muted.is_set():
                        peak = [0]
                    # The mixer dithers a muted stream by one step (-90 dB).
                    if peak and peak[0] <= 1:
                        pcm = self.quiet(len(pcm))
                    self.append(stamp, position, flags, pcm, *peak)
            finally:
                if self.child is child:
                    self.live = self.retrying = False

    def recent(self, start, count):
        """For a stream. Like `cut` for the last moments, without looking at
        older packets. Silent while the track holds the sound of the PC."""
        found = []
        with self.lock:
            if start < self.private:
                return bytearray(count*4)
            for stamp, _, data in reversed(self.packets):
                if stamp+len(data)//4 <= start:
                    break
                if stamp < start+count:
                    found.append((stamp, data))
        result = bytearray(count*4)
        cursor = 0
        for stamp, data in reversed(found):
            offset = stamp-start
            begin = max(cursor, offset)
            end = min(count, offset+len(data)//4)
            if end > begin:
                result[begin*4:end*4] = data[(begin-offset)*4:(end-offset)*4]
                cursor = end
        return result

    def cut(self, start, count):
        with self.lock:
            packets = list(self.packets)
        result = bytearray(count*4)
        written = cursor = 0
        for stamp, _, data in packets:
            offset = stamp-start
            if offset >= count:
                break
            begin = max(cursor, offset)
            end = min(count, offset+len(data)//4)
            if end > begin:
                result[begin*4:end*4] = data[(begin-offset)*4:(end-offset)*4]
                written += end-begin
                cursor = end
        return result, count-written


def pin_microphone(binary):
    """Resolve the default once per replay session, including video reconnects."""
    if 'Mic' not in os.environ.get('VESPER_AUDIO', '').split(',') or os.environ.get('VESPER_MIC_ID'):
        return
    try:
        result = sp.check_output([binary, '--default'], creationflags=DETACHED,
                                 timeout=3, stderr=sp.DEVNULL)
        os.environ['VESPER_MIC_ID'] = result.decode('utf-16-le').split('\0')[0]
    except (OSError, sp.SubprocessError, UnicodeError):
        os.environ['VESPER_MIC_ID'] = ''


class Audio:
    def __init__(self, history=60, muted=None):
        # Set while the microphone is muted by its shortcut.
        self.muted = muted
        self.steady = history+MARGIN
        self.longest = history+SAVE_DELAY
        self.tracks = []
        self.workers = []
        self.lock = threading.Lock()
        self.timer = None
        self.closed = False

    def hold(self):
        """Keep audio for a queued save. Every new save or part extends this."""
        with self.lock:
            if self.closed:
                return
            if self.timer:
                self.timer.cancel()
            for track in self.tracks:
                track.retention = self.longest
            self.timer = threading.Timer(SAVE_DELAY, self.relax)
            self.timer.daemon = True
            self.timer.start()

    def relax(self):
        # Ignore a timer which fired while a newer hold was replacing it.
        with self.lock:
            if threading.current_thread() is self.timer:
                for track in self.tracks:
                    track.retention = self.steady

    def start(self, binary, pid, born, owner):
        for name in ROUTES:
            if name not in os.environ.get('VESPER_AUDIO', '').split(','):
                continue
            track = Track(name, self.steady, self.longest, self.muted if name == 'Mic' else None)
            self.tracks.append(track)
            if name == 'Mic' and not os.environ.get('VESPER_MIC_ID'):
                continue
            self.launch(track, binary, pid, born, owner)

    def launch(self, track, binary, pid, born, owner):
        try:
            child = sp.Popen([binary, track.name, str(pid), str(born), str(owner), str(os.getpid())],
                             creationflags=DETACHED, stdout=sp.PIPE, stdin=sp.DEVNULL)
        except OSError:
            return
        track.next = child
        worker = threading.Thread(target=track.read, args=(child, track.name == 'Game' and not pid), daemon=True)
        self.workers.append((child, worker))
        worker.start()

    def follow(self, binary, pid, born, owner):
        """Fill the Game track from another game, or from the PC without one."""
        track = next((t for t in self.tracks if t.name == 'Game'), None)
        if not track or self.closed:
            return
        before = track.child
        old = [w for w in self.workers if w[0].args[1] == 'Game']
        self.launch(track, binary, pid, born, owner)
        # Keep the old source until the new one is connected.
        until = time.monotonic()+3
        while track.child is before and time.monotonic() < until and not self.closed:
            time.sleep(.01)
        for child, worker in old:
            child.kill()
            child.wait()
            worker.join(timeout=1)
            self.workers.remove((child, worker))

    def close(self):
        with self.lock:
            self.closed = True
            if self.timer:
                self.timer.cancel()
        for child, worker in self.workers:
            try:
                child.wait(timeout=1)
            except sp.TimeoutExpired:
                child.kill()
                child.wait()
            worker.join(timeout=1)

    def meters(self):
        values = []
        for name in ROUTES:
            track = next((t for t in self.tracks if t.name == name), None)
            if not track:
                values.append(-2)
            else:
                with track.lock:
                    values.append(min(100, track.peak*100//32768) if track.live else (-3 if track.retrying else -1))
                    track.peak = 0
        return ' '.join(map(str, values))

    def snapshot(self, first, last, origin, freq, fps=120):
        start = (origin*RATE+freq//2)//freq + round(first*RATE/fps)
        samples = round((last+1)*RATE/fps)-round(first*RATE/fps)
        # Let the trailing WASAPI event arrive, without delaying the GPU thread.
        limit = time.monotonic()+.085
        while any(t.live and t.end < start+samples for t in self.tracks) and time.monotonic()<limit:
            time.sleep(.004)
        tracks, report = {}, {}
        for t in self.tracks:
            if not t.opened:
                report[t.name] = {'unavailable': True}
                continue
            pcm, gap = t.cut(start, samples)
            report[t.name] = dict(samples=samples, padded=gap, discontinuities=t.discontinuities,
                                  rejected_samples=t.missing, reconnects=t.reconnects,
                                  clock_ppm=t.ppm, corrected_frames=t.adjusted,
                                  connected=t.live)
            tracks[t.name] = pcm
        return tracks, report


# Unidirectional local pipes keep raw voice data out of temporary files.
# The mux process has its own watchdog. Only these per-save workers write to it.
class Feed:
    def __init__(self, data):
        self.path = '\\\\.\\pipe\\vesper-' + uuid.uuid4().hex
        self.data = data
        self.cancel = threading.Event()
        self.sent = False
        self.kernel = k = ct.WinDLL('kernel32', use_last_error=True)
        k.CreateNamedPipeW.restype = ct.c_void_p
        self.handle = ct.c_void_p(k.CreateNamedPipeW(self.path, 2 | 0x80000, 1 | 8, 1,
                                                    262144, 0, 0, None))
        if self.handle.value == ct.c_void_p(-1).value:
            raise ct.WinError(ct.get_last_error())
        self.thread = threading.Thread(target=self.write, daemon=True)
        self.thread.start()

    def write(self):
        k, handle = self.kernel, self.handle
        try:
            while not self.cancel.is_set():
                if k.ConnectNamedPipe(handle, None) or ct.get_last_error() == 535:
                    break
                if ct.get_last_error() != 536:
                    return
                self.cancel.wait(.003)
            offset = 0
            written = ct.c_ulong()
            buf = (ct.c_char*len(self.data)).from_buffer(self.data)
            while offset < len(buf) and not self.cancel.is_set():
                if not k.WriteFile(handle, ct.byref(buf, offset), min(65536, len(buf)-offset),
                                   ct.byref(written), None):
                    return
                offset += written.value
                if not written.value:
                    self.cancel.wait(.002)
            if offset == len(buf):
                self.sent = bool(k.FlushFileBuffers(handle))
        finally:
            k.CloseHandle(handle)

    def close(self):
        self.cancel.set()
        self.thread.join(timeout=1)


@contextlib.contextmanager
def inputs(tracks):
    with contextlib.ExitStack() as stack:
        args, maps, feeds = [], [], []
        for index, (name, data) in enumerate(tracks.items(), 1):
            feed = Feed(data)
            stack.callback(feed.close)
            feeds.append(feed)
            args += ['-f', 's16le', '-ar', '48000', '-ac', '2', '-i', feed.path]
            maps += ['-map', f'{index}:a:0']
        names = list(tracks)
        if len(names)>1:
            sources = ''.join(f'[{i}:a]' for i in range(1,len(names)+1))
            # Keep isolated tracks untouched. Leave room for game sounds when
            # voice chat is present in the default mix.
            defaults = tuple(50 if 'Game' in names and n in QUIETER else 100 for n in ROUTES)
            values = os.environ.get('VESPER_MIX', '').split(',')
            if len(values) == len(ROUTES):
                defaults = tuple(int(v) if v.isascii() and v.isdigit() and len(v)<=3
                                 and int(v)<=200 else default
                                 for v, default in zip(values, defaults))
            gains = dict(zip(ROUTES, defaults))
            weights = ' '.join(str(gains[n]/100) for n in names)
            args += ['-filter_complex', sources+f"amix=inputs={len(names)}:weights='{weights}':normalize=0,"
                     "alimiter=latency=1[mix]"]
            maps = ['-map', '[mix]'] + maps
            names.insert(0, 'Mix')
        for i, name in enumerate(names):
            maps += [f'-metadata:s:a:{i}', 'handler_name='+name, f'-b:a:{i}',
                     '128k' if name=='Mic' else '192k', f'-ac:a:{i}', '1' if name=='Mic' else '2',
                     f'-disposition:a:{i}', 'default' if i==0 else '0']
        if names:
            maps += ['-c:a', 'aac', '-ar', '48000']
        yield args, maps, names
        for feed in feeds:
            feed.thread.join(timeout=1)
            if not feed.sent:
                raise OSError('Audio transfer failed')
