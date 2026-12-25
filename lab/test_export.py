"""Export numbered frames and timed clicks, then read both back."""
from array import array
import hashlib
import math
from pathlib import Path
import subprocess as sp
import sys
import tempfile
import unittest
from unittest import mock

import export_edit
import looks
import smart_cut
from export_edit import export
from join_parts import streams
from replay import FF, PROBE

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


def run_bytes(args):
    return sp.run(args, check=True, stdout=sp.PIPE).stdout


def run_text(args):
    return run_bytes(args).decode()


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

    def packets(self, path):
        out = run_text([FF, '-v', 'error', '-i', path, '-map', '0:v', '-c', 'copy', '-bsf:v',
                        'h264_mp4toannexb,filter_units=pass_types=1|5', '-f', 'framehash', 'pipe:1'])
        return [line.split(',')[-1].strip() for line in out.splitlines() if line[0] != '#']

    def test_exact_cuts_copy_everything_after_the_next_keyframe(self):
        spans = [(37, 151), (203, 204), (239, 480)]
        with mock.patch.object(smart_cut, 'encode_head', wraps=smart_cut.encode_head) as heads:
            out = self.check(spans, False)
        self.assertEqual(sorted(c.args[2:4] for c in heads.call_args_list), [(37, 120), (203, 204), (239, 240)])
        before, after = self.packets(self.source), self.packets(out)
        self.assertEqual(after[83:114], before[120:151])
        self.assertEqual(after[116:], before[240:])

    def test_exact_cuts_fall_back_to_a_full_encode(self):
        with mock.patch.object(smart_cut, 'encode_head', side_effect=smart_cut.Unsupported):
            self.check([(38, 151), (299, 480)], False)

    def test_picture_rules_ignore_display_hints_only(self):
        plain = bytes.fromhex('67640033ac2b200f0044fcb80b5010101400000fa0000ea60210')
        timed = bytes.fromhex('67640033ac2b200f0044fcb80b5010101400000fa0000ea60380000009896800000303938702ef288f8e1524')
        self.assertEqual(smart_cut.picture_rules(plain), smart_cut.picture_rules(timed))
        other = bytearray(plain)
        other[6] ^= 0x10
        self.assertNotEqual(smart_cut.picture_rules(plain), smart_cut.picture_rules(bytes(other)))
        with self.assertRaises(smart_cut.Unsupported):
            smart_cut.picture_rules(plain[:6])

    def look(self, spans=((0, 240),), **choices):
        out = export(self.order([list(s) for s in spans]) | dict(look=choices))
        info = run_text([looks.PROBE, '-v', 'error', '-count_packets', '-show_entries',
                         'stream=width,height,avg_frame_rate,nb_read_packets', '-of', 'csv=p=0', out]).split()
        return out, info

    def test_looks_set_the_frame_and_rate(self):
        for choices, size in [(dict(shape='tall'), '1080,1920'), (dict(shape='tall', blurred=True, caption="it's 100%: ok"), '1080,1920'),
                              (dict(shape='square', zoom=150), '1080,1080'), (dict(height=1440, rate=120), '2560,1440')]:
            out, info = self.look(**choices)
            rate = choices.get('rate', 60)
            self.assertEqual(info[0], f'{size},{rate}/1,{2*rate}')
            self.assertEqual(len(info), 2)
            self.assertTrue(out.name.startswith('Vertical-' if choices.get('shape') == 'tall' else 'Share-'))

    def test_vertical_crop_follows_its_anchor(self):
        # The last two of sixteen blocks are black and white in every frame.
        edge = lambda path: run_bytes([FF, '-v', 'error', '-i', path, '-frames:v', '1', '-vf',
                                       'scale=8:1:flags=area,format=gray', '-f', 'rawvideo', 'pipe:1'])
        self.assertGreater(edge(self.look(shape='tall', x=100)[0])[-1], 200)
        self.assertLess(edge(self.look(shape='tall', x=0)[0])[-1], 200)

    def test_speed_keeps_sound_with_the_picture(self):
        for speed in (25, 50, 200):
            out, info = self.look(speed=speed, blur=100)
            self.assertAlmostEqual(int(info[0].split(',')[-1]), 120*100/speed, delta=2)
            pcm = sound(out, 0)
            self.assertAlmostEqual(len(pcm)/48000, 2*100/speed, delta=.08)
            # Slowing down does not lower the pitch.
            self.assertGreater(level(pcm, 440), 5*max(level(pcm, 440*speed/100), level(pcm, 550)))

    def test_blur_follows_movement_between_frames(self):
        """A pattern moves 24 pixels a frame. Compare with a real open shutter."""
        w, h, n = 1920, 1080, 12
        x, y = 'X', 'Y'
        def scene(at):
            # Uneven stripes and dots, so every place can be recognised.
            moved = f'(({x})-({at}))'
            return (f'128+45*sin({moved}/17)+35*sin({moved}/41+{y}/23)+30*sin({y}/31)*sin({moved}/67)')
        def frames(expression, count):
            return run_bytes([FF, '-v', 'error', '-f', 'lavfi', '-i', f'color=s=480x270:r=60:d={count/60}',
                              '-vf', f"format=gray,geq=lum='{expression}',scale={w}:{h}:flags=neighbor",
                              '-f', 'rawvideo', 'pipe:1'])
        gray = frames(scene('6*N').replace('X', '(X)'), n)
        size = w*h
        neutral = bytes([128])*(size//2)
        video = b''.join(gray[i*size:(i+1)*size]+neutral for i in range(n))
        made = sp.run([looks.TOOL, 'in', '1920,1080', 'out', '1920,1080', 'step', '2', 'shutter', '2'],
                      input=video, stdout=sp.PIPE, check=True, timeout=60).stdout
        self.assertEqual(len(made), 6*size*3//2)
        middle = range(size//2+400, size//2+1500, 4)
        third = made[3*size*3//2:]
        row = [third[i] for i in middle]
        # Frame 6 with the shutter open from frame 5 to frame 7.
        limited = lambda v: ((v-16)/219)
        steps = 48
        truth = [0.]*len(row)
        for k in range(steps):
            at = 6*(5+2*(k+.5)/steps)
            for j, i in enumerate(middle):
                X, Y = (i-size//2)//4, 540//4
                m = X-at
                v = 128+45*math.sin(m/17)+35*math.sin(m/41+Y/23)+30*math.sin(Y/31)*math.sin(m/67)
                truth[j] += limited(v)**2.2/steps
        truth = [16+219*v**(1/2.2) for v in truth]
        blended = [(gray[6*size+i]+gray[7*size+i])/2 for i in middle]
        error = lambda a: math.sqrt(sum((p-q)**2 for p, q in zip(a, truth))/len(truth))
        self.assertLess(error(row), 4)
        self.assertLess(error(row), error(blended))

    def test_grade_table_and_enlarging(self):
        # A table that swaps black and white, red fastest.
        steps = range(looks.GRID)
        table = array('H', (round(65535*(1-c/(looks.GRID-1))) for b in steps for g in steps for r in steps
                            for c in (r, g, b)))
        shade = lambda path: run_bytes([FF, '-v', 'error', '-i', path, '-frames:v', '1', '-vf',
                                        'scale=16:1:flags=area,format=gray', '-f', 'rawvideo', 'pipe:1'])
        plain = shade(self.look()[0])
        out, info = self.look(height=2160, lut=table.tobytes().hex())
        self.assertEqual(info[0], '3840,2160,60/1,120')
        for a, b in zip(plain, shade(out)):
            self.assertAlmostEqual(a, 255-b, delta=14)

    def test_size_limit_holds(self):
        out, _ = self.look(((0, 480),), megabytes=1)
        self.assertLessEqual(out.stat().st_size, 1_000_000)
        self.assertEqual(looks.budget(10, 60), (1145, 480, 30))
        self.assertEqual(looks.budget(50, 60)[1:], (1080, 60))
        with self.assertRaises(looks.TooLong):
            looks.budget(10, 300)

    def test_modern_codec_keeps_the_limit(self):
        out, _ = self.look(((0, 480),), megabytes=1, av1=True)
        self.assertLessEqual(out.stat().st_size, 1_000_000)
        self.assertEqual(sp.check_output([PROBE, '-v', 'error', '-select_streams', 'v', '-show_entries', 'stream=codec_name,pix_fmt',
                              '-of', 'csv=p=0', out], timeout=30).split(), [b'av1,yuv420p10le'])

    def test_exports_finish_without_the_gpu_tool(self):
        for wish in (dict(shape='square', sharpen=20), dict(height=1440), dict(blur=100, speed=50)):
            out, info = self.look(**wish)
            out.unlink()
            for tool in (Path('missing.exe'), Path(sys.executable)):
                with mock.patch.object(looks, 'TOOL', tool):
                    out, again = self.look(**wish)
                self.assertEqual(info, again)
                out.unlink()

    def test_both_ways_give_the_same_colours(self):
        # A table that swaps channels, so the order of its axes shows.
        n = looks.GRID
        table = array('H', (v for b in range(n) for g in range(n) for r in range(n)
                            for v in (b*65535//(n-1), r*65535//(n-1), g*32768//(n-1))))
        look = looks.read(dict(shape='square', lut=table.tobytes().hex()))
        make = [FF, '-v', 'error', '-f', 'lavfi', '-i', 'smptebars=s=1920x1080:r=60:d=0.1', '-vf']
        raw = run_bytes([*make, 'scale=out_color_matrix=bt709:out_range=tv,format=nv12', '-f', 'rawvideo', 'pipe:1'])
        shape = ['-f', 'rawvideo', '-pix_fmt', 'nv12', '-colorspace', 'bt709', '-color_range', 'tv']
        end = 'scale=12:12:flags=area:in_color_matrix=bt709:in_range=tv,format=rgb24'
        with tempfile.TemporaryDirectory() as temp:
            work = Path(temp)
            args, _ = looks.finisher(look, (1080, 1080), [(0, 6)], 60, 60, 6, work)
            done = sp.run(args, input=raw, capture_output=True, check=True).stdout
            first = sp.run([FF, '-v', 'error', *shape, '-s', '1080x1080', '-i', 'pipe:0', '-frames:v', '1', '-vf', end,
                            '-f', 'rawvideo', 'pipe:1'], input=done, capture_output=True).stdout
            second = sp.run([FF, '-v', 'error', *shape, '-s', '1920x1080', '-i', 'pipe:0', '-frames:v', '1', '-vf',
                             looks.plain(args, work)+','+end, '-f', 'rawvideo', 'pipe:1'],
                            input=raw, capture_output=True, cwd=work).stdout
        self.assertEqual((len(first), len(second)), (432, 432))
        self.assertGreater(max(first)-min(first), 100)
        self.assertLess(max(abs(a-b) for a, b in zip(first, second)), 8)

    def test_looks_reject_unknown_or_extreme_settings(self):
        for bad in (dict(zoom=900), dict(shape='round'), dict(filter='x'), dict(height=1079), dict(speed=float('nan'))):
            with self.assertRaises(ValueError):
                looks.read(bad)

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
