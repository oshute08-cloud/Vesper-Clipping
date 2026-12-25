"""Cut a recording on any frame while keeping almost all of its own packets.

A cut that starts between keyframes needs a new keyframe. Only the frames from
the cut to the next recorded keyframe are encoded again. Everything after it is
copied byte for byte, so it stays exactly as recorded and costs no encoding.
"""
from concurrent.futures import ThreadPoolExecutor
import re
import subprocess as sp

from join_parts import FLAGS, LOCAL, checkpoint, run
from replay import FF, PROBE

START = b'\0\0\0\1'
# An access unit delimiter keeps two neighbouring keyframes apart.
DELIMITER = START + b'\x09\xf0'
SPS, PPS = 7, 8
HEADS = 3


class Unsupported(Exception):
    """The recording needs a full encode instead."""


class Bits:
    def __init__(self, data):
        # Remove the emulation prevention bytes.
        self.data = data.replace(b'\0\0\x03', b'\0\0')
        self.at = 0

    def take(self, count):
        value = 0
        for _ in range(count):
            byte = self.at >> 3
            if byte >= len(self.data):
                raise Unsupported()
            value = value << 1 | self.data[byte] >> (7-self.at % 8) & 1
            self.at += 1
        return value

    def golomb(self):
        zeros = 0
        while not self.take(1):
            zeros += 1
            if zeros > 31:
                raise Unsupported()
        return (1 << zeros) - 1 + self.take(zeros)


def picture_rules(sps):
    """Everything a decoder needs to read slices. Leaves out display hints."""
    bits = Bits(sps[1:])
    rules = [bits.take(8), bits.take(8), bits.take(8), bits.golomb()]
    if rules[0] != 100:
        raise Unsupported()
    # Chroma, two depths, bypass and scaling lists.
    rules += [bits.golomb(), bits.golomb(), bits.golomb(), bits.take(1), bits.take(1)]
    if rules[-1] or rules[4] != 1:
        raise Unsupported()
    rules += [bits.golomb(), bits.golomb()]
    if rules[-1] == 0:
        rules.append(bits.golomb())
    elif rules[-1] == 1:
        raise Unsupported()
    # References, gaps, width, height, frame coding, inference and cropping.
    rules += [bits.golomb(), bits.take(1), bits.golomb(), bits.golomb(), bits.take(1)]
    if not rules[-1]:
        raise Unsupported()
    rules += [bits.take(1), bits.take(1)]
    if rules[-1]:
        rules += [bits.golomb() for _ in range(4)]
    return rules


def split(stream):
    """The units of a stream with start codes."""
    return [u for u in re.split(rb'\x00\x00\x00?\x01', stream) if u]


def kind(unit):
    return unit[0] & 31


def layout(path):
    """Position, size and keyframe flag of every picture."""
    out = run([PROBE, '-v', 'error', *LOCAL, '-select_streams', 'v:0', '-show_entries',
               'packet=pos,size,flags', '-of', 'csv=p=0', path], timeout=300)
    found = []
    for line in out.split():
        size, at, flags = line.split(b',')[:3]
        found.append((int(at), int(size), b'K' in flags))
    return found


def parameters(path):
    data = run([FF, '-v', 'error', '-nostdin', *LOCAL, '-i', path, '-map', '0:v:0', '-c', 'copy',
                '-frames:v', '1', '-bsf:v', 'h264_mp4toannexb', '-f', 'h264', 'pipe:1'], timeout=60)
    found = {kind(u): u for u in split(data) if kind(u) in (SPS, PPS)}
    if len(found) != 2:
        raise Unsupported()
    return found[SPS], found[PPS]


def pieces(spans, keys):
    """Divide spans into frames to encode and frames to copy."""
    keys = sorted(keys)
    plan = []
    for a, b in spans:
        middle = min((k for k in keys if k >= a), default=b)
        middle = min(middle, b)
        if a < middle:
            plan.append(('encode', a, middle))
        if middle < b:
            plan.append(('copy', middle, b))
    return plan


def encode_head(path, fps, start, end, sps, pps):
    """A short run of pictures that decodes with the recording's own headers."""
    level = sps[3]
    out = run([FF, '-v', 'error', '-xerror', '-nostdin', *(['-ss', f'{(start-.5)/fps:.6f}'] if start else []),
               *LOCAL, '-i', path, '-map', '0:v:0', '-frames:v', str(end-start), '-fps_mode', 'passthrough',
               '-c:v', 'h264_nvenc', '-preset', 'p4', '-tune', 'hq', '-rc', 'vbr', '-cq', '18', '-b:v', '0',
               '-maxrate', '100M', '-bufsize', '200M', '-bf', '0', '-g', str(fps), '-profile:v', 'high',
               '-level', f'{level//10}.{level % 10}', '-pix_fmt', 'yuv420p', '-colorspace', 'bt709',
               '-color_primaries', 'bt709', '-color_trc', 'bt709', '-color_range', 'tv', '-f', 'h264',
               'pipe:1'], timeout=60)
    units = split(out)
    own = {kind(u): u for u in units if kind(u) in (SPS, PPS)}
    if own.get(PPS) != pps or picture_rules(own.get(SPS, b'')) != picture_rules(sps):
        raise Unsupported()
    slices = [u for u in units if kind(u) in (1, 5)]
    if len(slices) != end-start or kind(slices[0]) != 5:
        raise Unsupported()
    return b''.join(START+u for u in slices)


class Cutter:
    """Prepares the encoded heads, then feeds one continuous stream."""
    def __init__(self, path, fps, spans):
        self.path, self.layout = path, layout(path)
        self.plan = pieces(spans, [i for i, p in enumerate(self.layout) if p[2]])
        self.fps = fps
        self.encoded = sum(b-a for what, a, b in self.plan if what == 'encode')
        total = sum(b-a for _, a, b in self.plan)
        # Mostly encoding anyway. One pass is simpler and as quick.
        if self.encoded > total*.6 and total > fps:
            raise Unsupported()
        self.sps, self.pps = parameters(path)
        picture_rules(self.sps)

    def starts(self):
        """Output frames that must be keyframes."""
        found, at = set(), 0
        for _, a, b in self.plan:
            found.add(at)
            at += b-a
        return found

    def prepare(self):
        heads = [(a, b) for what, a, b in self.plan if what == 'encode']
        with ThreadPoolExecutor(HEADS) as pool:
            self.heads = dict(zip(heads, pool.map(
                lambda h: encode_head(self.path, self.fps, *h, self.sps, self.pps), heads)))

    def feed(self, pipe):
        """Write the whole video with start codes."""
        headers = DELIMITER + START+self.sps + START+self.pps
        with open(self.path, 'rb') as source:
            for what, a, b in self.plan:
                pipe.write(headers)
                if what == 'encode':
                    pipe.write(self.heads.pop((a, b)))
                    continue
                for index in range(a, b):
                    if index % 64 == 0:
                        checkpoint()
                    at, size, _ = self.layout[index]
                    source.seek(at)
                    pipe.write(self.convert(source.read(size), size))

    @staticmethod
    def convert(data, size):
        """Swap the length before each unit for a start code."""
        if len(data) != size:
            raise ValueError('Truncated recording')
        out, at = [], 0
        while at < size:
            length = int.from_bytes(data[at:at+4], 'big')
            unit = memoryview(data)[at+4:at+4+length]
            if not length or len(unit) != length:
                raise ValueError('Invalid picture data')
            if unit[0] & 31 in (1, 5):
                out += [START, unit]
            at += 4+length
        return b''.join(out)
