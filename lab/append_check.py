"""Puts a second clip behind a first one, alike and not alike. Sources are only read."""
import os
import json
from pathlib import Path
import subprocess as sp
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parent.parent
EXE = Path(os.environ.get('VESPER_BIN', ROOT/'target/release'))/'Vesper.exe'
FFMPEG, FFPROBE = ROOT/'.tools/ffmpeg.exe', ROOT/'.tools/ffprobe.exe'


def append(first, second, target):
    started = time.monotonic()
    job = sp.Popen([EXE, '--work', 'append'], stdin=sp.PIPE, stdout=sp.PIPE, text=True)
    job.stdin.write(json.dumps(dict(first=str(first), next=str(second), target=str(target)))+'\n')
    job.stdin.flush()
    out = job.stdout.read()
    code = job.wait(300)
    print(target.name, 'code', code, f'{time.monotonic()-started:.1f} s', out.strip().splitlines()[-1:])
    return code


def about(path):
    data = json.loads(sp.check_output([FFPROBE, '-v', 'error', '-count_packets', '-show_entries',
                                       'stream=codec_name,nb_read_packets,duration:stream_tags=handler_name',
                                       '-of', 'json', path]))
    return [(s['codec_name'], s['nb_read_packets'], s['duration'], s['tags']['handler_name']) for s in data['streams']]


def similar(a, at, b, start):
    """How alike two seconds of picture and sound are."""
    text = sp.run([FFMPEG, '-hide_banner', '-nostats', '-ss', str(at), '-t', '2', '-i', a, '-ss', str(start), '-t', '2',
                   '-i', b, '-lavfi', '[0:v]fps=30,scale=640:360,setsar=1,format=yuv420p[a];[1:v]fps=30,scale=640:360,'
                   'setsar=1,format=yuv420p[b];[a][b]ssim', '-an', '-f', 'null', '-'],
                  capture_output=True, text=True).stderr
    return float(text.split('All:')[1].split()[0])


def main():
    first, second = map(Path, sys.argv[1:3])
    out = Path(tempfile.mkdtemp(prefix='Append-', dir=ROOT/'runs'))
    length = float(about(first)[0][2])
    assert append(first, second, out/'alike.mp4') == 0
    print(about(out/'alike.mp4'))
    odd = out/"it's odd.mp4"
    sp.run([FFMPEG, '-v', 'error', '-ss', '3', '-t', '5.5', '-i', second, '-map', '0:v', '-map', '0:a:0', '-vf',
            'scale=1280:720,fps=30', '-c:v', 'libx264', '-preset', 'veryfast', odd], check=True)
    assert append(first, odd, out/'other.mp4') == 0
    print(about(out/'other.mp4'))
    for made, source, offset in ((out/'alike.mp4', second, 0), (out/'other.mp4', odd, 0)):
        scores = [similar(first, 5, made, 5), similar(source, 2, made, length+2+offset)]
        print(made.name, scores)
        assert min(scores) > .93, scores
    assert append(first, second, out/'alike.mp4') == 2
    assert append(first, ROOT/'README.md', out/'bad.mp4') not in (0, 2)
    assert sorted(p.name for p in out.iterdir()) == ['alike.mp4', "it's odd.mp4", 'other.mp4']
    print('PASSED', out)


if __name__ == '__main__':
    main()
