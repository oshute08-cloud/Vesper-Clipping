"""Vesper's own way from an ordinary picture to HDR, without RTX Video.

A scene that moves behind fixed letters. Each part has a known brightness, so
the result can be checked in nits."""
import array
import collections
from concurrent.futures import ThreadPoolExecutor
import math
import subprocess as sp
import threading
import time
import unittest

from replay import BIN, FF, HIDDEN

W, H, STEP, COUNT = 1920, 1080, 6, 70
LAMPS = [(900, 300), (1300, 700), (1700, 400)]


def scene():
    """Frames as NV12. The scene is drawn once and moves to the left."""
    lamps = '+'.join(f'185*clip((13-hypot(X-{x},Y-{y}))/2,0,1)+70*exp(-pow(hypot(X-{x},Y-{y})/26,2))' for x, y in LAMPS)
    # Texture at 60 to 90, a white wall at 1400 to 1900 below, and a soft sky.
    base = '75+15*sin(X/9)*sin(Y/7)'
    lum = (f"if(between(Y,900,1060)*between(X,1300,2000),255,if(between(Y,20,180)*between(X,1000,2000),"
           f"200+55*(X-1000)/1000,if(between(Y,560,620)*between(X,1000,1400),128,min(255,{base}+{lamps}))))")
    draw = (f"color=black:s=2400x{H}:r=60,format=gray,geq=lum='{lum}',format=yuv420p,loop={COUNT-1}:1:0,"
            f"crop={W}:{H}:{STEP}*n:0,"
            "drawbox=100:480:420:70:black@0.6:fill,drawtext=fontfile='C\\:/Windows/Fonts/arialbd.ttf':text='SCORE 2-41':"
            "fontsize=48:fontcolor=white:x=120:y=492")
    return sp.run([FF, '-v', 'error', '-f', 'lavfi', '-i', draw, '-frames:v', str(COUNT), '-vf',
                   'scale=out_range=tv:out_color_matrix=bt709,format=nv12', '-f', 'rawvideo', 'pipe:1'], check=True, stdout=sp.PIPE,
                  creationflags=HIDDEN).stdout


def tall(raw, *more, mode='plain'):
    return sp.run([BIN/'enhance.exe', 'hdr', mode, 'in', f'{W},{H}', *map(str, more)], input=raw, check=True, stdout=sp.PIPE,
                  stderr=sp.DEVNULL, creationflags=HIDDEN).stdout


def light(code):
    """The nits of a grey HLG value of ten bits on a screen of 1000 nits."""
    v = max(0, (code-64)/876)
    e = v*v/3 if v <= .5 else (math.exp((v-.55991073)/.17883277)+.28466892)/12
    return 1000*e**1.2


