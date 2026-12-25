"""A small RTMP and RTMPS publisher for FLV that FFmpeg has already encoded.

The queue is bounded. When the network is too slow, whole groups of pictures
are dropped, so the reader never holds up the encoder and the picture stays
intact. After a lost connection it starts again on the next key frame.
"""
from collections import deque
import os
import select
import socket
import ssl
import struct
import threading
import time
from urllib.parse import urlsplit

CHUNK = 4096


class Refused(Exception):
    """The service answered and does not want this stream."""


# AMF0, only what publishing needs.
def pack(value):
    if value is None:
        return b'\5'
    if isinstance(value, bool):
        return bytes([1, value])
    if isinstance(value, (int, float)):
        return b'\0'+struct.pack('>d', value)
    if isinstance(value, dict):
        return b'\3'+b''.join(name(k)+pack(v) for k, v in value.items())+b'\0\0\t'
    return b'\2'+name(value)


def name(text):
    data = text.encode()
    return struct.pack('>H', len(data))+data


def unpack(data, limit=64):
    """The values of a command. Unknown types end the list."""
    at = 0

    def text():
        nonlocal at
        size, = struct.unpack_from('>H', data, at)
        at += 2+size
        if at > len(data):
            raise ValueError('text')
        return data[at-size:at].decode('utf-8', 'replace')

    def pairs():
        nonlocal at
        out = {}
        while data[at:at+3] != b'\0\0\t':
            if at >= len(data) or len(out) > 256:
                raise ValueError('object')
            key = text()
            out[key] = value()
        at += 3
        return out

    def value():
        nonlocal at
        kind = data[at]
        at += 1
        if kind == 0:
            at += 8
            return struct.unpack_from('>d', data, at-8)[0]
        if kind == 1:
            at += 1
            return bool(data[at-1])
        if kind == 2:
            return text()
        if kind == 3:
            return pairs()
        if kind in (5, 6):
            return None
        if kind == 8:
            at += 4
            return pairs()
        raise ValueError('type')
    values = []
    try:
        while at < len(data) and len(values) < limit:
            values.append(value())
    except (ValueError, struct.error, IndexError, RecursionError):
        pass
    return values


