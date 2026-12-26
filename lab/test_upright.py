"""Recordings of 1080 by 1920: edited, shared, joined and converted.

The same numbered frames and clicks as in the other tests, upright."""
import json
from pathlib import Path
import subprocess as sp
import tempfile
import unittest

import test_timeline
import test_export
from test_export import FF, PROBE, VESPER, export, run_bytes, run_text
from test_timeline import FPS, clip, convert


def size(path):
    out = run_text([PROBE, '-v', 'error', '-select_streams', 'v', '-show_entries', 'stream=width,height', '-of', 'csv=p=0', path])
    return tuple(map(int, out.strip().split(',')))


def grey(path, places, frame=0):
    """The brightness of small squares, by their middle."""
    w, h = size(path)
    raw = run_bytes([FF, '-v', 'error', '-i', path, '-vf', f'select=eq(n\\,{frame}),extractplanes=y', '-frames:v', '1', '-f', 'rawvideo', 'pipe:1'])
    return [sum(raw[(y+j)*w+x+i] for i in range(-4, 4) for j in range(-4, 4))/64 for x, y in places]


def middle(path):
    """The number of each frame, read from its middle line."""
    w, h = size(path)
    raw = run_bytes([FF, '-v', 'error', '-i', path, '-vf', f'crop={w}:16:0:{h//2-8},scale=16:1:flags=area,format=gray', '-fps_mode',
                     'passthrough', '-f', 'rawvideo', 'pipe:1'])
    return [sum((raw[i+bit] > 125) << bit for bit in range(14)) for i in range(0, len(raw), 16)]


