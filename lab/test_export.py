"""Export numbered frames and timed clicks, then read both back."""
from array import array
import hashlib
import math
from pathlib import Path
import subprocess as sp
import tempfile
import unittest

import export_edit
from export_edit import export
from join_parts import streams
from replay import FF

FPS, FRAMES = 120, 480
CLICKS = [12000*k+3000 for k in range(16)]


def picture(index):
    """Fourteen blocks spell the frame number."""
    return bytes(235 if index >> bit & 1 else 16 for bit in range(14)) + bytes([16, 235])


def tone(hz, level, clicks=False):
    out = array('f', (level*math.sin(2*math.pi*hz*i/48000) for i in range(FRAMES*400)))
    if clicks:
        out = array('f', bytes(len(out)*4))
        for at in CLICKS:
            for i in range(24):
                out[at+i] = .8*(1-i/24)
    return out


def make(path, folder):
    """A clip laid out like a replay, with Discord at 40% in the Mix."""
    raw = {'Game': tone(440, .2), 'Mic': tone(0, 0, True), 'Discord': tone(1000, .2)}
    raw['Mix'] = array('f', (g+m+.4*d for g, m, d in zip(raw['Game'], raw['Mic'], raw['Discord'])))
    (folder/'v').write_bytes(b''.join(picture(i) for i in range(FRAMES)))
    args = [FF, '-v', 'error', '-y', '-f', 'rawvideo', '-pix_fmt', 'gray', '-s', '16x1', '-r', str(FPS),
            '-i', folder/'v']
    maps = ['-map', '0:v']
    for i, name in enumerate(['Mix', 'Game', 'Mic', 'Discord']):
        (folder/name).write_bytes(raw[name].tobytes())
        args += ['-f', 'f32le', '-ar', '48000', '-ac', '1', '-i', folder/name]
        maps += ['-map', f'{i+1}:a', f'-metadata:s:a:{i}', f'handler_name={name}',
                 f'-filter:a:{i}', 'anull' if name == 'Mic' else 'pan=stereo|c0=c0|c1=c0']
    sp.run([*args, *maps, '-vf', 'scale=1920:1080:flags=neighbor,format=yuv420p', '-c:v', 'h264_nvenc',
            '-bf', '0', '-g', str(FPS), '-profile:v', 'high', '-video_track_timescale', str(FPS*1000),
            '-c:a', 'aac', '-b:a', '192k', '-f', 'mp4', path], check=True)


def numbers(path):
    raw = sp.run([FF, '-v', 'error', '-i', path, '-vf', 'scale=16:1:flags=area,format=gray',
                  '-fps_mode', 'passthrough', '-f', 'rawvideo', 'pipe:1'], check=True,
                 stdout=sp.PIPE).stdout
    return [sum((raw[i+bit] > 125) << bit for bit in range(14)) for i in range(0, len(raw), 16)]


def sound(path, track, channels=1):
    out = array('f')
    out.frombytes(sp.run([FF, '-v', 'error', '-i', path, '-map', f'0:a:{track}', '-af',
                          'anull' if channels == 2 else 'pan=mono|c0=c0', '-f', 'f32le', 'pipe:1'], check=True, stdout=sp.PIPE).stdout)
    return out


def level(pcm, hz):
    pcm = pcm[4800:43200]
    a = sum(v*math.sin(2*math.pi*hz*i/48000) for i, v in enumerate(pcm))
    b = sum(v*math.cos(2*math.pi*hz*i/48000) for i, v in enumerate(pcm))
    return 2*math.hypot(a, b)/len(pcm)