class Connection:
    def __init__(self, server, key, timeout=10):
        parts = urlsplit(server)
        secure = parts.scheme == 'rtmps'
        self.key = key
        self.app = parts.path.strip('/')
        self.url = f'{parts.scheme}://{parts.netloc}/{self.app}'
        self.socket = socket.create_connection((parts.hostname, parts.port or (443 if secure else 1935)), timeout)
        try:
            self.socket.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
            if secure:
                # Checks the certificate against the ones Windows trusts.
                self.socket = ssl.create_default_context().wrap_socket(self.socket, server_hostname=parts.hostname)
            self.socket.settimeout(timeout)
            self.inward = bytearray()
            self.streams = {}
            self.size = 128
            self.window = 2500000
            self.received = self.acknowledged = 0
            self.commands = deque()
            self.stream = 1
            self.open()
        except BaseException:
            self.socket.close()
            raise

    # Reading
    def take(self, count):
        while len(self.inward) < count:
            data = self.socket.recv(65536)
            if not data:
                raise ConnectionError('closed')
            self.received += len(data)
            self.inward += data
        out = bytes(self.inward[:count])
        del self.inward[:count]
        return out

    def message(self):
        """Read one chunk. Returns a message when that completed it."""
        first = self.take(1)[0]
        kind, channel = first >> 6, first & 63
        if channel == 0:
            channel = 64+self.take(1)[0]
        elif channel == 1:
            channel = 64+int.from_bytes(self.take(2), 'little')
        if len(self.streams) > 64:
            raise ConnectionError('channels')
        state = self.streams.setdefault(channel, dict(size=0, type=0, long=False, data=bytearray()))
        if kind < 3:
            head = self.take((11, 7, 3)[kind])
            state['long'] = head[:3] == b'\xff\xff\xff'
            if kind < 2:
                state['size'] = int.from_bytes(head[3:6], 'big')
                state['type'] = head[6]
        if state['long']:
            self.take(4)
        if state['size'] > 1 << 20:
            raise ConnectionError('size')
        state['data'] += self.take(min(self.size, state['size']-len(state['data'])))
        if len(state['data']) < state['size']:
            return None
        data, state['data'] = bytes(state['data']), bytearray()
        return state['type'], data

    def handle(self):
        found = self.message()
        if self.received-self.acknowledged > self.window//2:
            self.acknowledged = self.received
            self.send(2, 3, 0, struct.pack('>I', self.received & 0xffffffff))
        if not found:
            return
        kind, data = found
        if kind == 1 and len(data) >= 4:
            self.size = max(1, min(1 << 20, int.from_bytes(data[:4], 'big') & 0x7fffffff))
        elif kind == 5 and len(data) >= 4:
            self.window = max(65536, int.from_bytes(data[:4], 'big'))
        elif kind == 4 and data[:2] == b'\0\6':
            self.send(2, 4, 0, b'\0\7'+data[2:6])
        elif kind in (17, 20):
            values = unpack(data[1:] if kind == 17 else data)
            if values and values[0] == 'onStatus':
                info = values[-1] if isinstance(values[-1], dict) else {}
                if info.get('level') == 'error':
                    raise Refused(str(info.get('code', '')))
            self.commands.append(values)

    def listen(self):
        """Answer everything that has already arrived, without waiting."""
        while self.inward or getattr(self.socket, 'pending', int)() or select.select([self.socket], [], [], 0)[0]:
            self.handle()

    def answer(self, check):
        limit = time.monotonic()+10
        while time.monotonic() < limit:
            while self.commands:
                values = self.commands.popleft()
                if values[:1] == ['_error'] and values[1:2] != [2.0] and values[1:2] != [3.0]:
                    raise Refused('error')
                if check(values):
                    return values
            self.handle()
        raise ConnectionError('no answer')

    # Writing
    def send(self, channel, kind, stamp, data, stream=0):
        stamp &= 0xffffffff
        late = stamp >= 0xffffff
        extra = struct.pack('>I', stamp) if late else b''
        out = [bytes([channel]), (0xffffff if late else stamp).to_bytes(3, 'big'), len(data).to_bytes(3, 'big'),
               bytes([kind]), struct.pack('<I', stream), extra, data[:CHUNK]]
        for at in range(CHUNK, len(data), CHUNK):
            out += [bytes([0xc0 | channel]), extra, data[at:at+CHUNK]]
        self.socket.sendall(b''.join(out))

    def command(self, *values, stream=0):
        self.send(3 if not stream else 8, 20, 0, b''.join(map(pack, values)), stream)

    def open(self):
        first = struct.pack('>II', 0, 0)+os.urandom(1528)
        self.socket.sendall(b'\3'+first)
        reply = self.take(1537)
        if reply[0] != 3:
            raise ConnectionError('handshake')
        self.socket.sendall(reply[1:])
        self.take(1536)
        self.send(2, 1, 0, struct.pack('>I', CHUNK))
        self.command('connect', 1, dict(app=self.app, type='nonprivate', flashVer='FMLE/3.0 (compatible; Vesper)',
                                        tcUrl=self.url))
        self.answer(lambda v: v[:2] == ['_result', 1.0])
        self.command('releaseStream', 2, None, self.key)
        self.command('FCPublish', 3, None, self.key)
        self.command('createStream', 4, None)
        made = self.answer(lambda v: v[:2] == ['_result', 4.0])
        self.stream = int(made[3])
        self.command('publish', 5, None, self.key, 'live', stream=self.stream)
        self.answer(lambda v: v[0] == 'onStatus' and isinstance(v[-1], dict)
                    and v[-1].get('code') == 'NetStream.Publish.Start')

    def close(self):
        try:
            self.command('FCUnpublish', 6, None, self.key)
            self.command('deleteStream', 7, None, self.stream)
            self.socket.shutdown(socket.SHUT_WR)
        except OSError:
            pass
        self.socket.close()


