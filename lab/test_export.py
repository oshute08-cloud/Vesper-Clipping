"""Export numbered frames and timed clicks, then read both back."""
from array import array
import hashlib
import json
import math
import os
from pathlib import Path
import struct
import subprocess as sp
import sys
import tempfile
import time
import unittest

from replay import BIN, FF, PROBE, ROOT

VESPER = BIN/'Vesper.exe'
GRID = 33
FAILURES = {2: FileExistsError, 4: OSError, 5: ValueError, 6: InterruptedError, 7: OverflowError}


def export(order, vesper=VESPER, cancel=None):
    """Run the export worker as the window does."""
    child = sp.Popen([vesper, '--work', 'export'], stdin=sp.PIPE, stdout=sp.PIPE, stderr=sp.PIPE)
    child.stdin.write(json.dumps(order).encode()+b'\n')
    child.stdin.flush()
    if cancel is not None:
        time.sleep(cancel)
        child.stdin.close()
    out = child.stdout.read().decode().split('\n')
    error = child.stderr.read().decode()
    code = child.wait()
    child.stdin.close()
    child.stdout.close()
    child.stderr.close()
    if code:
        raise FAILURES.get(code, RuntimeError)(error)
    return Path(order['folder'])/next(line[6:] for line in out if line.startswith('Saved '))


def streams(path, frames):
    names = run_text([PROBE, '-v', 'error', '-select_streams', 'a', '-show_entries', 'stream_tags=handler_name',
                      '-of', 'csv=p=0', path]).split()
    return FPS, names


