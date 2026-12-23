"""P21/P22 codec-only comparison. Never opens an external video or capture device."""
import datetime
import hashlib
import json
import math
from pathlib import Path
from statistics import fmean
import subprocess as sp

from measure import packet_grid
from timing import percentile

ROOT = Path(__file__).resolve().parents[1]
FF = ROOT / '.tools' / 'ffmpeg.exe'
N = 720
RAW = ['-f', 'rawvideo', '-pix_fmt', 'yuv420p', '-video_size', '1920x1080',
       '-framerate', '120', '-i', 'reference.yuv']


def gops(probe):
    grid = packet_grid(probe, N//120)
    stream = grid['stream']
    if (grid['grid_errors'] or not grid['expected_packet_count']
            or (stream['width'], stream['height'], stream['codec_name'], stream['has_b_frames'])
            != (1920, 1080, 'h264', 0)):
        raise ValueError('Incorrect stream format or packet timeline')
    packets = probe['packets']
    keys = [i for i, p in enumerate(packets) if 'K' in p['flags']]
    if keys != list(range(0, N, 120)):
        raise ValueError('Unexpected GOP structure')
    sizes = [int(p['size']) for p in packets]
    if min(sizes) <= 0:
        raise ValueError('Empty packet')
    groups = [sum(sizes[k:k+120]) for k in keys]
    return dict(gop_bytes=groups, peak_gop_bytes=max(groups), key_bytes=[sizes[k] for k in keys],
                video_mbps=sum(groups)*8/6e6)


def metrics(lines, names):
    result = []
    for index, line in enumerate(lines, 1):
        fields = dict(word.split(':', 1) for word in line.split() if ':' in word)
        if int(fields['n']) != index:
            raise ValueError('Metric frame mismatch')
        values = [float(fields[key]) for key in names]
        if not all(map(math.isfinite, values)):
            raise ValueError('Non-finite score')
        result.append(values)
    if len(result) != N:
        raise ValueError('Incomplete decode')
    return result


def run():
    folder = ROOT / 'runs' / datetime.datetime.now().strftime('Motion-%Y%m%d-%H%M%S-%f')
    folder.mkdir()
    print(folder, flush=True)
    def ff(*args):
        cmd = [FF, '-nostdin', '-n', '-hide_banner', '-v', 'error', '-xerror', *args]
        with (folder/'commands.txt').open('a') as out:
            print(sp.list2cmdline(cmd), file=out)
        sp.run(cmd, cwd=folder, check=True, timeout=150)

    # A moving dark grid, test pattern, brief flashes, fine noise and fixed HUD.
    # Decode once to a single master so every preset sees identical samples.
    scene = ("testsrc2=size=2560x1440:rate=120:duration=6,"
             "drawgrid=w=27:h=31:t=1:c=black@0.6,"
             "crop=1920:1080:x='320+318*sin(8*t)':y='180+178*cos(4*t)',"
             "eq=brightness=-0.14,noise=alls=5:allf=t:all_seed=71,"
             "drawbox=c=white@0.7:t=fill:enable='between(n,298,301)',"
             "drawbox=x=944:y=539:w=32:h=2:c=white:t=fill,"
             "drawbox=x=959:y=524:w=2:h=32:c=white:t=fill,"
             "drawbox=x=1536:y=60:w=320:h=62:c=black@0.85:t=fill,"
             "drawtext=fontfile='C\\:/Windows/Fonts/segoeui.ttf':text='VESPER  /  120 FPS':"
             "x=1550:y=75:fontsize=23:fontcolor=white,format=yuv420p")
    ff('-f', 'lavfi', '-i', scene, '-frames:v', str(N), '-f', 'rawvideo', 'reference.yuv')
    ref = folder/'reference.yuv'
    if ref.stat().st_size != N * 1920 * 1080 * 3 // 2:
        raise ValueError('Reference frame count mismatch')
    with ref.open('rb') as f:
        checksum = hashlib.file_digest(f, 'sha256').hexdigest()
    report = dict(reference_sha256=checksum, frames=N, trials={})
    for preset, vbv in [('p3', 0), ('p1', 0), ('p5', 0), ('p3', 250), ('p3', 1000)]:
        tag = f'{preset}-{vbv or "default"}'
        clip = tag+'.mp4'
        ff(*RAW, '-an', '-c:v', 'h264_nvenc', '-preset', preset, '-tune', 'll',
           '-profile:v', 'high', '-level:v', '5.1', '-multipass', 'disabled', '-g', '120',
           '-bf', '0', '-rc-lookahead', '0', '-rc', 'cbr', '-b:v', '40M', '-maxrate', '40M',
           '-spatial-aq', '0', '-temporal-aq', '0', '-no-scenecut', '1',
           *(['-bufsize', str(40_000*vbv)] if vbv else []), '-fps_mode', 'passthrough', clip)
        packets = sp.check_output([FF.with_name('ffprobe.exe'), '-v', 'error', '-select_streams', 'v:0',
            '-show_entries', 'stream=time_base,width,height,codec_name,has_b_frames:packet=pts,dts,duration,size,flags',
            '-of', 'json', clip], cwd=folder, timeout=20)
        (folder/(tag+'.json')).write_bytes(packets)
        data = gops(json.loads(packets))
        graph = ('[0:v]split=4[a][b][c][d];[1:v]split=4[e][f][g][h];'
                 f'[a][e]ssim=stats_file={tag}.ssim:shortest=1[s];'
                 f'[b][f]psnr=stats_file={tag}.psnr:shortest=1[p];'
                 '[c]crop=96:96:912:492[cr];[g]crop=96:96:912:492[gr];'
                 f'[cr][gr]ssim=stats_file={tag}.aim:shortest=1[r];'
                 '[d]crop=320:62:1536:60[dr];[h]crop=320:62:1536:60[hr];'
                 f'[dr][hr]ssim=stats_file={tag}.hud:shortest=1[t]')
        ff('-i', clip, *RAW, '-filter_complex', graph, '-map', '[s]', '-map', '[p]',
           '-map', '[r]', '-map', '[t]', '-f', 'null', '-')
        def scores(ext, keys=('All',)):
            return metrics((folder/(tag+'.'+ext)).read_text().splitlines(), keys)
        ssim = [row[0] for row in scores('ssim')]
        worst = ssim.index(min(ssim))
        data.update(ssim=fmean(ssim), lowest_ssim=min(ssim), worst_frame=worst,
                    key_ssim=fmean(ssim[::120]), reticle_p01=percentile([x[0] for x in scores('aim')],1),
                    hud_p01=percentile([x[0] for x in scores('hud')],1),
                    mse_yuv=[fmean(ch) for ch in zip(*scores('psnr', ('mse_y','mse_u','mse_v')))])
        # Retain the matching reference and decoded HUD at the weakest whole frame.
        graph = (f"[0:v]select='eq(n,{worst})',crop=384:128:1504:32[a];"
                 f"[1:v]select='eq(n,{worst})',crop=384:128:1504:32[b];[a][b]vstack[out]")
        ff(*RAW, '-i', clip, '-filter_complex', graph, '-map', '[out]', '-frames:v', '1', tag+'.png')
        report['trials'][tag] = data
        (folder/'summary.json').write_text(json.dumps(report, indent=2, allow_nan=False))
        print(tag, data, flush=True)


if __name__ == '__main__':
    run()
