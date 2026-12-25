"""Send the Live scene to a streaming service, a local receiver or a test file.

Runs inside the capture supervisor but shares nothing with the clip path except
read-only audio. The picture comes from stream.exe, FFmpeg encodes it and
rtmp.py sends it. A bounded queue drops packets while the network is too slow,
so the encoder never waits. The stream key is read from Windows Credential
Manager. It is never on a command line, in a log or in a file.
"""
import ctypes as ct
from ctypes import wintypes as wt
import json
import os
from pathlib import Path
import re
import subprocess as sp
import threading
import time
import uuid

from rtmp import Publisher

BIN = Path(__file__).resolve().parent.parent/'target'/'release'
FFMPEG = Path(__file__).resolve().parent.parent/'.tools'/'ffmpeg.exe'
HIDDEN = getattr(sp, 'CREATE_NO_WINDOW', 0)
RATE = 48000
ROUTES = ('Game', 'Mic', 'Discord')
# 40 ms of 16-bit stereo.
CHUNK = RATE//25
SERVERS = {
    'twitch': 'rtmps://ingest.global-contribute.live-video.net:443/app',
    'youtube': 'rtmps://a.rtmps.youtube.com:443/live2',
    'kick': None,
    'custom': None,
}


def address(service, custom):
    """The server to use. Plain RTMP is only allowed on this computer or when
    the user typed it themselves."""
    server = SERVERS[service] or custom.strip()
    if not re.fullmatch(r'rtmps?://[A-Za-z0-9.\-]+(:\d{1,5})?(/[A-Za-z0-9._\-/]*)?', server):
        raise ValueError('address')
    return server.rstrip('/')


def stream_key(service):
    """The saved key from Windows Credential Manager, or nothing."""
    class Credential(ct.Structure):
        _fields_ = [('flags', wt.DWORD), ('type', wt.DWORD), ('name', wt.LPWSTR), ('comment', wt.LPWSTR),
                    ('written', wt.FILETIME), ('size', wt.DWORD), ('blob', ct.c_void_p),
                    ('persist', wt.DWORD), ('count', wt.DWORD), ('attributes', ct.c_void_p),
                    ('alias', wt.LPWSTR), ('user', wt.LPWSTR)]
    api = ct.WinDLL('advapi32')
    found = ct.POINTER(Credential)()
    if not api.CredReadW(f'Vesper/live/{service}', 1, 0, ct.byref(found)):
        return ''
    try:
        return ct.string_at(found.contents.blob, found.contents.size).decode('utf-8', 'ignore').strip()
    finally:
        api.CredFree(found)


class Pipe:
    """A private named pipe that this process writes and FFmpeg reads."""

    def __init__(self, name):
        self.path = f'\\\\.\\pipe\\vesper-{name}-{uuid.uuid4().hex}'
        self.kernel = k = ct.WinDLL('kernel32', use_last_error=True)
        k.CreateNamedPipeW.restype = ct.c_void_p
        # One client, on this computer only.
        self.handle = ct.c_void_p(k.CreateNamedPipeW(self.path, 2 | 0x80000, 8, 1, 65536, 0, 0, None))
        if self.handle.value == ct.c_void_p(-1).value:
            raise ct.WinError(ct.get_last_error())
        self.closed = False

    def accept(self):
        return bool(self.kernel.ConnectNamedPipe(self.handle, None)) or ct.get_last_error() == 535

    def write(self, data):
        done = wt.DWORD()
        return bool(self.kernel.WriteFile(self.handle, bytes(data), len(data), ct.byref(done), None))

    def close(self, threads=()):
        if self.closed:
            return
        self.closed = True
        # Wake a thread that still waits for a client.
        for thread in threads:
            for _ in range(50):
                if not thread.is_alive():
                    break
                try:
                    open(self.path, 'rb').close()
                except OSError:
                    pass
                thread.join(.05)
        self.kernel.CloseHandle(self.handle)