class Upright(unittest.TestCase):
    order, packets = test_export.Export.order, test_export.Export.packets
    without_tool, check = test_export.Export.without_tool, test_export.Export.check

    @classmethod
    def setUpClass(cls):
        cls.temp = tempfile.TemporaryDirectory()
        cls.folder = f = Path(cls.temp.name)
        cls.source = f/'upright.mp4'
        clip(cls.source, f, 0, ['Mix', 'Game', 'Mic', 'Discord'], '-c:v h264_nvenc -profile:v high', size='1080:1920')
        # Dark at the top, light at the bottom, and a bright left side.
        cls.ramp = f/'ramp.mp4'
        run_bytes([FF, '-v', 'error', '-f', 'lavfi', '-i', 'color=black:s=1080x1920:r=60:d=1', '-f', 'lavfi', '-i', 'anullsrc=r=48000:cl=stereo',
                   '-t', '1', '-vf', "format=yuv420p,geq=lum='if(lt(X,60),235,30+Y/10)':cb=128:cr=128", '-c:v', 'h264_nvenc', '-bf', '0', '-g', '60',
                   '-profile:v', 'high', '-video_track_timescale', '60000', '-c:a', 'aac', '-metadata:s:a:0', 'handler_name=Game', cls.ramp])

    @classmethod
    def tearDownClass(cls):
        assert not [p for p in cls.folder.iterdir() if p.name.startswith('.')]
        cls.temp.cleanup()

    def look(self, vesper=VESPER, **choices):
        """The ramp as a finished video."""
        # The exporter sees for itself that the clip is upright.
        look = dict(rate=60) | choices
        order = dict(source=str(self.ramp), folder=str(self.folder), bytes=self.ramp.stat().st_size, title='', fps=60, frames=60,
                     spans=[[0, 60]], copy=False, sounds=[dict(name='Game', muted=False, level=100)], parts=[], look=look)
        return export(order, vesper)

    def test_exact_cuts_and_copies_stay_upright(self):
        for spans, copy in (([(37, 151), (203, 204), (299, 480)], False), ([(0, 77), (120, 200), (360, 480)], True)):
            self.assertEqual(size(self.check(spans, copy)), (1080, 1920))

    def test_exact_cuts_copy_everything_after_the_next_keyframe(self):
        out = self.check([(37, 151), (239, 480)], False)
        self.assertEqual(self.packets(out)[115:], self.packets(self.source)[240:])

    def test_its_own_shape_keeps_all_of_it(self):
        out = self.look(shape='tall', rate=30)
        self.assertEqual(size(out), (1080, 1920))
        top, middle, bottom, left = grey(out, [(540, 20), (540, 960), (540, 1900), (20, 960)])
        for value, wanted in (top, 32), (middle, 126), (bottom, 220), (left, 235):
            self.assertAlmostEqual(value, wanted, delta=5)

    def test_a_wide_crop_takes_the_full_width_where_it_is_asked(self):
        for vesper in (VESPER, self.without_tool()):
            for y, first, last in (0, 32, 90), (50, 96, 155), (100, 162, 221):
                out = self.look(vesper, shape='wide', y=y)
                self.assertEqual(size(out), (1920, 1080))
                top, bottom, left = grey(out, [(960, 12), (960, 1068), (30, 540)])
                self.assertAlmostEqual(top, first, delta=6)
                self.assertAlmostEqual(bottom, last, delta=6)
                self.assertAlmostEqual(left, 235, delta=6)
                out.unlink()

    def test_soft_edges_are_at_the_sides(self):
        for vesper in (VESPER, self.without_tool()):
            for shape, wide, high, inner in ('wide', 1920, 1080, 608), ('square', 1080, 1080, 608):
                out = self.look(vesper, shape=shape, blurred=True)
                self.assertEqual(size(out), (wide, high))
                left = (wide-inner)//2
                # All of it in the middle: its bright side, its top and its bottom.
                side, top, bottom = grey(out, [(left+16, 540), (wide//2, 8), (wide//2, high-8)])
                self.assertAlmostEqual(side, 235, delta=8)
                self.assertAlmostEqual(top, 32, delta=8)
                self.assertAlmostEqual(bottom, 220, delta=8)
                # The edges are neither black nor as bright as that.
                self.assertTrue(all(20 < v < 215 for v in grey(out, [(left//2, 540), (wide-left//2, 540)])))
                out.unlink()

    def test_hdr_is_upright_too(self):
        out = self.look(shape='tall', hdr=True, lift=dict(own=True, strength=100, peak=1000))
        self.assertEqual(size(out), (1080, 1920))

    def test_a_part_of_the_picture_again(self):
        # A piece of the bright side over the middle.
        cutout = dict(area=[0, .5, .055, .05], x=50, y=50, size=20)
        out = self.look(shape='tall', cutouts=[cutout])
        inside, above = grey(out, [(540, 960), (540, 500)])
        self.assertAlmostEqual(inside, 235, delta=8)
        self.assertAlmostEqual(above, 80, delta=8)

    def test_a_copy_for_tiktok(self):
        out = self.look(shape='tall', post=True)
        self.assertEqual(size(self.folder/'TikTok'/out.name), (1080, 1920))

    def test_videos_from_phones_are_turned(self):
        # Stored on its side, with a note for players to turn it.
        phone, made = self.folder/'phone.mp4', self.folder/'converted.mp4'
        run_bytes([FF, '-v', 'error', '-i', self.ramp, '-vf', 'transpose=1', '-c:v', 'libx264', '-preset', 'ultrafast', '-f', 'mp4', self.folder/'side.mp4'])
        run_bytes([FF, '-v', 'error', '-display_rotation', '90', '-i', self.folder/'side.mp4', '-c', 'copy', phone])
        self.assertEqual(size(phone), (1920, 1080))
        self.assertEqual(convert(phone, made, 60, True), 0)
        self.assertEqual(size(made), (1080, 1920))
        top, bottom, left = grey(made, [(540, 20), (540, 1900), (20, 960)])
        self.assertAlmostEqual(top, 32, delta=6)
        self.assertAlmostEqual(bottom, 220, delta=6)
        self.assertAlmostEqual(left, 235, delta=6)

    def test_a_wide_clip_fits_on_an_upright_timeline(self):
        wide, made = self.folder/'wide.mp4', self.folder/'fitted.mp4'
        run_bytes([FF, '-v', 'error', '-f', 'lavfi', '-i', 'color=white:s=1920x1080:r=60:d=1', '-c:v', 'libx264', '-pix_fmt', 'yuv420p', wide])
        self.assertEqual(convert(wide, made, 60, True), 0)
        self.assertEqual(size(made), (1080, 1920))
        above, middle = grey(made, [(540, 400), (540, 960)])
        self.assertTrue(above < 24 and middle > 225, (above, middle))

    def test_a_reel_is_only_upright_when_all_of_it_is(self):
        wide = self.folder/'level.mp4'
        clip(wide, self.folder, 0, ['Game'], '-c:v h264_nvenc -profile:v high')
        for clips, wanted in ([self.source, self.source], (1080, 1920)), ([self.source, wide], (1920, 1080)):
            wish = dict(clips=[dict(path=str(c), at=2) for c in clips], each=2)
            before = set(self.folder.glob('Reel-*'))
            with sp.Popen([VESPER, '--work', 'reel', self.folder], stdin=sp.PIPE, stdout=sp.PIPE, stderr=sp.PIPE, text=True) as job:
                job.stdin.write(json.dumps(wish)+'\n')
                job.stdin.flush()
                job.stdout.read()
                self.assertEqual(job.wait(), 0)
            made, = set(self.folder.glob('Reel-*'))-before
            self.assertEqual(size(made), wanted)


class UprightTimeline(test_timeline.Timeline):
    """Every way to export a timeline, with upright clips."""
    size, other, upright = '1080:1920', '720:1280', True
    # These bring wide clips of their own.
    test_an_hdr_clip_gets_the_colours_it_had = test_an_hdr_clip_shines_as_before = None



class FineTimeline(test_timeline.Timeline):
    """The same with recordings in 1440p, and a smaller clip among them."""
    size, other, lines = '2560:1440', '1920:1080', 1440
    test_an_hdr_clip_gets_the_colours_it_had = test_an_hdr_clip_shines_as_before = None


class Sizes(unittest.TestCase):
    """Recordings of other sizes than 1080p."""
    order, check = test_export.Export.order, test_export.Export.check

    @classmethod
    def setUpClass(cls):
        cls.temp = tempfile.TemporaryDirectory()
        cls.folder = Path(cls.temp.name)

    @classmethod
    def tearDownClass(cls):
        cls.temp.cleanup()

    def take(self, wide, high):
        self.source = self.folder/f'{wide}.mp4'
        clip(self.source, self.folder, 0, ['Mix', 'Game', 'Mic', 'Discord'], '-c:v h264_nvenc -profile:v high', size=f'{wide}:{high}')

    def test_cuts_copies_and_shared_videos(self):
        for wide, high in (1280, 720), (2560, 1440), (3840, 2160), (1440, 2560):
            self.take(wide, high)
            up = high > wide
            for spans, copy in (([(37, 151), (299, 480)], False), ([(0, 77), (120, 200)], True)):
                out = self.check(spans, copy)
                self.assertEqual(size(out), (wide, high))
                out.unlink()
            for look, wanted in ((dict(shape='tall' if up else 'wide', height=min(wide, high)), (wide, high)),
                                 (dict(shape='wide', height=1080), (1920, 1080)), (dict(shape='tall', height=1080, blurred=True), (1080, 1920))):
                out = export(self.order([[60, 180]]) | dict(look=dict(look, rate=60)))
                self.assertEqual(size(out), wanted)
                # The frames in their order, where the width is all there.
                if look['shape'] == 'wide' or up or look.get('blurred'):
                    found = middle(out)
                    self.assertLessEqual(max(abs(a-b) for a, b in zip(found, range(60, 180, 2))), 1, (wide, look))
                out.unlink()

    def test_a_clip_of_another_size_fits(self):
        self.take(1920, 1080)
        made = self.folder/'larger.mp4'
        self.assertEqual(convert(self.source, made, FPS, False, 1440), 0)
        self.assertEqual(size(made), (2560, 1440))

if __name__ == '__main__':
    unittest.main()