def tags(source):
    """FLV tags as (type, milliseconds, data)."""
    def exactly(count):
        data = source.read(count)
        if len(data) != count:
            raise EOFError
        return data
    try:
        if exactly(13)[:3] != b'FLV':
            return
        while True:
            head = exactly(11)
            size = int.from_bytes(head[1:4], 'big')
            stamp = int.from_bytes(head[4:7], 'big') | head[7] << 24
            data = exactly(size)
            exactly(4)
            yield head[0], stamp, data
    except EOFError:
        return


def is_header(kind, data):
    return kind in (8, 9) and len(data) > 1 and data[1] == 0 and (kind == 9 or data[0] >> 4 == 10)


def is_key(kind, data):
    return kind == 9 and data[:1] and data[0] >> 4 == 1 and not is_header(kind, data)


class Queue:
    """A few seconds of packets. Full means the network is too slow."""

    def __init__(self, milliseconds=4000):
        self.limit = milliseconds
        self.ready = threading.Condition()
        self.items = deque()
        self.headers = {}
        self.meta = None
        self.dropped = 0
        self.waiting = True
        self.ended = False

    def put(self, kind, stamp, data):
        with self.ready:
            if kind == 18:
                self.meta = data
            elif is_header(kind, data):
                self.headers[kind] = data
            else:
                if self.items and stamp-self.items[0][1] > self.limit:
                    self.restart()
                if self.waiting:
                    if not is_key(kind, data):
                        self.dropped += kind == 9
                        return
                    self.waiting = False
                self.items.append((kind, stamp, data))
                self.ready.notify()

    def restart(self):
        """Throw everything away and go on at the next key frame."""
        with self.ready:
            self.dropped += sum(item[0] == 9 for item in self.items)
            self.items.clear()
            self.waiting = True

    def get(self, timeout):
        with self.ready:
            if not self.items and not self.ended:
                self.ready.wait(timeout)
            return self.items.popleft() if self.items else None

    def end(self):
        with self.ready:
            self.ended = True
            self.ready.notify_all()


class Publisher:
    """Sends a queue to one server until it ends. `event` gets the states
    live, lost and refused."""

    def __init__(self, server, key, event, waits=(1, 2, 4, 8, 15)):
        self.server, self.key, self.event, self.waits = server, key, event, waits
        self.queue = Queue()
        self.stop = threading.Event()
        self.sent = 0
        self.thread = threading.Thread(target=self.run, daemon=True)
        self.thread.start()

    def read(self, source):
        for tag in tags(source):
            self.queue.put(*tag)
        self.queue.end()

    def run(self):
        failures = refusals = 0
        ever = False
        while not self.stop.is_set() and not self.queue.ended:
            link = None
            try:
                link = Connection(self.server, self.key)
                self.queue.restart()
                self.event('live')
                # A long stream may lose its connection many times.
                ever, failures, refusals = True, 0, 0
                self.pump(link)
                link.close()
                return
            except Refused:
                refusals += 1
                # Services refuse a reconnection until the old one times out.
                if not ever or refusals > 8:
                    self.event('refused')
                    return
            except ssl.SSLCertVerificationError:
                self.event('certificate')
                return
            except (OSError, ConnectionError, IndexError, TypeError, ValueError, struct.error):
                pass
            finally:
                if link:
                    link.socket.close()
            self.event('lost')
            if self.stop.wait(self.waits[min(failures, len(self.waits)-1)]):
                return
            failures += 1

    def pump(self, link):
        origin = None
        spoken = {}
        while not self.stop.is_set():
            item = self.queue.get(.25)
            link.listen()
            if not item:
                if self.queue.ended:
                    return
                continue
            kind, stamp, data = item
            if origin is None:
                origin = stamp
                if self.queue.meta:
                    link.send(4, 18, 0, pack('@setDataFrame')+self.queue.meta, link.stream)
            # Again after a new encoder start, which can change them.
            header = self.queue.headers.get(kind)
            if header is not None and spoken.get(kind) is not header:
                spoken[kind] = header
                link.send(4 if kind == 8 else 6, kind, max(0, stamp-origin), header, link.stream)
            link.send(4 if kind == 8 else 6, kind, max(0, stamp-origin), data, link.stream)
            self.sent += len(data)

    def close(self, patience=3):
        self.queue.end()
        self.thread.join(patience)
        self.stop.set()
        self.thread.join(2)