def scene_text(scene, hide=False):
    """The scene as stream.exe reads it. Line breaks cannot come through."""
    flat = lambda value: ' '.join(str(value).split('\n')).replace('\r', '')
    camera = scene.get('camera') or {}
    lines = [f"mode {int(scene.get('mode', 1))}", f"game {int(bool(scene.get('game', True)))}",
             f'hide {int(bool(hide))}',
             f"camera {float(camera.get('x', .96))} {float(camera.get('y', .94))} "
             f"{float(camera.get('size', 30))} {int(bool(camera.get('mirror')))}"]
    if camera.get('device'):
        lines.append('device '+flat(camera['device']))
    if scene.get('image'):
        lines.append('image '+flat(scene['image']))
    return '\n'.join(lines)+'\n'


class Air:
    """At most one stream in a capture session."""

    def __init__(self, folder):
        self.folder = Path(folder)
        self.pid = 0
        self.audio = None
        self.done = threading.Event()
        self.show = None
        self.seen = None
        self.last = None
        self.thread = threading.Thread(target=self.watch, daemon=True)

    def start(self):
        self.thread.start()

    def attach(self, pid, audio):
        """A capture process started, or ended when `pid` is zero."""
        self.pid, self.audio = pid, audio
        show = self.show
        if show:
            show.source(pid)

    def request(self):
        """The app's latest wish, or None when it did not change."""
        file = self.folder/'air.json'
        try:
            stamp = file.stat().st_mtime_ns
            if stamp == self.seen:
                return None
            wish = json.loads(file.read_text(encoding='utf-8'))
            self.seen = stamp
            return wish if isinstance(wish, dict) else None
        except (OSError, ValueError):
            return None

    def watch(self):
        while not self.done.wait(.15):
            wish = self.request()
            show = self.show
            if show and show.over.is_set():
                show.close()
                self.show = show = None
            if not wish:
                continue
            if not wish.get('on'):
                if show:
                    show.close()
                    self.show = None
            elif show:
                show.adjust(wish)
            elif wish.get('start') != self.last:
                # A change that arrives after the end never starts a new stream.
                self.last = wish.get('start')
                try:
                    self.show = Show(self, wish)
                except (OSError, ValueError, KeyError, TypeError) as error:
                    state(self.folder, start=self.last, state='failed', reason=str(error) if isinstance(error, ValueError) else 'start')

    def close(self):
        self.done.set()
        if self.thread.is_alive():
            self.thread.join(15)
        if self.show:
            self.show.close()
            self.show = None


def state(folder, **values):
    temp = folder/'air.new'
    try:
        temp.write_text(json.dumps(values), encoding='utf-8')
        temp.replace(folder/'air.state')
    except OSError:
        pass


