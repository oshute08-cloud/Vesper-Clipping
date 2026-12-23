"""Compare four spatial phases using the probe's D3D11 transforms and an offline reference."""
from datetime import datetime
import json
from pathlib import Path
from statistics import fmean
import subprocess as sp

ROOT = Path(__file__).resolve().parents[1]
FF = ROOT / '.tools' / 'ffmpeg.exe'
CHART = ROOT / 'target' / 'release' / 'chart.exe'
W, H = 1920, 1080


def compare(sample, reference):
    if len(sample) != W*H*3//2 or len(reference) != len(sample):
        raise ValueError('Truncated NV12 chart')

    def errors(left, top, width, height):
        diff = [abs(sample[pos+x] - reference[pos+x])
                for pos in range(top*W+left, (top+height)*W+left, W)
                for x in range(width)]
        return dict(mae=fmean(diff), peak=max(diff))

    def center(step):
        indices = [k for k in range(-22, 22) if sample[540*W + 960 + k*step] >= 126]
        if not 34 <= len(indices) <= 38 or indices != list(range(indices[0], indices[-1]+1)):
            raise ValueError('Reticle missing or split')
        return (indices[0]+indices[-1]+1)/2

    offset = [center(1), center(W)]
    if max(map(abs, offset)) > 1:
        raise ValueError(f'Reticle offset {offset}')
    return dict(offset=offset, reticle=errors(936, 516, 48, 48),
                hud=errors(1440, 48, 432, 72), wire=errors(96, 144, 384, 216),
                chroma=errors(96, H+72, 384, 108))


def run():
    folder = ROOT/'runs'/datetime.now().strftime('Chart-%Y%m%d-%H%M%S-%f')
    folder.mkdir()
    print(folder, flush=True)
    trials = []
    for phase in range(4):
        path = folder/str(phase)
        path.mkdir()
        def ff(*args):
            sp.run([FF, '-nostdin', '-v', 'error', '-n', *args], cwd=path, check=True, timeout=20)

        scene = (f"testsrc2=size=2560x1440,format=bgra,drawgrid=x={phase}:y={phase}:w=13:h=17:t=1:c=black,"
                 "drawbox=x=1240:y=680:w=80:h=80:c=black:t=fill,"
                 "drawbox=x=1256:y=718:w=48:h=4:c=white:t=fill,"
                 "drawbox=x=1278:y=696:w=4:h=48:c=white:t=fill,"
                 "drawbox=x=1920:y=64:w=576:h=96:c=black:t=fill,"
                 f"drawtext=fontfile='C\\:/Windows/Fonts/segoeui.ttf':text='VESPER / 120 FPS':x={1944+phase}:y=90:"
                 "fontsize=32:fontcolor=white")
        ff('-f', 'lavfi', '-i', scene, '-frames:v', '1', '-pix_fmt', 'bgra', '-f', 'rawvideo', 'chart.bgra')
        for method in ('lanczos', 'bilinear'):
            ff('-f', 'rawvideo', '-pix_fmt', 'bgra', '-s', '2560x1440', '-i', 'chart.bgra',
               '-vf', f'scale=1920:1080:flags={method}+accurate_rnd:out_color_matrix=bt709:out_range=tv',
               '-pix_fmt', 'nv12', '-f', 'rawvideo', method+'.nv12')
        sp.run([CHART, path], check=True, timeout=20)
        ref = (path/'lanczos.nv12').read_bytes()
        samples = {m: (path/m/'geometry.nv12').read_bytes() for m in ('video', 'cs8', 'cs16')}
        if samples['cs8'] != samples['cs16']:
            raise ValueError('Compute group shapes produced different images')
        samples['bilinear'] = (path/'bilinear.nv12').read_bytes()
        trials.append({m: compare(data, ref) for m, data in samples.items()})
    (folder/'summary.json').write_text(json.dumps(trials, indent=2))
    for method in trials[0]:
        print(method, {crop: round(fmean(t[method][crop]['mae'] for t in trials), 3)
                       for crop in ('reticle', 'hud', 'wire', 'chroma')})


if __name__ == '__main__':
    run()
