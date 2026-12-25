import io
import json
from pathlib import Path
import struct
import subprocess as sp
import tempfile
import threading
import unittest

from extras import Extras, SOUNDS, bindings, tone
from replay import FF, Payload, Trimmed, ticks
from sound import Track


def group(number, tail=b'\x65\x88'):
    """One keyframe with its headers, and data that has no start codes."""
    body = bytes([1+(number*7+i) % 250 for i in range(300)])
    return (b'\x00\x00\x00\x01\x09\x10\x00\x00\x00\x01\x67\x64\x00\x2a'+b'\xaa'*20
            + b'\x00\x00\x00\x01\x68\xee\x3c\x80'+b'\x00\x00\x01'+tail+body
            + b'\x00\x00\x00\x01\x09\x30\x00\x00\x01\x41'+body[::-1])


class ExtrasTest(unittest.TestCase):
    def test_bindings_ignore_bad_and_repeated_keys(self):
        self.assertEqual(bindings('short=374,record=x,mark=374,other=5,mute=1142'),
                         {'short': 374, 'mute': 1142})
        self.assertEqual(bindings(''), {})
        self.assertEqual(bindings('short=99999,mark=0,mute=-5'), {})

    def test_trimming_starts_on_a_group_for_every_read_size(self):
        groups = [group(i) for i in range(5)]
        data = b''.join(groups)
        for skip in range(5):
            wanted = b''.join(groups[skip:])
            for batch in (1, 3, 7, 64, 700, 1 << 20):
                source = Payload(io.BytesIO(data+b'NEXT'), len(data))
                cut = Trimmed(source, len(data), skip, batch)
                self.assertEqual(cut.remaining, len(wanted))
                self.assertEqual(b''.join(iter(lambda: cut.read(113), b'')), wanted)
                self.assertEqual((cut.remaining, source.remaining), (0, 0))
        source = Payload(io.BytesIO(data), len(data))
        with self.assertRaises(ValueError):
            Trimmed(source, len(data), 5)

    @unittest.skipUnless(FF.exists(), 'FFmpeg is not installed')
    def test_trimming_real_video(self):
        try:
            data = sp.check_output([FF, '-v', 'error', '-f', 'lavfi', '-i', 'testsrc2=s=1920x1080:r=60:d=4',
                                    '-pix_fmt', 'yuv420p', '-c:v', 'h264_nvenc', '-bf', '0', '-g', '60', '-aud', '1',
                                    '-forced-idr', '1', '-f', 'h264', 'pipe:1'], timeout=60)
        except sp.CalledProcessError:
            self.skipTest('NVENC is not available')
        cut = Trimmed(io.BytesIO(data), len(data), 3)
        short = b''.join(iter(lambda: cut.read(1 << 16), b''))
        self.assertTrue(data.endswith(short))
        frames = sp.run([FF.with_name('ffprobe.exe'), '-v', 'error', '-count_frames', '-show_entries',
                         'stream=nb_read_frames', '-of', 'csv=p=0', '-f', 'h264', '-'], input=short,
                        stdout=sp.PIPE, check=True).stdout
        self.assertEqual(int(frames.strip().strip(b',')), 60)

    def test_only_the_next_save_is_short(self):
        e = Extras('window-1', env={'VESPER_SHORT': '15'})
        self.assertEqual(e.shorten(0, 7199, 120), 0)
        e.short.set()
        self.assertEqual(e.shorten(0, 7199, 120), 45*120)
        self.assertEqual(e.shorten(0, 7199, 120), 0)
        # A history shorter than the short clip stays whole.
        e.short.set()
        self.assertEqual(e.shorten(6000, 7199, 120), 6000)
        # A declined save never shortens the next one.
        e.short.set()
        e.hear('request busy')
        self.assertFalse(e.short.is_set())

    def test_notes_place_bookmarks_inside_their_clip(self):
        with tempfile.TemporaryDirectory() as temp:
            notes = Path(temp)/'new'/'notes.jsonl'
            e = Extras('window-1', env={'VESPER_NOTES': str(notes), 'VESPER_GAME': ' Rainbow  Six\n'})
            freq = 10_000_000
            for seconds in (5, 62.5, 90):
                e.marks.append(1000+int(seconds*freq))
            e.note('Vesper-1-8399.mp4', 60*120, 70*120-1, 1000, freq, 120)
            e.note('Vesper-1-9999.mp4', 0, 119, 1000, freq, 120)
            first, second = map(json.loads, notes.read_text(encoding='utf-8').splitlines())
            self.assertEqual((first['game'], first['marks']), ('Rainbow Six', [2.5]))
            self.assertNotIn('marks', second)
            silent = Extras('window-1', env={})
            silent.note('Vesper-1-1.mp4', 0, 1, 0, freq, 120)

    def test_mute_and_bookmark_keys(self):
        heard = []
        e = Extras('window-1', heard.append, env={})
        before = ticks()
        e.act('mark')
        self.assertTrue(before <= e.marks[0] <= ticks())
        e.act('mute')
        self.assertTrue(e.muted.is_set())
        e.act('mute')
        self.assertFalse(e.muted.is_set())
        self.assertEqual(heard, ['mark', 'mic-muted', 'mic-on'])

    def test_a_muted_microphone_records_silence(self):
        muted = threading.Event()
        track = Track('Mic', muted=muted)

        class Child:
            pass
        packet = struct.Struct('<QQIIQQq')
        loud = struct.pack('<h', 9000)*960

        def feed():
            yield b'PCM3'
            yield packet.pack(0, 0, 0, 0, 1, 0, 0)
            for i in range(4):
                if i == 2:
                    muted.set()
                yield packet.pack(10_000_000+i*100_000, 0, 480, 0, 9000, 480, 0)
                yield loud
        chunks = feed()

        class Pipe(io.RawIOBase):
            def read(self, size):
                return next(chunks, b'')
        Child.stdout = Pipe()
        track.read(Child)
        pcm, gap = track.cut(48000, 1920)
        self.assertEqual(gap, 0)
        self.assertEqual(bytes(pcm), loud*2+bytes(len(loud)*2))

    def test_sounds_are_short_and_quiet(self):
        for notes in SOUNDS.values():
            data = tone(notes)
            samples = struct.unpack(f'<{(len(data)-44)//2}h', data[44:])
            self.assertLess(len(samples), 48000*.3)
            self.assertLess(max(map(abs, samples)), 32768*.2)


if __name__ == '__main__':
    unittest.main()
