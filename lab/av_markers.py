"""Offline timestamp control. No hardware capture, playback, mic or loopback."""
import array
import datetime
import json
from pathlib import Path
import subprocess as sp

ROOT = Path(__file__).resolve().parents[1]
FF = ROOT / '.tools' / 'ffmpeg.exe'
RATE = 48000
FRAMES = (60, 360, 660)
OFFSETS = (0, 1200, -1200)


def detect(samples, threshold, gap):
    starts = []
    last = -gap
    for index, value in enumerate(samples):
        if abs(value) >= threshold:
            if index-last >= gap:
                starts.append(index)
            last = index
    if len(starts) != len(FRAMES):
        raise ValueError(f'Unexpected number of markers: {len(starts)}')
    return starts


def measure(flashes, tones, shift):
    if tuple(flashes) != FRAMES or len(tones) != len(FRAMES):
        raise ValueError('Incorrect marker timeline')
    delays = [t-f*(RATE//120) for t, f in zip(tones, flashes)]
    errors = [abs(d-shift) for d in delays]
    if max(errors) > RATE//1000:
        raise ValueError(f'Audio shift outside 1 ms control tolerance: {delays}')
    return dict(expected_ms=shift/48, measured_ms=[d/48 for d in delays],
                max_error_samples=max(errors), drift_ms=(delays[-1]-delays[0])/48)


def run():
    path = ROOT/'runs'/datetime.datetime.now().strftime('Markers-%Y%m%d-%H%M%S-%f')
    path.mkdir()
    clip = path/'markers.mp4'
    print(path)
    def ff(*args):
        return sp.check_output([FF, '-nostdin', '-n', '-v', 'error', '-xerror', *args], timeout=45)

    flash = '+'.join(f'eq(n,{f})' for f in FRAMES)
    sources = ['-f', 'lavfi', '-i', f"color=black:s=128x72:r=120:d=6,drawbox=c=white:t=fill:enable='{flash}'"]
    for shift in OFFSETS:
        marks = [f*(RATE//120)+shift for f in FRAMES]
        pulses = '+'.join(f'between(n,{m},{m+959})' for m in marks)
        sources.extend(['-f', 'lavfi', '-i', f"aevalsrc='0.75*sin(2*PI*1000*t)*({pulses})':s={RATE}:d=6"])
    ff(*sources, '-map', '0:v', '-map', '1:a', '-map', '2:a', '-map', '3:a',
       '-c:v', 'libx264', '-bf', '0', '-g', '120', '-c:a', 'aac', '-b:a', '128k', clip)
    streams = json.loads(sp.check_output([FF.with_name('ffprobe.exe'), '-v', 'error',
        '-show_entries', 'stream=codec_name,start_time,sample_rate,r_frame_rate,channels',
        '-of', 'json', clip], timeout=10))['streams']
    if ([s['codec_name'] for s in streams] != ['h264','aac','aac','aac']
            or streams[0]['r_frame_rate'] != '120/1'
            or any(float(s['start_time']) != 0 for s in streams)
            or any(int(s['sample_rate']) != RATE or s['channels'] != 1 for s in streams[1:])):
        raise ValueError('Unexpected marker stream profile')
    video = ff('-i', clip, '-map', '0:v', '-vf', 'scale=1:1,format=gray', '-fps_mode',
               'passthrough', '-f', 'rawvideo', '-')
    if len(video) != 720:
        raise ValueError('Missing video frames')
    flashes = detect(video, 128, 12)
    results = []
    for i, shift in enumerate(OFFSETS):
        pcm = array.array('h', ff('-i', clip, '-map', f'0:a:{i}', '-f', 's16le', '-'))
        results.append(measure(flashes, detect(pcm, 8192, RATE//10), shift))
    report = dict(flash_frames=flashes, audio=results, streams=streams)
    (path/'summary.json').write_text(json.dumps(report, indent=2))
    print(results)


if __name__ == '__main__':
    run()