class Export(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.temp = tempfile.TemporaryDirectory()
        cls.folder = Path(cls.temp.name)
        # Quotes and spaces in a folder must survive the copy path.
        cls.source = cls.folder/"it's a clip.mp4"
        make(cls.source, cls.folder)
        cls.digest = hashlib.sha256(cls.source.read_bytes()).digest()

    @classmethod
    def tearDownClass(cls):
        assert hashlib.sha256(cls.source.read_bytes()).digest() == cls.digest
        assert not [p for p in cls.folder.iterdir() if p.name.startswith('.')]
        cls.temp.cleanup()

    def order(self, spans, copy=False, parts=(), **sounds):
        full = [dict(name=n, muted=False, level=100) | sounds.get(n, {}) for n in ('Game', 'Mic', 'Discord')]
        return dict(source=str(self.source), folder=str(self.folder), bytes=self.source.stat().st_size,
                    fps=FPS, frames=FRAMES, spans=spans, copy=copy, sounds=full, parts=list(parts))

    def check(self, spans, copy):
        out = export(self.order(spans, copy))
        self.assertEqual(numbers(out), [i for a, b in spans for i in range(a, b)])
        # Every click lands where the picture it belongs to went.
        pcm = sound(out, 2)
        expected, offset = [], 0
        for a, b in spans:
            expected += [offset+c-a*400 for c in CLICKS if a*400 <= c < b*400-24]
            offset += (b-a)*400
        self.assertLessEqual(abs(len(pcm)-offset), 1024)
        for at in expected:
            near = range(max(0, at-400), min(len(pcm), at+400))
            peak = max(near, key=lambda i: abs(pcm[i]))
            self.assertLess(abs(peak-at), 24)
        self.assertGreater(len(expected), 2)
        return out

    def test_exact_cuts_keep_every_chosen_frame(self):
        out = self.check([(37, 151), (203, 204), (299, 480)], False)
        self.assertEqual(streams(out, 296)[1], ['Mix', 'Game', 'Mic', 'Discord'])

    def test_copy_keeps_recorded_packets(self):
        out = self.check([(0, 77), (120, 200), (360, 480)], True)
        packets = lambda p: sp.run([FF, '-v', 'error', '-i', p, '-map', '0:v', '-c', 'copy', '-f', 'framehash',
                                    'pipe:1'], check=True, stdout=sp.PIPE, text=True).stdout.splitlines()
        hashes = lambda p: [line.split(',')[-1].strip() for line in packets(p) if line[0] != '#']
        before = hashes(self.source)
        self.assertEqual(hashes(out), before[:77]+before[120:200]+before[360:])

    def test_copy_refuses_a_start_between_keyframes(self):
        with self.assertRaises(ValueError):
            export(self.order([(5, 100)], True))

    def test_mute_leaves_other_levels_alone(self):
        out = export(self.order([(0, 240)], True, Mic=dict(muted=True)))
        self.assertEqual(streams(out, 240)[1], ['Mix', 'Game', 'Discord'])
        mix = sound(out, 0)
        self.assertAlmostEqual(level(mix, 440), .2, delta=.006)
        self.assertAlmostEqual(level(mix, 1000), .08, delta=.004)
        at = CLICKS[2]
        self.assertLess(max(map(abs, mix[at-50:at+50])), .32)

    def test_levels_change_the_track_and_the_mix(self):
        out = export(self.order([(0, 240)], True, Discord=dict(level=50)))
        self.assertAlmostEqual(level(sound(out, 3), 1000), .1, delta=.004)
        self.assertAlmostEqual(level(sound(out, 0), 1000), .04, delta=.004)
        self.assertAlmostEqual(level(sound(out, 0), 440), .2, delta=.006)
        # The mono microphone keeps its level on both sides.
        both = sound(out, 0, 2)
        at = CLICKS[1]
        for side in (0, 1):
            self.assertGreater(max(both[2*(at-50)+side:2*(at+50)+side:2]), .7)

    def test_fades_follow_their_piece_and_track(self):
        # Two pieces that adjoin in the recording, then a cut.
        none = [0, 0]
        parts = [dict(span=[0, 120], fades=[[60, 0], none, none]),
                 dict(span=[120, 200], fades=[none, none, none]),
                 dict(span=[240, 480], fades=[none, none, [0, 120]])]
        for copy in (False, True):
            out = export(self.order([(0, 200), (240, 480)], copy, parts))
            loud = lambda track, frame: max(map(abs, sound(out, track)[frame*400-240:frame*400+240]))
            self.assertAlmostEqual(loud(1, 30), .1, delta=.008)
            for frame in (90, 119, 121, 199, 201, 430):
                self.assertAlmostEqual(loud(1, frame), .2, delta=.008)
            for frame in (5, 119, 121, 300):
                self.assertAlmostEqual(loud(3, frame), .2, delta=.008)
            self.assertAlmostEqual(loud(3, 380), .1, delta=.008)
            self.assertLess(loud(3, 437), .012)
            # The Mix is made again from the faded tracks at its recorded levels.
            mix = sound(out, 0)
            both = .1+.08
            self.assertAlmostEqual(max(map(abs, mix[30*400-240:30*400+240])), both, delta=.012)

    def test_fades_must_match_the_picture(self):
        for span in ([0, 110], [10, 120]):
            with self.assertRaises(ValueError):
                export(self.order([(0, 120)], True, [dict(span=span, fades=[[9, 0]]*3)]))
        with self.assertRaises(ValueError):
            export(self.order([(0, 120)], True, [dict(span=[0, 120], fades=[[90, 40]]*3)]))

    def test_one_remaining_track_has_no_doubled_mix(self):
        out = export(self.order([(0, 120)], True, Mic=dict(muted=True), Discord=dict(muted=True)))
        self.assertEqual(streams(out, 120)[1], ['Game'])
        out = export(self.order([(0, 120)], True, **{n: dict(muted=True) for n in ('Game', 'Mic', 'Discord')}))
        self.assertEqual(streams(out, 120)[1], [])

    def test_repeat_is_refused(self):
        order = self.order([(120, 240)], True)
        first = export(order)
        with self.assertRaises(FileExistsError):
            export(order)
        self.assertTrue(first.is_file())

    def test_cancel_leaves_nothing(self):
        before = set(self.folder.iterdir())
        export_edit.cancelled.set()
        try:
            with self.assertRaises(InterruptedError):
                export(self.order([(1, 300)]))
        finally:
            export_edit.cancelled.clear()
        self.assertEqual(set(self.folder.iterdir()), before)


if __name__ == '__main__':
    unittest.main()
