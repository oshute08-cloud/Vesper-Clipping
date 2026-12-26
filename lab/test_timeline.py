"""Export from a timeline of clips that stay in their own files.

Frame numbers and clicks tell whether every picture and sound comes from the
right place, also where two clips meet."""
import hashlib
import json
from pathlib import Path
import subprocess as sp
import tempfile
import unittest

from test_export import FF, VESPER, export, numbers, picture, sound, streams, tone

FPS, FRAMES = 120, 480
CLICKS = [12000*k+3000 for k in range(16)]


def clip(path, folder, base, tracks, video, rate=FPS, size='1920:1080', frames=FRAMES, audio=48000):
    """Frames numbered from `base`, and clicks in the last track."""
    (folder/'v').write_bytes(b''.join(picture(base+i) for i in range(frames)))
    args = [FF, '-v', 'error', '-y', '-f', 'rawvideo', '-pix_fmt', 'gray', '-s', '16x1', '-r', str(rate), '-i', folder/'v']
    maps = ['-map', '0:v']
    for i, name in enumerate(tracks):
        raw = tone(440, .2) if name == 'Game' and len(tracks) > 1 else tone(0, 0, True)
        (folder/f'a{i}').write_bytes(raw.tobytes())
        args += ['-f', 'f32le', '-ar', '48000', '-ac', '1', '-i', folder/f'a{i}']
        maps += ['-map', f'{i+1}:a', f'-metadata:s:a:{i}', f'handler_name={name}',
                 f'-filter:a:{i}', 'anull' if name == 'Mic' else 'pan=stereo|c0=c0|c1=c0']
    sp.run([*args, *maps, '-vf', f'scale={size}:flags=neighbor,format=yuv420p', *video.split(), '-bf', '0', '-g', str(rate),
            '-video_track_timescale', str(rate*1000), '-c:a', 'aac', '-b:a', '192k', '-ar', str(audio), '-f', 'mp4', path],
           check=True)


def convert(path, target, rate, upright=False, lines=1080):
    # A worker stops when its input closes, so keep that open.
    with sp.Popen([VESPER, '--work', 'append'], stdin=sp.PIPE, stdout=sp.PIPE, text=True) as job:
        job.stdin.write(json.dumps(dict(first=str(path), next=[], target=str(target), rate=rate, frame=dict(upright=upright, lines=lines)))+'\n')
        job.stdin.flush()
        job.stdout.read()
        return job.wait()


