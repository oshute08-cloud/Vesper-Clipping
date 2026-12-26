"""Motion blur methods against real blur, on real clips. They are only read.

A clip of 120 pictures a second is cut in half: every second picture goes to
each method, which makes 30 a second. What it should look like is known,
because the pictures left out are the moments in between.

    python lab/blur_check.py [--slow] CLIP@SECONDS ...
"""
import math
import os
from pathlib import Path
import re
import subprocess as sp
import sys
import tempfile
import time

from replay import BIN, FF, HIDDEN

W, H, N = 1920, 1080, 64
RAW = f'-f rawvideo -pix_fmt nv12 -s {W}x{H}'.split()


def run(args, data=None):
    return sp.run(args, input=data, stdout=sp.PIPE, stderr=sp.PIPE, check=True, creationflags=HIDDEN)


# Light adds up, not the numbers in a video.
LINEAR = "format=gray16le,lut=y='pow(val/65535,2.2)*65535'"
CODED = "lut=y='pow(val/65535,1/2.2)*65535',format=gray"
GREY = f'-f rawvideo -pix_fmt gray -s {W}x{H}'.split()


def score(a, b, count):
    """SSIM and PSNR of the brightness of two raw files."""
    text = run([FF, '-hide_banner', *RAW, '-r', '30', '-i', a, *GREY, '-r', '30', '-i', b, '-frames:v', str(count), '-lavfi',
                '[0:v]format=gray,split[a][c];[1:v]split[b][d];[a][b]ssim;[c][d]psnr', '-f', 'null', '-']).stderr.decode()
    return float(re.search(r'SSIM Y:([\d.]+)', text)[1]), float(re.search(r'PSNR y:([\d.]+)', text)[1])


def main():
    names = {}
    slow = '--slow' in sys.argv
    clips = [a for a in sys.argv[1:] if a != '--slow']
    with tempfile.TemporaryDirectory() as temp:
        f = Path(temp)
        for clip in clips:
            path, at = clip.rsplit('@', 1)
            whole, half = f/'whole', f/'half'
            run([FF, '-v', 'error', '-y', '-ss', at, '-i', path, '-frames:v', str(N+8), '-pix_fmt', 'nv12', '-f', 'rawvideo', whole])
            run([FF, '-v', 'error', '-y', *RAW, '-r', '120', '-i', whole, '-vf', "select='not(mod(n,2))',setpts=N/60/TB", '-r', '60', '-f',
                 'rawvideo', half])
            ways = {
                'none': ('', "select='not(mod(n,2))',setpts=N/30/TB"),
                'average of pictures': ('', "tmix=frames=2,select='mod(n,2)',setpts=N/30/TB"),
                'average of their light': ('', f"{LINEAR},tmix=frames=2,{CODED},select='mod(n,2)',setpts=N/30/TB"),
                'FFmpeg minterpolate': ('', "minterpolate=fps=240:mi_mode=mci:mc_mode=aobmc:me_mode=bidir:vsbmc=1,tmix=frames=8,"
                                            "select='not(mod(n-7,8))',setpts=N/30/TB"),
            }
            if not slow:
                del ways['FFmpeg minterpolate']
            for name, (_, graph) in ways.items():
                start = time.monotonic()
                run([FF, '-v', 'error', '-y', *RAW, '-r', '60', '-i', half, '-vf', graph, '-r', '30', '-pix_fmt', 'nv12', '-f', 'rawvideo', f/'made'])
                judge(f, name, time.monotonic()-start, names)
            for name, shutter in ('Vesper', 2),:
                start = time.monotonic()
                made = run([BIN/'enhance.exe', 'in', f'{W},{H}', 'out', f'{W},{H}', 'step', '2', 'shutter', str(shutter), 'frames', str(N//4)],
                           half.read_bytes()).stdout
                took = time.monotonic()-start
                (f/'made').write_bytes(made)
                judge(f, name, took, names)
    print(f'{"":22} SSIM    PSNR   pictures a second')
    for name, rows in names.items():
        print(f'{name:22} {sum(r[0] for r in rows)/len(rows):.4f}  {sum(r[1] for r in rows)/len(rows):5.2f}  {sum(r[2] for r in rows)/len(rows):6.1f}')
    best = max(names, key=lambda n: sum(r[0] for r in names[n]))
    print('closest to real blur:', best)


def judge(f, name, took, names):
    """Methods place their window differently, so each gets its best one."""
    size, count = W*H*3//2, N//4-3
    # Without the first picture, whose shutter opened before the clip.
    (f/'part').write_bytes((f/'made').read_bytes()[size:size*(count+1)])
    best = (0, 0, 0)
    for shift in range(-2, 5):
        # What a shutter sees that is open for a thirtieth of a second, with
        # its middle `shift` moments after each picture.
        run([FF, '-v', 'error', '-y', *RAW, '-r', '120', '-i', f/'whole', '-vf', f"{LINEAR},tmix=frames=5:weights='1 2 2 2 1',{CODED},"
             f"select='gte(n,{6+shift})*not(mod(n-{6+shift},4))',setpts=N/30/TB", '-r', '30', '-frames:v', str(count), '-pix_fmt', 'gray', '-f',
             'rawvideo', f/'true'])
        best = max(best, (*score(f/'part', f/'true', count), shift))
    names.setdefault(name, []).append((*best[:2], N/4/took))
    print(f'    {name:22} {best[0]:.4f} {best[1]:.2f}, best {best[2]:+} moments', flush=True)


if __name__ == '__main__':
    main()
