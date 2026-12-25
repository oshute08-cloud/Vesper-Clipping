import json
from pathlib import Path
import subprocess as sp
import sys
import tempfile
import unittest

import reel
from replay import FF, PROBE


def clip(path, color, loud, seconds=8, fps=120, size='1920x1080', sound=True):
    """A plain colour that is loud for one second, starting at `loud`."""
    args = [FF, '-v', 'error', '-y', '-f', 'lavfi', '-i', f'color={color}:s={size}:r={fps}:d={seconds}']
    if sound:
        args += ['-f', 'lavfi', '-i', f'sine=440:r=48000:d={seconds},volume=volume=\'if(between(t,{loud},{loud+1}),1,0.02)\':eval=frame',
                 '-c:a', 'aac']
    sp.run([*args, '-c:v', 'h264_nvenc', path], check=True)


class ReelTests(unittest.TestCase):
    def test_windows_stay_inside_the_clip(self):
        self.assertEqual(reel.window(0, 60, 6), (0, 6))
        self.assertEqual(reel.window(60, 60, 6), (54, 6))
        self.assertEqual(reel.window(3, 4, 6), (0, 4))
        start, each = reel.window(30, 60, 6)
        self.assertAlmostEqual(30-start, 3.9)

    def test_reel_takes_the_right_moments(self):
        with tempfile.TemporaryDirectory() as temp:
            folder = Path(temp)
            clip(folder/'a.mp4', 'red', 5)
            clip(folder/'b.mp4', 'lime', 1, fps=60)
            clip(folder/'c.mp4', 'blue', 0, size='1280x720', sound=False)
            before = {p.name: reel.stamp(p) for p in folder.iterdir()}
            wish = dict(each=3, clips=[dict(path=str(folder/'a.mp4')), dict(path=str(folder/'b.mp4'), at=1.5),
                                       dict(path=str(folder/'c.mp4'))])
            work = [sys.executable, '-B', str(Path(reel.__file__)), str(folder)]

            def go():
                child = sp.Popen(work, stdin=sp.PIPE, stdout=sp.PIPE, stderr=sp.PIPE)
                child.stdin.write(json.dumps(wish).encode()+b'\n')
                child.stdin.flush()
                out = child.stdout.read()
                code = child.wait()
                child.stdin.close()
                error = child.stderr.read().decode()
                child.stdout.close()
                child.stderr.close()
                return code, out, error
            code, out, error = go()
            self.assertEqual(code, 0, error)
            self.assertIn(b'Finding highlights 3 / 3', out)
            made = next(folder.glob('Reel-*.mp4'))
            # Three parts of 180 frames share two blends of 18.
            total = 180*3-36
            self.assertEqual(reel.streams(made, total)[:2], (60, ['Game']))
            raw = sp.check_output([FF, '-v', 'error', '-i', made, '-vf', 'scale=1:1', '-pix_fmt', 'rgb24', '-f', 'rawvideo', '-'])
            pixel = lambda i: max(range(3), key=lambda c: raw[i*3+c])
            self.assertEqual(len(raw), total*3)
            self.assertEqual([pixel(i) for i in (60, 150, 190, 300, 360, 460)], [0, 0, 1, 1, 2, 2])
            # The loud second of the first clip is in the reel.
            self.assertGreater(reel.loudest(made, total/60), .5)
            # The same wish never makes a second file, and nothing is left over.
            self.assertEqual(go()[0], 2)
            self.assertEqual(len(list(folder.iterdir())), 4)
            self.assertEqual(before, {n: reel.stamp(folder/n) for n in before})

    def test_loudest_part_is_found(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp)/'a.mp4'
            clip(path, 'red', 5)
            self.assertAlmostEqual(reel.loudest(path, 8), 5.5, delta=.3)


if __name__ == '__main__':
    unittest.main()