def cube(folder, colour):
    """A colour table file. `colour` maps red, green and blue from 0 to 1."""
    rows = [colour(r/(GRID-1), g/(GRID-1), b/(GRID-1)) for b in range(GRID) for g in range(GRID) for r in range(GRID)]
    path = folder/f'{abs(hash(str(rows[1:9])))}.cube'
    path.write_text(f'LUT_3D_SIZE {GRID}\n'+'\n'.join('%f %f %f' % row for row in rows))
    return dict(file=str(path), amount=100)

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
                    title='', fps=FPS, frames=FRAMES, spans=spans, copy=copy, sounds=full, parts=list(parts))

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

    def test_pieces_in_another_order(self):
        for spans, copy in (([(299, 480), (37, 151), (203, 204)], False), ([(360, 480), (0, 77), (120, 200)], True),
                            ([(37, 151), (299, 480), (37, 151), (37, 90)], False)):
            self.check(spans, copy)

    def packets(self, path):
        out = run_text([FF, '-v', 'error', '-i', path, '-map', '0:v', '-c', 'copy', '-bsf:v',
                        'h264_mp4toannexb,filter_units=pass_types=1|5', '-f', 'framehash', 'pipe:1'])
        return [line.split(',')[-1].strip() for line in out.splitlines() if line[0] != '#']

    def test_exact_cuts_copy_everything_after_the_next_keyframe(self):
        out = self.check([(37, 151), (203, 204), (239, 480)], False)
        before, after = self.packets(self.source), self.packets(out)
        self.assertEqual(after[83:114], before[120:151])
        self.assertEqual(after[116:], before[240:])
        # The others were encoded again.
        self.assertFalse(set(after[:83]+after[114:116]) & set(before))

    def test_exact_cuts_fall_back_to_a_full_encode(self):
        # Most of these frames come before a keyframe.
        out = self.check([(5, 119), (125, 239), (362, 479)], False)
        self.assertFalse(set(self.packets(out)) & set(self.packets(self.source)))

    def look(self, spans=((0, 240),), vesper=VESPER, **choices):
        out = export(self.order([list(s) for s in spans]) | dict(look=choices), vesper)
        info = run_text([PROBE, '-v', 'error', '-count_packets', '-show_entries',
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
        made = sp.run([BIN/'enhance.exe', 'in', '1920,1080', 'out', '1920,1080', 'step', '2', 'shutter', '2'],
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
        swap = cube(self.folder, lambda r, g, b: (1-r, 1-g, 1-b))
        shade = lambda path: run_bytes([FF, '-v', 'error', '-i', path, '-frames:v', '1', '-vf',
                                        'scale=16:1:flags=area,format=gray', '-f', 'rawvideo', 'pipe:1'])
        plain = shade(self.look()[0])
        out, info = self.look(height=2160, grade=swap)
        self.assertEqual(info[0], '3840,2160,60/1,120')
        for a, b in zip(plain, shade(out)):
            self.assertAlmostEqual(a, 255-b, delta=14)

    def test_hdr_is_what_phones_expect(self):
        out, _ = self.look(((0, 240),), hdr=True)
        info = run_text([PROBE, '-v', 'error', '-select_streams', 'v', '-show_entries', 'stream=codec_name,codec_tag_string,profile,'
                         'width,height,pix_fmt,color_range,color_space,color_transfer,color_primaries,nb_frames', '-of',
                         'default=nw=1:nk=1', out]).split('\n')
        self.assertEqual({v.strip() for v in info if v.strip()}, {
            'hevc', 'hvc1', 'Main 10', '1920', '1080', 'yuv420p10le', 'tv', 'bt2020nc', 'arib-std-b67', 'bt2020', '120'})
        self.assertAlmostEqual(len(sound(out, 0))/48000, 2, delta=.05)
        out.unlink()
        # Nothing may be drawn into the picture, in any corner and at any size.
        for w, h in (1920, 1080), (1080, 1920), (3840, 2160), (1280, 720):
            flat = (bytes([110])*(w*h)+bytes([140, 120])*(w*h//4))*3
            for mode in 'rtx', 'plain':
                made = sp.run([BIN/'enhance.exe', 'hdr', mode, 'in', f'{w},{h}'], input=flat, stdout=sp.PIPE,
                              stderr=sp.DEVNULL, check=True).stdout
                self.assertEqual(len(made), 3*w*h*3)
                luma = array('H', made[-w*h*3:][:w*h*2])
                self.assertLessEqual((max(luma)-min(luma))/64, 6, (w, h, mode))

    def test_a_gif_is_small_and_moves(self):
        out, _ = self.look(((0, 240),), gif=True, shape='tall')
        self.assertEqual((out.suffix, out.parent.name), ('.gif', 'GIFs'))
        info = run_text([PROBE, '-v', 'error', '-count_frames', '-show_entries', 'stream=codec_name,width,height,nb_read_frames',
                         '-of', 'csv=p=0', out]).strip().split(',')
        self.assertEqual(info[:3], ['gif', '360', '640'])
        self.assertAlmostEqual(int(info[3]), 50, delta=2)
        out.unlink()
        out, _ = self.look(((0, 240),), gif=True, megabytes=1)
        self.assertLessEqual(out.stat().st_size, 1_000_000)
        out.unlink()
        with self.assertRaises(OverflowError):
            self.pieces(dict(hold=100), dict(hold=100), gif=True)
        out.parent.rmdir()

    def test_size_limit_holds(self):
        out, _ = self.look(((0, 480),), megabytes=1)
        self.assertLessEqual(out.stat().st_size, 1_000_000)
        with self.assertRaises(OverflowError):
            self.look(((0, 480),), megabytes=1, speed=25)

    def test_a_copy_for_tiktok_keeps_every_frame(self):
        def about(path):
            show = json.loads(run_text([PROBE, '-v', 'error', '-show_entries',
                                        'stream=codec_type,time_base,avg_frame_rate,nb_frames,duration', '-of', 'json', path]))
            return {s['codec_type']: s for s in show['streams']}
        plain = self.order([[60, 300]])
        plain['look'] = dict(shape='tall', height=720, rate=120)
        order = dict(plain, look=dict(plain['look'], post=True))
        made = export(order)
        copy = self.folder/'TikTok'/made.name
        # The video itself is the usual one, under its usual name.
        self.assertEqual(about(made)['video']['avg_frame_rate'], '120/1')
        with self.assertRaises(FileExistsError):
            export(plain)
        was, now = about(made), about(copy)
        self.assertEqual(now['video']['avg_frame_rate'], '30/1')
        self.assertEqual((was['video']['nb_frames'], now['video']['nb_frames']), ('240', '240'))
        # The sound starts at the same moment and is the same. Its edit list
        # no longer cuts off the encoder's padding after the end.
        heard, copied = (sound(p, 0).tobytes() for p in (made, copy))
        self.assertEqual(heard, copied[:len(heard)])
        self.assertLess(len(copied)-len(heard), 4*1100)
        # Nothing but the two clocks differs: units and length in each.
        a, b = made.read_bytes(), copy.read_bytes()
        self.assertEqual(len(a), len(b))
        changed = [i for i in range(len(a)) if a[i] != b[i]]
        self.assertTrue(0 < len(changed) <= 16, len(changed))
        self.assertTrue(a.index(b'moov') < changed[0] and changed[-1] < a.index(b'mdat'))
        # Made again when only the copy is gone, and never twice.
        copy.unlink()
        self.assertEqual(export(order), made)
        self.assertTrue(copy.is_file())
        with self.assertRaises(FileExistsError):
            export(order)
        # A 60 fps video needs half as much, and 30 fps nothing at all.
        half = export(dict(order, look=dict(order['look'], rate=60)))
        self.assertEqual(about(self.folder/'TikTok'/half.name)['video']['avg_frame_rate'], '30/1')
        slow = export(dict(order, look=dict(order['look'], rate=30)))
        self.assertFalse((self.folder/'TikTok'/slow.name).exists())

    def test_modern_codec_keeps_the_limit(self):
        out, _ = self.look(((0, 480),), megabytes=1, av1=True)
        self.assertLessEqual(out.stat().st_size, 1_000_000)
        self.assertEqual(sp.check_output([PROBE, '-v', 'error', '-select_streams', 'v', '-show_entries', 'stream=codec_name,pix_fmt',
                              '-of', 'csv=p=0', out], timeout=30).split(), [b'av1,yuv420p10le'])

    def without_tool(self):
        """Another copy of Vesper, whose graphics tool is missing."""
        temp = tempfile.TemporaryDirectory(dir=ROOT/'runs', prefix='NoTool-')
        self.addCleanup(temp.cleanup)
        # Laid out like an installed copy.
        (Path(temp.name)/'.tools').mkdir()
        os.link(FF, Path(temp.name)/'.tools/ffmpeg.exe')
        os.link(VESPER, Path(temp.name)/'Vesper.exe')
        return Path(temp.name)/'Vesper.exe'

    def test_exports_finish_without_the_gpu_tool(self):
        plain = self.without_tool()
        for wish in (dict(shape='square', sharpen=20), dict(height=1440), dict(blur=100, speed=50)):
            out, info = self.look(**wish)
            out.unlink()
            out, again = self.look(vesper=plain, **wish)
            self.assertEqual(info, again)
            out.unlink()

    def test_both_ways_give_the_same_colours(self):
        # A table that swaps channels, so the order of its axes shows.
        wish = dict(shape='square', grade=cube(self.folder, lambda r, g, b: (b, r, g/2)))
        shade = lambda path: run_bytes([FF, '-v', 'error', '-i', path, '-frames:v', '1', '-vf',
                                        'scale=12:12:flags=area:in_color_matrix=bt709:in_range=tv,format=rgb24',
                                        '-f', 'rawvideo', 'pipe:1'])
        kept, self.__class__.source = self.source, self.folder/'colours.mp4'
        try:
            sp.run([FF, '-v', 'error', '-y', '-f', 'lavfi', '-i', f'smptehdbars=s=1920x1080:r={FPS}:d=4', '-vf',
                    'scale=out_color_matrix=bt709:out_range=tv,format=yuv420p', '-c:v', 'h264_nvenc', '-bf', '0',
                    '-g', str(FPS), '-profile:v', 'high', '-video_track_timescale', str(FPS*1000), self.source], check=True)
            first = self.look(**wish)[0]
            colours = shade(first)
            first.unlink()
            second = self.look(vesper=self.without_tool(), **wish)[0]
            other = shade(second)
            second.unlink()
        finally:
            self.source.unlink(missing_ok=True)
            self.__class__.source = kept
        self.assertGreater(max(colours)-min(colours), 100)
        self.assertLess(max(abs(a-b) for a, b in zip(colours, other)), 8)

    def test_a_song_plays_over_the_clip(self):
        song = self.folder/'song.mp3'
        # Silence, then a tone that starts after one second.
        sp.run([FF, '-v', 'error', '-y', '-f', 'lavfi', '-i', 'sine=700:r=44100:d=6', '-af',
                "volume='if(lt(t,1),0,1)':eval=frame", song], check=True)
        wish = dict(file=str(song), at=1., level=100, clip=50, fade=.5)
        out, _ = self.look(((0, 480),), song=wish | {'from': .5})
        pcm = sound(out, 0)
        part = lambda a, b, hz: level(array('f', bytes(4*4800))+pcm[int(a*48000):int(b*48000)], hz)
        # It comes in at one second, half a second before its own tone.
        self.assertLess(part(.2, .9, 700), .004)
        self.assertLess(part(1.05, 1.4, 700), .004)
        self.assertGreater(part(1.8, 2.8, 700), .03)
        self.assertLess(max(map(abs, pcm[-600:])), .16)
        # The clip steps aside for it, and is whole before that.
        self.assertGreater(part(.1, .8, 440), .19)
        self.assertAlmostEqual(part(1.2, 3.8, 440), .1, delta=.012)
        self.assertAlmostEqual(len(pcm)/48000, 4, delta=.05)
        # More at once, each with its own place, length and level.
        beep = self.folder/'beep.wav'
        sp.run([FF, '-v', 'error', '-y', '-f', 'lavfi', '-i', 'sine=1500:r=48000:d=2', beep], check=True)
        more = dict(file=str(beep), at=2., level=50, clip=100, fade=.1, long=.5) | {'from': 1.}
        out, _ = self.look(((0, 480),), songs=[wish | {'from': 1.}, more, more | dict(at=3.3, long=0)])
        pcm = sound(out, 0)
        part = lambda a, b, hz: level(array('f', bytes(4*4800))+pcm[int(a*48000):int(b*48000)], hz)
        for a, b, there in (1.1, 1.9, False), (2.2, 2.35, True), (2.6, 3.2, False), (3.5, 3.9, True):
            (self.assertGreater if there else self.assertLess)(part(a, b, 1500)*(1/(b-a)), .02 if there else .004, (a, b))
        self.assertGreater(part(2.6, 3.2, 700), .02)
        # The strictest of them sets the level of the clip.
        self.assertAlmostEqual(part(1.2, 3.8, 440), .1, delta=.012)
        self.assertAlmostEqual(len(pcm)/48000, 4, delta=.05)
        beep.unlink()
        with self.assertRaises(ValueError):
            self.look(((0, 480),), song=wish | dict(file=str(self.folder/'gone.mp3'), **{'from': 0}))
        song.unlink()

    def pieces(self, *shots, vesper=VESPER, **choices):
        order = self.order([[0, 120*len(shots)]], parts=[
            dict(span=[120*i, 120*i+120], fades=[[0, 0]]*3, shot=shot) for i, shot in enumerate(shots)])
        out = export(order | dict(look=choices), vesper)
        self.addCleanup(out.unlink, True)
        return out

    def test_pieces_play_at_their_own_speed(self):
        plain = self.without_tool()
        for vesper in (VESPER, plain):
            out = self.pieces({}, dict(speed=50), dict(speed=200), vesper=vesper)
            made = numbers(out)
            wanted = [*range(0, 120, 2), *range(120, 240), *range(240, 360, 4)]
            if vesper == VESPER:
                self.assertEqual(made, wanted)
            else:
                # Without the tool a frame can be off by one.
                self.assertEqual(len(made), len(wanted))
                self.assertLessEqual(max(abs(a-b) for a, b in zip(made, wanted)), 2)
            pcm = sound(out, 0)
            self.assertAlmostEqual(len(pcm)/48000, 3.5, delta=.03)
            self.assertGreater(level(pcm[48000:], 440), .1)
            out.unlink()

    def test_speeds_meet_without_a_click(self):
        # A pure tone has no steep steps, unless two pieces do not fit together.
        speeds = 100, 250, 175, 100, 30, 100, 175, 250
        parts = [dict(span=[60*i, 60*i+60], fades=[[0, 0]]*3, shot=dict(speed=v)) for i, v in enumerate(speeds)]
        out = export(self.order([[0, 480]], parts=parts, Mic=dict(muted=True), Discord=dict(muted=True)) | dict(look={}))
        pcm = sound(out, 0)
        steps = sorted(abs(b-a) for a, b in zip(pcm[2000:-3000], pcm[2001:]))
        usual, worst = steps[len(steps)//2], steps[-1]
        print(f'steepest step {worst:.4f}, usual {usual:.4f}, a 440 Hz tone of .2 has at most {.2*2*math.pi*440/48000:.4f}')
        self.assertLess(worst, .03)
        out.unlink()

    def test_a_popping_word_is_where_the_preview_has_it(self):
        frames = []
        for motion in 0, 3:
            layer = dict(text='III', size=20, x=50, y=50, motion=motion, style=3, **{'from': 60, 'to': 400})
            out, _ = self.look(((0, 480),), layers=[layer])
            raw = run_bytes([FF, '-v', 'error', '-i', out, '-vf', "select='between(n,28,70)',scale=480:270:flags=area,format=gray",
                             '-fps_mode', 'passthrough', '-f', 'rawvideo', 'pipe:1'])
            frames.append([raw[i:i+480*270] for i in range(0, len(raw), 480*270)])
            out.unlink()
        for k in range(len(frames[0])):
            self.assertEqual(len(frames[1][k]), 480*270)
        # The last stroke of the word lies over a block of the picture that stays dark.
        def tall(shots, k):
            rows = [y for y in range(270) if any(shots[k][y*480+x] > 120 for x in range(243, 268))]
            return rows[-1]-rows[0]+1 if rows else 0
        whole = tall(frames[0], 40)
        for k in 5, 8, 12, 20, 40:
            t = (k+28-30)/60
            want = max(.02, 1-math.exp(-14*min(t, .45))*math.cos(20*min(t, .45)))
            self.assertAlmostEqual(tall(frames[1], k)/whole, want, delta=.09, msg=k)

    def test_a_moment_plays_twice(self):
        for copy in False, True:
            # The second one starts inside the first, and the third where the second began.
            self.check([[0, 240], [120, 240], [120, 360]], copy)
        parts = [dict(span=[0, 240], fades=[[0, 0]]*3), dict(span=[120, 240], fades=[[0, 0]]*3, shot=dict(speed=50, enter='White')),
                 dict(span=[240, 300], fades=[[0, 0]]*3)]
        out = export(self.order([[0, 240], [120, 300]], parts=parts) | dict(look={}))
        shown = numbers(out)
        self.assertEqual(len(shown), 120+120+30)
        # The flash hides a few frames of the second showing.
        want = [2*n for n in range(120)]+[120+n for n in range(120)]+[240+2*n for n in range(30)]
        clear = [n for n in range(270) if not 115 <= n < 145]
        self.assertTrue(all(abs(shown[n]-want[n]) <= 1 for n in clear), [(n, shown[n], want[n]) for n in clear if abs(shown[n]-want[n]) > 1][:8])
        out.unlink()

    def test_inputs_follow_cuts_and_speeds(self):
        # W is held for source frames 60 to 89, and from 300 on. Then a controller.
        w, a = 1 << 8, 1 << 12
        times = [(0, 1, 0), (60, 1, w), (90, 1, 0), (300, 1, w), (420, 2, a)]
        steps = [[round(f*1000/FPS), who, held, [0]*6] for f, who, held in times]
        file = self.folder/'inputs of a clip.json'
        file.write_text(json.dumps(dict(clip=str(self.source), steps=steps)))
        keys = dict(file=str(file), size=25, x=50, y=50, opacity=100)
        parts = [dict(span=[30, 150], fades=[[0, 0]]*3),
                 dict(span=[270, 330], fades=[[0, 0]]*3, shot=dict(speed=50)),
                 dict(span=[400, 480], fades=[[0, 0]]*3, shot=dict(hold=5))]
        out = export(self.order([p['span'] for p in parts], parts=parts) | dict(look=dict(keys=keys)))
        # The middle of W and of A on the controller, in a frame of 1920 by 1080.
        unit = 480/9.9
        left, top = 960-240, 540-480*5.2/9.9/2
        spots = dict(w=(2.7, 1.35), a=(7.14, 2.74))
        crops = ';'.join(f'[s{n}]crop=4:4:{int(left+x*unit)}:{int(top+y*unit)},scale=1:1:flags=area[{n}]'
                         for n, (x, y) in spots.items())
        raw = run_bytes([FF, '-v', 'error', '-i', out, '-filter_complex',
                         f'[0:v]format=rgb24,split[sw][sa];{crops};[w][a]hstack[o]', '-map', '[o]', '-f', 'rawvideo', 'pipe:1'])
        frames = [(raw[i:i+3], raw[i+3:i+6]) for i in range(0, len(raw), 6)]
        self.assertEqual(len(frames), 60+60+30+40)
        # The source frame of each finished one: normal, half speed, still, normal.
        source = [30+2*n for n in range(60)]+[270+n for n in range(60)]+[400]*30+[400+2*n for n in range(40)]
        for n, (f, (key, button)) in enumerate(zip(source, frames)):
            if 60 <= f < 90 or 300 <= f < 420:
                self.assertGreater(min(key), 200, (n, f))
            elif f < 60 or 108 <= f < 300:
                self.assertLess(max(key), 150, (n, f))
            if f >= 446:
                r, g, b = button
                self.assertTrue(g > 180 and g > r+40 and g > b+60, (n, f, r, g, b))
        out.unlink()
        # Without its file there is a clear failure, never a video that lacks it.
        file.unlink()
        with self.assertRaises(Exception):
            export(self.order([[0, 60]]) | dict(look=dict(keys=keys)))

    def test_the_webcam_follows_cuts_and_shapes(self):
        # Red for the clip's first second, then green, then blue. One camera picture is 4 frames.
        camera = self.folder/'camera.mp4'
        run_bytes([FF, '-v', 'error', '-y', *sum((['-f', 'lavfi', '-i', f'color={c}:s=640x360:r=30:d={d}'] for c, d in
                   (('red', 1.5), ('lime', 1), ('blue', 1))), []), '-filter_complex',
                   '[0][1][2]concat=n=3,scale=out_color_matrix=bt709,format=yuv420p', '-colorspace', 'bt709', '-color_range', 'tv',
                   '-c:v', 'h264_nvenc', '-bf', '0', '-g', '30', camera])
        about = self.folder/'webcam of a clip.json'
        # It began half a second before the clip, and stopped before its end.
        about.write_text(json.dumps(dict(clip=str(self.source), wide=16/9, parts=[
            {'file': str(camera), 'at': -.5, 'from': 0, 'to': 3}])))
        place = dict(file=str(about), size=25, x=0, y=100, round=False, mirror=False, wide=16/9)
        spans = [[60, 180], [300, 480]]
        def colours(out, at, size):
            raw = run_bytes([FF, '-v', 'error', '-i', out, '-vf', f'crop={size}:{size}:{at[0]}:{at[1]},scale=1:1:flags=area,format=rgb24',
                             '-f', 'rawvideo', 'pipe:1'])
            return [max(range(3), key=lambda c: raw[i+c]) if max(raw[i:i+3]) > 120 > sorted(raw[i:i+3])[1] else None
                    for i in range(0, len(raw), 3)]
        # A rectangle of 480 by 270 in the lower left corner of a wide video.
        out, _ = self.look(spans, cam=place)
        seen = colours(out, (200, 900), 40)
        self.assertEqual(len(seen), 150)
        want = [0]*30+[1]*30+[2]*30+[None]*60
        wrong = [n for n in range(150) if n not in (29, 30, 31, 89, 90, 91) and seen[n] != want[n]]
        self.assertFalse(wrong, [(n, seen[n], want[n]) for n in wrong[:6]])
        out.unlink()
        # A circle has empty corners, and stays inside a tall video.
        out, _ = self.look(spans, shape='tall', cam=place | dict(round=True))
        middle, corner = colours(out, (220, 1660), 40), colours(out, (4, 1444), 12)
        self.assertEqual(middle[10], 0)
        self.assertNotEqual(corner[10], 0)
        out.unlink()

    def test_real_light_makes_the_hdr_video(self):
        # Left white, right grey. For the first second white was four times as bright.
        clip = self.folder/'bright.mp4'
        run_bytes([FF, '-v', 'error', '-y', '-f', 'lavfi', '-i', f'color=white:s=1920x1080:r={FPS}:d=2', '-f', 'lavfi', '-i',
                   'anullsrc=r=48000:cl=stereo', '-t', '2', '-vf', 'drawbox=x=960:w=960:h=1080:color=gray:t=fill,scale=out_color_matrix=bt709:out_range=tv,format=yuv420p',
                   '-c:v', 'h264_nvenc', '-bf', '0', '-g', str(FPS), '-profile:v', 'high', '-colorspace', 'bt709', '-color_range', 'tv',
                   '-video_track_timescale', str(FPS*1000), '-c:a', 'aac', '-metadata:s:a:0', 'handler_name=Game', '-f', 'mp4', clip])
        (self.folder/'light').mkdir()
        light = self.folder/'light'/'bright.mp4.0.mp4'
        code = lambda times: 16+219*(math.log2(times)+.25)/5
        run_bytes([FF, '-v', 'error', '-y', '-f', 'lavfi', '-i', 'color=black:s=960x540:r=60:d=2.2', '-vf',
                   f"format=yuv420p,geq=lum='if(lt(T,1.1),{code(4):.1f},{code(1):.1f})':cb=128:cr=128", '-c:v', 'h264_nvenc', '-bf', '0', '-g', '60', light])
        # It began a tenth of a second before the clip.
        about = dict(clip=str(clip), wide=16/9, white=200, parts=[{'file': str(light), 'at': -.1, 'from': 0, 'to': 2}])
        (self.folder/'light'/'bright.mp4.json').write_text(json.dumps(about))
        order = self.order([[60, 180]]) | dict(source=str(clip), bytes=clip.stat().st_size, frames=2*FPS, look=dict(hdr=True),
                                               sounds=[dict(name='Game', muted=False, level=100)])
        os.environ['VESPER_NOTES'] = str(self.folder/'notes.jsonl')
        try:
            out = export(order)
        finally:
            del os.environ['VESPER_NOTES']
        raw = run_bytes([FF, '-v', 'error', '-i', out, '-filter_complex', '[0]split[a][b];[a]crop=64:64:400:500[a];[b]crop=64:64:1400:500[b];'
                         '[a][b]hstack,scale=2:1:flags=neighbor:in_color_matrix=bt2020:in_range=tv,format=rgb48le', '-f', 'rawvideo', 'pipe:1'])
        from hdr_check import nits
        shown = [[nits([v/65535 for v in struct.unpack('<3H', raw[i+k*6:i+k*6+6])])[1] for k in (0, 1)] for i in range(0, len(raw), 12)]
        self.assertEqual(len(shown), 60)
        grey = 200*((128/255+.055)/1.055)**2.4
        print('white', round(shown[10][0]), 'then', round(shown[50][0]), 'grey', round(shown[10][1]), 'of', round(grey))
        for n, (white, dark) in enumerate(shown):
            if n != 30:
                self.assertAlmostEqual(white, 800 if n < 30 else 200, delta=40 if n < 30 else 12, msg=n)
            self.assertAlmostEqual(dark, grey, delta=4, msg=n)
        for file in (out, light, clip, self.folder/'light'/'bright.mp4.json'):
            file.unlink()

    def test_a_cutout_shows_its_part_of_the_game(self):
        # Four colours. The lower right one is yellow for half a second, then red.
        clip = self.folder/'corners.mp4'
        box = lambda x, y, c, when='': f"drawbox=x={x}:y={y}:w=960:h=540:color={c}:t=fill{when}"
        run_bytes([FF, '-v', 'error', '-y', '-f', 'lavfi', '-i', f'color=black:s=1920x1080:r={FPS}:d=2', '-f', 'lavfi', '-i', 'anullsrc=r=48000:cl=stereo',
                   '-t', '2', '-vf', ','.join([box(0, 0, 'white'), box(960, 0, 'lime'), box(0, 540, 'blue'), box(960, 540, 'yellow'),
                                               box(960, 540, 'red', ":enable='gte(t,1)'"), 'scale=out_color_matrix=bt709:out_range=tv', 'format=yuv420p']),
                   '-c:v', 'h264_nvenc', '-bf', '0', '-g', str(FPS), '-profile:v', 'high', '-colorspace', 'bt709', '-color_range', 'tv', '-video_track_timescale',
                   str(FPS*1000), '-c:a', 'aac', '-metadata:s:a:0', 'handler_name=Game', '-f', 'mp4', clip])
        # The lower right quarter, near the top of a tall video. The first piece is zoomed and shakes.
        cutouts = [dict(area=[.5, .5, .5, .5], x=50, y=20, size=30, round=False), dict(area=[.55, .1, .2, .2], x=50, y=80, size=20, round=True)]
        parts = [dict(span=[60, 180], fades=[[0, 0]], shot=dict(zoom=200, x=0, y=0, shake=True)), dict(span=[180, 240], fades=[[0, 0]], shot=dict(speed=50))]
        order = self.order([[60, 240]], parts=parts) | dict(source=str(clip), bytes=clip.stat().st_size, frames=2*FPS, sounds=[dict(name='Game', muted=False, level=100)])
        for hdr in False, True:
            out = export(order | dict(look=dict(shape='tall', cutouts=cutouts, hdr=hdr)))
            crop = lambda x, y: f'crop=16:16:{x}:{y},scale=1:1:flags=area'
            raw = run_bytes([FF, '-v', 'error', '-i', out, '-filter_complex', f'[0]split=4[a][b][c][d];[a]{crop(532, 376)}[a];[b]{crop(532, 1528)}[b];[c]{crop(260, 226)}[c];'
                             f'[d]{crop(100, 960)}[d];[a][b][c][d]hstack=4,format=rgb24', '-f', 'rawvideo', 'pipe:1'])
            frames = [[tuple(raw[i+k*3:i+k*3+3]) for k in range(4)] for i in range(0, len(raw), 12)]
            self.assertEqual(len(frames), 60+60)
            for n, (first, second, edge, game) in enumerate(frames):
                red, green, blue = first
                self.assertTrue(red > 120 and blue < 110 and (green > 150 if n < 30 else green < 130), (hdr, n, first))
                self.assertTrue(second[1] > 120 and max(second[0], second[2]) < (190 if hdr else 140), (hdr, n, second))
                self.assertTrue(red-edge[0] < 60, (hdr, n, edge))
            # What lies under them is still the zoomed game.
            self.assertGreater(min(frames[20][3]), 120)
            out.unlink()
        clip.unlink()

    def test_a_frame_stands_still(self):
        plain = self.without_tool()
        for vesper in (VESPER, plain):
            out = self.pieces({}, dict(hold=5), dict(hold=10, speed=200), vesper=vesper)
            wanted = [*range(0, 120, 2), *[120]*30, *range(120, 240, 2), *[240]*60, *range(240, 360, 4)]
            made = numbers(out)
            self.assertEqual(len(made), len(wanted))
            self.assertLessEqual(max(abs(a-b) for a, b in zip(made, wanted)), 0 if vesper == VESPER else 4)
            pcm = sound(out, 0)
            self.assertAlmostEqual(len(pcm)/48000, 4, delta=.03)
            part = lambda a, b: level(array('f', bytes(4*4800))+pcm[int(a*48000):int(b*48000)], 440)
            for a, b, there in (.1, .9, True), (1.05, 1.45, False), (1.6, 2.4, True), (2.55, 3.45, False), (3.6, 3.9, True):
                (self.assertGreater if there else self.assertLess)(part(a, b), .15 if there else .004, (a, b))
            out.unlink()

    def test_a_piece_zooms_where_it_looks(self):
        # The last blocks are black and white. Zoomed there, half is white.
        shade = lambda path, at: run_bytes([FF, '-v', 'error', '-ss', str(at), '-i', path, '-frames:v', '1', '-vf',
                                            'scale=8:1:flags=area,format=gray', '-f', 'rawvideo', 'pipe:1'])
        for vesper in (VESPER, self.without_tool()):
            out = self.pieces({}, dict(zoom=400, x=100, y=50), vesper=vesper)
            self.assertEqual([v > 125 for v in shade(out, 1.7)][4:], [False, False, True, True])
            out.unlink()

    def test_joins_and_layers_cover_the_right_frames(self):
        mark = self.folder/'mark.png'
        sp.run([FF, '-v', 'error', '-y', '-f', 'lavfi', '-i', 'color=red:s=64x64', '-frames:v', '1', mark], check=True)
        out = self.pieces({}, dict(enter='White'), dict(enter='Black'), layers=[
            dict(file=str(mark), size=10, x=50, y=25, **{'from': 60, 'to': 180}),
            dict(text="it's 100%: ok, \u00e9", y=75, motion=2, style=1, **{'from': 260, 'to': 330})], ending=True)
        raw = run_bytes([FF, '-v', 'error', '-i', out, '-vf',
                         'scale=16:9:flags=area:in_color_matrix=bt709:in_range=tv,format=rgb24', '-f', 'rawvideo', 'pipe:1'])
        size = 16*9*3
        frame = lambda i: raw[i*size:(i+1)*size]
        self.assertEqual(len(raw)//size, 180)
        self.assertGreater(min(frame(60)[:48]), 225)
        self.assertLess(max(frame(120)[:48]), 45)
        self.assertLess(max(frame(179)), 40)
        red = lambda i: (lambda p: p[0]-p[1])(frame(i)[(2*16+8)*3:][:3])
        self.assertLess(red(28), 60)
        self.assertGreater(red(32), 80)
        self.assertGreater(red(80), 80)
        self.assertLess(red(92), 60)
        mark.unlink()

    def test_a_kick_moves_like_the_preview(self):
        def view(shot, t):
            ease = lambda p: (lambda q: q*q*(3-2*q))(min(1, max(0, p)))
            end = 1-ease((t-.6)/.3)
            punch = .24*ease(t/.07)*math.exp(-5*max(t-.07, 0))*end if 'punch' in shot else 0
            shake = .03*math.exp(-3.5*t)*end if 'shake' in shot else 0
            zoom = 1+punch+2.2*shake
            w, h = 1920/zoom, 1080/zoom
            return ((1920-w)/2+shake*math.sin(9.5*math.tau*t)*w, (1080-h)/2+.8*shake*math.sin(12.5*math.tau*t+.9)*h, w, h)
        # A white dot on black, whose place in the picture tells the view.
        kept, self.__class__.source = self.source, self.folder/'dot.mp4'
        try:
            sp.run([FF, '-v', 'error', '-y', '-f', 'lavfi', '-i', f'color=black:s=1920x1080:r={FPS}:d=4', '-vf',
                    'drawbox=x=1430:y=790:w=20:h=20:c=white:t=fill,format=yuv420p', '-c:v', 'h264_nvenc', '-bf', '0', '-g',
                    str(FPS), '-profile:v', 'high', '-video_track_timescale', str(FPS*1000), self.source], check=True)
            for shot in (dict(punch=True), dict(shake=True), dict(punch=True, shake=True)):
                order = self.order([[0, 240]], parts=[dict(span=[0, 120], fades=[]), dict(span=[120, 240], fades=[], shot=shot)])
                out = export(order | dict(look={}, sounds=[]))
                raw = run_bytes([FF, '-v', 'error', '-i', out, '-vf', 'format=gray', '-f', 'rawvideo', 'pipe:1'])
                size, worst = 1920*1080, 0
                for frame in (30, 60, 61, 63, 65, 68, 72, 80, 90, 110, 118):
                    data = raw[frame*size:(frame+1)*size]
                    rows = [y for y in range(700, 1000) if max(data[y*1920:(y+1)*1920]) > 120]
                    line = data[rows[len(rows)//2]*1920:][:1920]
                    cols = [x for x in range(1920) if line[x] > 120]
                    seen = ((cols[0]+cols[-1]+1)/2, (rows[0]+rows[-1]+1)/2)
                    x, y, w, h = view(shot, (frame-60)/60) if frame >= 60 else (0, 0, 1920, 1080)
                    due = ((1440-x)*1920/w, (800-y)*1080/h)
                    worst = max(worst, abs(seen[0]-due[0]), abs(seen[1]-due[1]))
                self.assertLess(worst, 1.6, shot)
                out.unlink()
        finally:
            self.source.unlink(missing_ok=True)
            self.__class__.source = kept

    def test_a_blend_goes_on_with_the_piece_before(self):
        spans, last = [[0, 120], [240, 480]], [[0, 120], [400, 480]]
        for vesper in (VESPER, self.without_tool()):
            for cuts, shot in ((spans, {}), (spans, dict(speed=200)), (last, {})):
                parts = [dict(span=s, fades=[[0, 0]]*3, shot=k) for s, k in zip(cuts, ({}, dict(enter='Blend') | shot))]
                out = export(self.order(cuts, parts=parts) | dict(look={}), vesper)
                kind = run_text([PROBE, '-v', 'error', '-select_streams', 'v', '-show_entries', 'stream=pix_fmt',
                                 '-of', 'csv=p=0', out]).strip()
                self.assertEqual(kind, 'yuv420p')
                raw = run_bytes([FF, '-v', 'error', '-i', out, '-vf', 'scale=16:1:flags=area,format=gray',
                                 '-fps_mode', 'passthrough', '-f', 'rawvideo', 'pipe:1'])
                step = 2*shot.get('speed', 100)//100
                self.assertAlmostEqual(len(raw)//16, 60+(cuts[1][1]-cuts[1][0])/step, delta=1)
                bits = lambda n: [255*(n >> b & 1) for b in range(14)]
                for j in (0, 6, 12, 18, 24, 29, 30, 36):
                    old, new, part = bits(120+j*step), bits(cuts[1][0]+j*step), max(0, 1-j/30)
                    got = raw[(60+j)*16:][:14]
                    wrong = [abs(g-(a*part+b*(1-part))) for g, a, b in zip(got, old, new)]
                    # The low bits change with every frame, so rates may differ by one.
                    self.assertLess(max(wrong[3:]), 16, (vesper == VESPER, shot, j, list(got), old, new))
                # The sound still changes exactly at the cut.
                self.assertAlmostEqual(len(sound(out, 0))/48000, 1+(cuts[1][1]-cuts[1][0])/120*2/step, delta=.03)
                out.unlink()

    def test_looks_reject_unknown_or_extreme_settings(self):
        for bad in (dict(zoom=900), dict(shape='round'), dict(height=1079), dict(speed=-1), dict(caption=5)):
            with self.assertRaises(ValueError):
                self.look(**bad)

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

    def test_a_piece_has_its_own_volume(self):
        none = [[0, 0]]*3
        parts = [dict(span=[0, 120], fades=none), dict(span=[120, 200], fades=none, shot=dict(loud=[25, 100, 200, 100])),
                 dict(span=[240, 480], fades=none, shot=dict(loud=[50, 100, 0, 100]))]
        for copy in (False, True):
            out = export(self.order([(0, 200), (240, 480)], copy, parts))
            game, chat = sound(out, 1), sound(out, 3)
            loud = lambda pcm, frame: max(map(abs, pcm[frame*400-240:frame*400+240]))
            for frame, wanted in (60, .2), (118, .2), (129, .125), (145, .05), (198, .05), (205, .1), (430, .1):
                self.assertAlmostEqual(loud(game, frame), wanted, delta=.012, msg=(copy, frame))
            for frame, wanted in (60, .2), (129, .3), (160, .4), (205, 0), (430, 0):
                self.assertAlmostEqual(loud(chat, frame), wanted, delta=.018, msg=(copy, frame))
            # The Mix is made again from them. Discord is at 40% in it.
            self.assertAlmostEqual(loud(sound(out, 0), 160), .05+.16, delta=.015)
        with self.assertRaises(ValueError):
            export(self.order([(0, 120)], True, [dict(span=[0, 120], fades=none, shot=dict(loud=[201]*4))]))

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
        for moment in (0, .3, .8):
            with self.assertRaises(InterruptedError):
                export(self.order([(0, 480)]) | dict(look=dict(speed=25, blur=100, height=2160)), cancel=moment)
            self.assertEqual(set(self.folder.iterdir()), before)


if __name__ == '__main__':
    unittest.main()