class Show:
    """One broadcast, from the first frame to the last."""

    def __init__(self, air, wish):
        self.air = air
        self.over = threading.Event()
        self.stopping = False
        self.lock = threading.Lock()
        self.numbers = dict(start=wish.get('start'), state='connecting', reason='', since=0, reconnects=0, dropped=0, repeated=0,
                            frames=0, kilobits=0, view='', camera='')
        self.children, self.pipes, self.threads = [], [], []
        self.start = None
        self.publisher = None
        self.measured = (time.monotonic(), 0)
        self.began = threading.Event()
        kilobits = int(wish.get('kilobits', 6000))
        if not 1000 <= kilobits <= 20000:
            raise ValueError('bitrate')
        self.adjust(wish)
        file = wish.get('file')
        if file:
            # A rehearsal goes to a file and never touches the network.
            path = Path(file)
            if path.suffix.lower() != '.mp4' or not path.is_absolute() or path.exists():
                raise ValueError('file')
            output = ['-t', str(min(300, max(5, int(wish.get('seconds', 20))))), '-movflags', '+faststart', path]
        else:
            service = wish['service']
            server = address(service, wish.get('server', ''))
            key = stream_key(service)
            if not key:
                raise ValueError('key')
            output = None
        routes = [name for name in ROUTES if name in wish.get('routes', {})
                  and air.audio and any(t.name == name for t in air.audio.tracks)]
        # Services expect an audio track. An unknown route is always silent.
        routes = routes or ['Silence']
        self.routes = routes
        args = [FFMPEG, '-hide_banner', '-loglevel', 'repeat+level+error', '-nostats',
                # Without a CUDA context the encoder needs 240 MB less memory.
                '-init_hw_device', 'd3d11va=gpu:,vendor_id=0x10de', '-filter_hw_device', 'gpu',
                '-f', 'rawvideo', '-pix_fmt', 'nv12', '-s', '1920x1080', '-r', '60', '-color_range', 'tv',
                '-colorspace', 'bt709', '-color_primaries', 'bt709', '-color_trc', 'bt709',
                '-i', 'pipe:0']
        for name in routes:
            pipe = Pipe(name.lower())
            self.pipes.append((name, pipe))
            args += ['-f', 's16le', '-ar', str(RATE), '-ch_layout', 'stereo', '-probesize', '32',
                     '-analyzeduration', '0', '-i', pipe.path]
        if len(routes) > 1:
            args += ['-filter_complex', ''.join(f'[{i+1}:a]' for i in range(len(routes)))
                     + f'amix=inputs={len(routes)}:normalize=0,alimiter=limit=0.95:latency=1[a]', '-map', '0:v', '-map', '[a]']
        else:
            args += ['-map', '0:v', '-map', '1:a']
        args += ['-vf', 'hwupload', '-c:v', 'h264_nvenc', '-surfaces', '8', '-preset', 'p4', '-tune', 'hq', '-profile:v', 'high', '-rc', 'cbr',
                 '-b:v', f'{kilobits}k', '-maxrate', f'{kilobits}k', '-bufsize', f'{kilobits*2}k', '-g', '120',
                 '-bf', '2', '-spatial-aq', '1', '-fps_mode', 'passthrough',
                 '-c:a', 'aac', '-b:a', '160k', '-ar', str(RATE)]
        if output:
            args += output
        else:
            args += ['-flvflags', 'no_duration_filesize', '-f', 'flv', 'pipe:1']
        try:
            prefix = f'Local\\Vesper-{air.folder.name}-air'
            self.program = sp.Popen([BIN/'stream.exe', prefix, air.folder/'air.scene'], stdin=sp.PIPE,
                                    stdout=sp.PIPE, stderr=sp.PIPE, creationflags=HIDDEN)
            self.children.append(self.program)
            self.sender = sp.Popen(list(map(str, args)), stdin=self.program.stdout,
                                   stdout=sp.DEVNULL if file else sp.PIPE,
                                   stderr=sp.PIPE, creationflags=HIDDEN | 0x4000)
            self.children.append(self.sender)
            self.program.stdout.close()
            self.source(air.pid)
            if not file:
                self.publisher = Publisher(server, key, self.network)
                self.run(self.publisher.read, self.sender.stdout)
            for target in (self.follow_program, self.follow_sender):
                self.run(target)
            for name, pipe in self.pipes:
                self.run(self.speak, name, pipe)
        except BaseException:
            self.close()
            raise
        self.publish()

    def run(self, target, *args):
        thread = threading.Thread(target=target, args=args, daemon=True)
        self.threads.append(thread)
        thread.start()

    def source(self, pid):
        try:
            self.program.stdin.write(f'source {pid}\n'.encode())
            self.program.stdin.flush()
        except (OSError, ValueError):
            pass

    def adjust(self, wish):
        """Scene, levels, mute and the away card can change while on air."""
        levels = {}
        for name, level in wish.get('routes', {}).items():
            if name in ROUTES:
                levels[name] = max(0, min(200, int(level)))
        self.levels = levels
        self.quiet = bool(wish.get('quiet')) or bool(wish.get('hide'))
        text = scene_text(wish.get('scene', {}), wish.get('hide'))
        temp = self.air.folder/'air.scene.new'
        temp.write_text(text, encoding='utf-8')
        temp.replace(self.air.folder/'air.scene')

    def publish(self, **values):
        with self.lock:
            self.numbers.update(values)
            state(self.air.folder, **self.numbers)

    def follow_program(self):
        for line in self.program.stderr:
            words = line.decode('ascii', 'replace').split()
            if words[:1] == ['start']:
                self.start = int(words[1])
                self.began.set()
            elif words[:1] == ['view']:
                self.publish(view=words[1])
            elif words[:1] == ['camera']:
                self.publish(camera=words[1])
            elif words[:1] == ['stats']:
                self.publish(frames=int(words[1]), repeated=int(words[2]))
                self.settle()
        self.began.set()

    def settle(self):
        """Once a second: what the network did, or that a rehearsal runs."""
        sender = self.publisher
        if not sender:
            if self.numbers['state'] == 'connecting':
                self.publish(state='live', since=int(time.time()))
            return
        now = time.monotonic()
        then, bytes_then = self.measured
        self.measured = (now, sender.sent)
        self.publish(dropped=sender.queue.dropped if self.numbers['since'] else 0,
                     kilobits=round((sender.sent-bytes_then)*8/1000/max(.1, now-then)))

    def network(self, event):
        if self.stopping:
            return
        since = self.numbers['since']
        if event == 'live':
            self.publish(state='live', reason='', since=since or int(time.time()),
                         reconnects=self.numbers['reconnects']+bool(since))
        elif event == 'lost':
            self.publish(state='reconnecting' if since else 'connecting', reason='network')
        else:
            self.publish(state='failed', reason=event)
            self.over.set()

    def follow_sender(self):
        """The encoder only writes when something is wrong."""
        tail = b''
        for line in self.sender.stderr:
            tail = line
        code = self.sender.wait()
        if not self.stopping and self.numbers['state'] != 'failed':
            if not self.publisher and code == 0:
                self.publish(state='ended')
            else:
                self.publish(state='failed', reason='encoder', detail=tail.decode('utf-8', 'replace').strip()[:200])
        self.over.set()

    def speak(self, name, pipe):
        """Send one route in real time on the clock of the first frame."""
        if not pipe.accept():
            return
        self.began.wait(10)
        if self.start is None or self.over.is_set():
            return
        freq = wt.LARGE_INTEGER()
        clock = wt.LARGE_INTEGER()
        pipe.kernel.QueryPerformanceFrequency(ct.byref(freq))
        cursor = self.start*RATE//freq.value
        gain = level = None
        while not self.over.is_set() and not pipe.closed:
            audio = self.air.audio
            track = next((t for t in audio.tracks if t.name == name), None) if audio else None
            while True:
                pipe.kernel.QueryPerformanceCounter(ct.byref(clock))
                late = clock.value*RATE//freq.value-cursor-CHUNK
                # Packets arrive up to 20 ms late. A silent source sends none.
                if late > RATE//5 or late >= 0 and track and track.live and track.end >= cursor+CHUNK:
                    break
                time.sleep(max(.004, min(.04, -late/RATE)))
            level = 0 if self.quiet else self.levels.get(name, 0)
            data = track.recent(cursor, CHUNK) if track and level else bytes(CHUNK*4)
            if level != 100 and level:
                data = louder(data, level)
            if not pipe.write(data):
                return
            cursor += CHUNK

    def close(self):
        """Stop sending first, then wait for the last bytes to leave."""
        self.stopping = True
        began = self.numbers['since']
        program = getattr(self, 'program', None)
        sender = getattr(self, 'sender', None)
        if program:
            try:
                program.stdin.close()
            except OSError:
                pass
        self.over.set()
        if self.publisher:
            # The last pictures may leave, but a stalled network has to let go.
            self.publisher.close()
        if sender:
            try:
                sender.wait(6)
            except sp.TimeoutExpired:
                sender.kill()
        for child in self.children:
            try:
                child.wait(3)
            except sp.TimeoutExpired:
                child.kill()
                child.wait()
        for thread in self.threads:
            if thread is not threading.current_thread():
                thread.join(2)
        for child in self.children:
            for stream in (child.stdout, child.stderr):
                if stream:
                    stream.close()
        for _, pipe in self.pipes:
            pipe.close(self.threads)
        for thread in self.threads:
            if thread is not threading.current_thread():
                thread.join(2)
        if self.numbers['state'] != 'failed' and sender:
            self.publish(state='ended', since=began)


def louder(data, level):
    """PCM at a percentage of its level, without wrapping around."""
    import array
    samples = array.array('h', bytes(data))
    if level < 100:
        for i, v in enumerate(samples):
            samples[i] = v*level//100
    else:
        for i, v in enumerate(samples):
            samples[i] = max(-32768, min(32767, v*level//100))
    return samples.tobytes()
