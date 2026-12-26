"""Sixteen known colours through the recording format, Studio's player and an export.

Tells how far each is from what it should be, in steps of CIEDE2000. Below 1
nobody sees it. About ten seconds, opens no window.

py -3.12 -B lab/colour_check.py <vesper-ui-test-exe>
"""
import json
import math
import os
from pathlib import Path
import re
import subprocess as sp
import sys
import tempfile

from replay import FF, HIDDEN
from test_export import export

COLOURS = [(0, 0, 0), (32, 32, 32), (64, 64, 64), (128, 128, 128), (192, 192, 192), (255, 255, 255), (200, 40, 40), (40, 170, 60),
           (40, 70, 200), (240, 200, 40), (190, 60, 160), (40, 170, 190), (194, 150, 130), (90, 60, 45), (90, 110, 60), (255, 130, 20)]


def seen(a, b):
    """CIEDE2000 of two sRGB colours."""
    def lab(c):
        r, g, b = ((v/12.92 if v <= .04045 else ((v+.055)/1.055)**2.4) for v in (x/255 for x in c))
        xyz = (.4124*r+.3576*g+.1805*b)/.95047, .2126*r+.7152*g+.0722*b, (.0193*r+.1192*g+.9505*b)/1.08883
        x, y, z = (t**(1/3) if t > .008856 else 7.787*t+16/116 for t in xyz)
        return 116*y-16, 500*(x-y), 200*(y-z)
    (l1, a1, b1), (l2, a2, b2) = lab(a), lab(b)
    mean = (math.hypot(a1, b1)+math.hypot(a2, b2))/2
    g = .5*(1-math.sqrt(mean**7/(mean**7+25**7)))
    a1, a2 = a1*(1+g), a2*(1+g)
    c1, c2 = math.hypot(a1, b1), math.hypot(a2, b2)
    h1, h2 = (math.degrees(math.atan2(y, x)) % 360 for x, y in ((a1, b1), (a2, b2)))
    turn = 0 if c1*c2 == 0 else (h2-h1+540) % 360-180
    dh = 2*math.sqrt(c1*c2)*math.sin(math.radians(turn/2))
    l, c = (l1+l2)/2, (c1+c2)/2
    h = (h1+h2)/2 if abs(h1-h2) <= 180 else (h1+h2+360)/2
    cos = lambda d: math.cos(math.radians(d))
    t = 1-.17*cos(h-30)+.24*cos(2*h)+.32*cos(3*h+6)-.2*cos(4*h-63)
    sl, sc, sh = 1+.015*(l-50)**2/math.sqrt(20+(l-50)**2), 1+.045*c, 1+.015*c*t
    rt = -2*math.sqrt(c**7/(c**7+25**7))*math.sin(math.radians(60*math.exp(-((h-275)/25)**2)))
    x, y, z = (l2-l1)/sl, (c2-c1)/sc, dh/sh
    return math.sqrt(max(0, x*x+y*y+z*z+rt*y*z))


def read(path):
    """The middle of each column, decoded by FFmpeg as BT.709."""
    raw = sp.run([FF, '-v', 'error', '-ss', '0.25', '-i', path, '-frames:v', '1', '-vf',
                  'scale=in_color_matrix=bt709:in_range=tv:out_range=pc:flags=accurate_rnd+full_chroma_int+full_chroma_inp,format=rgb24',
                  '-f', 'rawvideo', 'pipe:1'], check=True, stdout=sp.PIPE, creationflags=HIDDEN).stdout
    w = len(raw)//3//1080
    at = lambda i: 3*(540*w+w*(2*i+1)//32)
    return [tuple(raw[at(i):at(i)+3]) for i in range(16)]


def main():
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as temp:
        f = Path(temp)
        (f/'chart').write_bytes(bytes(v for c in COLOURS for v in c)*1)
        clip = f/'Vesper-1-1.mp4'
        sp.run([FF, '-v', 'error', '-f', 'rawvideo', '-pix_fmt', 'rgb24', '-s', '16x1', '-i', f/'chart', '-vf',
                'loop=119:1:0,setpts=N/120/TB,scale=1920:1080:flags=neighbor:out_color_matrix=bt709:out_range=tv,format=yuv420p', '-r', '120',
                '-frames:v', '120', '-c:v', 'h264_nvenc', '-profile:v', 'high', '-bf', '0', '-g', '120', '-b:v', '40M', '-colorspace', 'bt709',
                '-color_primaries', 'bt709', '-color_trc', 'bt709', '-color_range', 'tv', '-video_track_timescale', '120000', clip], check=True,
               creationflags=HIDDEN)
        text = sp.run([sys.argv[1], 'colours_of_the_preview', '--ignored', '--nocapture'], capture_output=True, text=True,
                      env=dict(os.environ, VESPER_PLAYER_TEST=str(clip))).stdout
        assert 'COLOURS' in text, text[-600:]
        bgr = json.loads(re.search(r'COLOURS (\[.*\])', text)[1])
        order = dict(title='', source=str(clip), folder=str(f), bytes=clip.stat().st_size, fps=120, frames=120, spans=[[0, 120]], copy=False,
                     sounds=[], parts=[])
        shared = export(order | dict(look={}))
        large = export(order | dict(look=dict(height=1440, rtx=False)))
        made = dict(recording=read(clip), preview=[c[::-1] for c in bgr], shared=read(shared))
        for name, colours in made.items():
            far = [seen(a, b) for a, b in zip(COLOURS, colours)]
            print(f'{name:10} mean {sum(far)/16:.2f}  most {max(far):.2f} at {COLOURS[far.index(max(far))]} {tuple(colours[far.index(max(far))])}')
            assert max(far) < 1.6, colours
        apart = [seen(a, b) for a, b in zip(made['preview'], made['shared'])]
        print(f'preview and export differ by {sum(apart)/16:.2f}, at most {max(apart):.2f}')
        assert max(apart) < 1.6
        assert large.is_file()
    print('PASSED')


if __name__ == '__main__':
    main()