class Timeline(unittest.TestCase):
    # Of recordings, and of a video from elsewhere.
    size, other, upright, lines = '1920:1080', '1280:720', False, 1080

    @classmethod
    def setUpClass(cls):
        cls.temp = tempfile.TemporaryDirectory()
        cls.folder = f = Path(cls.temp.name)
        one, two, three = f/"it's one.mp4", f/'two.mp4', f/'three.mov'
        clip(one, f, 0, ['Mix', 'Game', 'Mic'], '-c:v h264_nvenc -profile:v high', size=cls.size)
        # Other headers, and only one track.
        clip(two, f, 1000, ['Game'], '-c:v libx264 -preset ultrafast -profile:v main -refs 3', size=cls.size)
        # From elsewhere: another size, rate, codec and sample rate.
        clip(three, f, 2000, ['Game'], '-c:v libx265 -preset ultrafast -x265-params log-level=none', 60, cls.other, 240, 44100)
        ready = f/'ready.mp4'
        assert convert(three, ready, FPS, cls.upright, cls.lines) == 0
        cls.files = [one, two, three]
        cls.digests = [hashlib.sha256(p.read_bytes()).digest() for p in cls.files]
        part = lambda p, names, ready=None: dict(path=str(p), clip=p.name, frames=FRAMES, names=names) | (
            dict(ready=str(ready)) if ready else {})
        cls.line = f/'a line.strip'
        cls.line.write_text(json.dumps(dict(title='', fps=FPS, upright=cls.upright, lines=cls.lines, parts=[
            part(one, ['Game', 'Mic']), part(two, ['Game']), part(three, ['Game'], ready), part(one, ['Game', 'Mic'])])))
        # What every frame shows, and where the clicks are.
        cls.shown = [*range(480), *range(1000, 1480), *(2000+i//2 for i in range(480)), *range(480)]
        cls.clicks = [[c for c in CLICKS] + [c+3*192000 for c in CLICKS],  # Mic
                      [c+192000 for c in CLICKS] + [c+2*192000 for c in CLICKS]]  # Game

    @classmethod
    def tearDownClass(cls):
        assert [hashlib.sha256(p.read_bytes()).digest() for p in cls.files] == cls.digests, 'an original changed'
        assert not [p for p in cls.folder.iterdir() if p.name.startswith('.')]
        cls.temp.cleanup()

    def order(self, spans, copy=False, look=None):
        full = [dict(name=n, muted=False, level=100) for n in ('Game', 'Mic')]
        return dict(source=str(self.line), folder=str(self.folder), bytes=0, title='', fps=FPS, frames=4*FRAMES,
                    spans=spans, copy=copy, sounds=full, parts=[]) | (dict(look=look) if look else {})

    def heard(self, path, track, wanted, spans):
        """Every click is where the picture of its moment went."""
        pcm = sound(path, track)
        at = 0
        for a, b in spans:
            for c in wanted:
                if a*400+100 <= c < b*400-300:
                    place = at+c-a*400
                    window = pcm[place-100:place+100]
                    first = next((i for i, v in enumerate(window) if abs(v) > .3), None)
                    self.assertIsNotNone(first, (track, place))
                    self.assertLess(abs(first-100), 4, (track, place, first))
            at += (b-a)*400

    def check(self, spans, copy=False):
        out = export(self.order(spans, copy))
        self.assertEqual(numbers(out), [self.shown[i] for a, b in spans for i in range(a, b)])
        names = streams(out, 0)[1]
        self.assertEqual(names, ['Mix', 'Game', 'Mic'])
        self.heard(out, 2, self.clicks[0], spans)
        self.heard(out, 1, self.clicks[1], spans)
        self.heard(out, 0, self.clicks[0]+self.clicks[1], spans)
        out.unlink()

    def test_everything_in_order(self):
        self.check([[0, 1920]])

    def test_cuts_on_any_frame_and_over_the_joins(self):
        self.check([[37, 700], [905, 1003], [1500, 1777]])

    def test_pieces_in_another_order_and_twice(self):
        self.check([[1445, 1600], [470, 490], [950, 1200], [470, 490]])

    def test_keyframe_cuts_copy_the_pictures(self):
        self.check([[120, 600], [960, 1080], [1440, 1800]], True)

    def test_shared_video(self):
        look = dict(shape='wide', height=1080, rate=60, speed=100)
        spans = [[300, 600], [900, 1100]]
        out = export(self.order(spans, look=look))
        wanted = [self.shown[i] for a, b in spans for i in range(a, b)][::2]
        found = numbers(out)
        self.assertEqual(len(found), len(wanted))
        self.assertLessEqual(max(abs(a-b) for a, b in zip(found, wanted)), 1)
        self.heard(out, 0, self.clicks[0]+self.clicks[1], spans)

    def test_an_hdr_clip_gets_the_colours_it_had(self):
        f = self.folder
        sdr, tall, back = f/'sdr.mp4', f/'tall.mp4', f/'back.mp4'
        colours = '-colorspace bt709 -color_primaries bt709 -color_trc bt709'.split()
        sp.run([FF, '-v', 'error', '-f', 'lavfi', '-i', 'testsrc2=s=1920x1080:r=60:d=1', '-pix_fmt', 'yuv420p', '-c:v', 'h264_nvenc',
                '-b:v', '40M', *colours, sdr], check=True)
        for curve in ('arib-std-b67', 'smpte2084'):
            sp.run([FF, '-v', 'error', '-y', '-i', sdr, '-vf', 'zscale=tin=iec61966-2-1:min=bt709:pin=bt709:rin=tv:t=linear:npl=203,format='
                    f'gbrpf32le,zscale=p=bt2020:t={curve}:m=bt2020nc:r=tv:npl=203,format=p010le', '-c:v', 'hevc_nvenc', '-profile:v',
                    'main10', '-b:v', '40M', '-color_primaries', 'bt2020', '-color_trc', curve, '-colorspace', 'bt2020nc', tall], check=True)
            back.unlink(missing_ok=True)
            self.assertEqual(convert(tall, back, 60), 0)
            text = sp.run([FF, '-hide_banner', '-i', back, '-i', sdr, '-lavfi', 'psnr', '-an', '-f', 'null', '-'], capture_output=True,
                          text=True).stderr
            self.assertGreater(float(text.split('average:')[1].split()[0]), 32, curve)

    def test_an_hdr_clip_shines_as_before(self):
        """Its light is kept while it is converted, and is there again in an HDR export."""
        import os
        import test_tall
        f = self.folder/'light'
        f.mkdir()
        notes, tall, ready, line = f/'clip-notes.jsonl', f/'tall.mp4', f/'0a1b.mp4', f/'7.strip'
        # From left to right 40, 203, 500 and 850 nits.
        lum = '+'.join(f'between(X,{480*i},{480*i+479})*{n/10000}' for i, n in enumerate((40, 203, 500, 850)))
        sp.run([FF, '-v', 'error', '-f', 'lavfi', '-i', f"color=black:s=1920x1080:r=60:d=2,format=gbrpf32le,trim=end_frame=1,geq=r='{lum}':g='{lum}'"
                f":b='{lum}',setparams=color_trc=linear:color_primaries=bt2020:colorspace=gbr,zscale=t=smpte2084:m=bt2020nc:r=tv:npl=10000,"
                "format=p010le,loop=119:1:0,setpts=N/60/TB", '-c:v', 'hevc_nvenc', '-profile:v', 'main10', '-b:v', '40M', '-color_primaries',
                'bt2020', '-color_trc', 'smpte2084', '-colorspace', 'bt2020nc', '-frames:v', '120', tall], check=True)
        os.environ['VESPER_NOTES'] = str(notes)
        try:
            self.assertEqual(convert(tall, ready, 60), 0)
            about = json.loads((f/'light/tall.mp4.json').read_text())
            self.assertEqual((about['white'], len(about['parts'])), (203, 1))
            line.write_text(json.dumps(dict(title='', fps=60, parts=[dict(path=str(tall), clip='', frames=120, names=[], ready=str(ready))])))
            (f/'light/7.strip.json').write_text(json.dumps(about))
            out = export(dict(source=str(line), folder=str(f), bytes=0, title='', fps=60, frames=120, spans=[[10, 100]], copy=False, sounds=[],
                              parts=[], look=dict(hdr=True)))
        finally:
            del os.environ['VESPER_NOTES']
        raw = sp.run([FF, '-v', 'error', '-ss', '0.5', '-i', out, '-frames:v', '1', '-pix_fmt', 'p010le', '-f', 'rawvideo', 'pipe:1'], check=True,
                     stdout=sp.PIPE).stdout
        at = 540*1920*2
        found = [test_tall.light(int.from_bytes(raw[at+2*x:at+2*x+2], 'little') >> 6) for x in (240, 720, 1200, 1680)]
        for v, wanted in zip(found, (40, 203, 500, 850)):
            self.assertLess(abs(v-wanted)/wanted, .08, found)

    def test_a_missing_clip_is_not_left_out(self):
        text = self.line.read_text()
        gone = self.folder/'gone.strip'
        gone.write_text(text.replace('two.mp4', 'nowhere.mp4'))
        order = self.order([[900, 1003]]) | dict(source=str(gone))
        with self.assertRaises(ValueError):
            export(order)
        # The edit can do without it, and the rest keeps its place.
        out = export(order | dict(spans=[[400, 480], [970, 1100]]))
        self.assertEqual(numbers(out), [self.shown[i] for a, b in [[400, 480], [970, 1100]] for i in range(a, b)])
        self.heard(out, 1, self.clicks[1], [[400, 480], [970, 1100]])

    def test_a_blend_holds_the_last_picture_of_its_clip(self):
        # The next clip on the timeline must not show under it.
        look = dict(shape='wide', height=1080, rate=60, speed=100)
        plain = dict(fades=[[0, 0]]*2)
        parts = [dict(span=[300, 480], shot={}) | plain, dict(span=[960, 1200], shot=dict(enter='Blend')) | plain]
        out = export(self.order([[300, 480], [960, 1200]], look=look) | dict(parts=parts))
        raw = sp.run([FF, '-v', 'error', '-i', out, '-vf', 'scale=16:1:flags=area,format=gray', '-f', 'rawvideo', 'pipe:1'],
                     check=True, stdout=sp.PIPE).stdout
        bits = lambda n: [n >> b & 1 for b in range(14)]
        first = raw[90*16:90*16+14]
        # The blend begins with the picture before it, not with number 1000.
        self.assertEqual([v > 125 for v in first], [bool(b) for b in bits(479)])


if __name__ == '__main__':
    unittest.main()