class Tall(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.raw = scene()
        cls.out = tall(cls.raw)

    def row(self, out, frame, x, y, count):
        at = frame*W*H*3+(y*W+x)*2
        return [light(v >> 6) for v in array.array('H', out[at:at+2*count])]

    def lamps(self, out, frame):
        return [max(self.row(out, frame, x-STEP*frame-4, y, 9)) for x, y in LAMPS]

    def letters(self, out, frame):
        return max(max(self.row(out, frame, 120, y, 300)) for y in range(496, 536, 3))

    def test_every_frame_comes_back(self):
        self.assertEqual(len(self.out), COUNT*W*H*3)

    def test_lamps_shine_and_do_not_flicker(self):
        for frame in range(3, COUNT, 6):
            self.assertGreater(min(self.lamps(self.out, frame)), 650, frame)
        for k in range(3):
            seen = [self.lamps(self.out, f)[k] for f in range(10, COUNT)]
            self.assertLess(max(abs(a-b)/a for a, b in zip(seen, seen[1:])), .06)

    def test_letters_do_not_glow(self):
        for frame in range(30, COUNT, 5):
            self.assertLess(self.letters(self.out, frame), 270, frame)
        seen = [self.letters(self.out, f) for f in range(40, COUNT)]
        self.assertLess(max(abs(a-b)/a for a, b in zip(seen, seen[1:])), .03)

    def test_a_white_wall_only_gets_a_little_brighter(self):
        for frame in (20, 60):
            wall = self.row(self.out, frame, 1600-STEP*frame, 980, 40)
            self.assertTrue(203 < min(wall) and max(wall) < 480, (min(wall), max(wall)))

    def test_middle_and_dark_stay_as_they_were(self):
        for frame in (20, 60):
            grey = self.row(self.out, frame, 1150-STEP*frame, 590, 60)
            wanted = 203*(128/255)**2.2
            for v in grey:
                self.assertLess(abs(v-wanted)/wanted, .05)
        black = tall(bytes([16])*(W*H)+bytes([128])*(W*H//2))
        self.assertLess(max(self.row(black, 0, 0, 500, W)), .02)

    def test_a_soft_sky_has_no_steps(self):
        frame = 10
        sky = self.row(self.out, frame, 1100-STEP*frame, 100, 800)
        # What the eye sees over a few pixels, without the fine noise.
        soft = [sum(sky[i:i+16])/16 for i in range(0, len(sky)-16, 4)]
        steps = [abs(b-a)/a for a, b in zip(soft, soft[1:])]
        self.assertLess(max(steps), .0165)
        self.assertGreater(sum(1 for a, b in zip(soft, soft[1:]) if b > a), .88*len(steps))

    def test_colours_keep_their_hue(self):
        # Red, green, blue and orange at three strengths, as BT.709 video.
        for red, green, blue in ((230, 60, 50), (60, 220, 70), (70, 90, 240), (250, 160, 40)):
            y = .2126*red+.7152*green+.0722*blue
            flat = bytes([round(16+219*y/255)])*(W*H)+bytes([round(128+224*(blue-y)/1.8556/255),
                                                            round(128+224*(red-y)/1.5748/255)])*(W*H//4)
            out = tall(flat)
            at = (500*W+900)*2
            luma = array.array('H', out[at:at+2])[0] >> 6
            at = W*H*2+(250*W+900)*2
            cb, cr = (v >> 6 for v in array.array('H', out[at:at+4]))
            l, b, r = (luma-64)/876, (cb-512)/896*1.8814, (cr-512)/896*1.4746
            r, b = l+r, l+b
            g = (l-.2627*r-.0593*b)/.678
            e = [v*v/3 if v <= .5 else (math.exp((v-.55991073)/.17883277)+.28466892)/12 for v in (max(0, r), max(0, g), max(0, b))]
            # Back to BT.709, where only the strength may differ.
            back = (1.6605*e[0]-.5876*e[1]-.0728*e[2], -.1246*e[0]+1.1329*e[1]-.0083*e[2], -.0182*e[0]-.1006*e[1]+1.1187*e[2])
            top = max(back)
            for v, w in zip(back, (red, green, blue)):
                wanted = (w/max(red, green, blue))**2.2
                self.assertLess(abs(v/top-wanted), .03, ((red, green, blue), back))

    def test_strength_and_peak_do_what_they_say(self):
        short = self.raw[:30*W*H*3//2]
        off = tall(short, 'strength', 0)
        self.assertLess(max(self.lamps(off, 20)), 210)
        half = min(self.lamps(tall(short, 'strength', 50), 20))
        self.assertTrue(330 < half < 620, half)
        low = max(self.lamps(tall(short, 'peak', 600), 20))
        self.assertTrue(400 < low <= 600, low)


class Busy(unittest.TestCase):
    """NVIDIA's driver lifts the pictures of one program at a time, and tells
    every other one that it does so too."""
    grey = (bytes([210])*(W*H)+bytes([128])*(W*H//2))*4

    def start(self):
        return sp.Popen([BIN/'enhance.exe', 'hdr', 'rtx', 'in', f'{W},{H}'], stdin=sp.PIPE, stdout=sp.PIPE, stderr=sp.PIPE, creationflags=HIDDEN)

    def level(self, out):
        return light(array.array('H', out[-W*H*3:][:2])[0] >> 6)

    def test_several_at_once_look_the_same(self):
        alone = self.level(tall(self.grey, mode='rtx'))
        with ThreadPoolExecutor(4) as pool:
            for out in pool.map(lambda _: tall(self.grey, mode='rtx'), range(4)):
                self.assertAlmostEqual(self.level(out), alone, delta=2)

    def test_vespers_own_way_when_it_stays_taken(self):
        # A browser would keep it by showing one picture after the other.
        first, over = self.start(), threading.Event()

        def play():
            while not over.is_set():
                first.stdin.write(self.grey)
                first.stdin.flush()
                time.sleep(.03)
            first.stdin.close()
        threads = [threading.Thread(target=play), threading.Thread(target=lambda: collections.deque(iter(lambda: first.stdout.read(1 << 20), b''), 0))]
        if b'rtx' not in (threads[0].start(), first.stderr.readline())[1]:
            over.set()
            first.kill()
            self.skipTest('No RTX Video here')
        threads[1].start()
        try:
            out, said = self.start().communicate(self.grey, 60)
            self.assertIn(b'plain', said)
            self.assertAlmostEqual(self.level(out), self.level(tall(self.grey)), delta=2)
        finally:
            over.set()
            for t in threads:
                t.join()
            first.wait(20)
        # The one that had it first kept it to its end.
        self.assertEqual(first.returncode, 0, first.stderr.read())


if __name__ == '__main__':
    unittest.main()
