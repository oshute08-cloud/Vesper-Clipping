"""Check Studio's live levels and fades against an export and the real speakers.

The first part renders playback's sound without a device and compares it with
an export of the same edit. The second plays very quiet tones and clicks in a
test player and records only that process.

py -3.12 -B lab/listen_probe.py <vesper-ui-test-exe> [render|speakers]
"""
from array import array
import ctypes as ct
import json
import math
import os
from pathlib import Path
import statistics
import subprocess as sp
import sys
import tempfile
import threading
import time

from replay import BIN, FF, HIDDEN
from sound import RATE, Audio
from test_export import export
from test_jobs import job

FPS, SECONDS = 120, 14
FRAMES = FPS*SECONDS
NAMES = ['Game', 'Mic', 'Discord']
CLICKS = [round((.37+.61*k+.07*(k*k % 5))*RATE) for k in range(21)]
QUIET = 40/32768


def make(path, folder, tone):
    """Tones on Game and Discord, clicks on Mic, Discord at 40% in the Mix."""
    wave = lambda hz: array('f', (tone*math.sin(math.tau*hz*i/RATE) for i in range(SECONDS*RATE)))
    raw = {'Game': wave(440), 'Mic': array('f', bytes(SECONDS*RATE*4)), 'Discord': wave(700)}
    for at in CLICKS:
        for i in range(24):
            raw['Mic'][at+i] = 12*tone*(1-i/24)
    raw['Mix'] = array('f', (g+m+.4*d for g, m, d in zip(*(raw[n] for n in NAMES))))
    args = [FF, '-v', 'error', '-y', '-f', 'lavfi', '-i', f'testsrc2=s=1920x1080:r={FPS}:d={SECONDS}']
    maps = ['-map', '0:v']
    for i, name in enumerate(['Mix', *NAMES]):
        (folder/name).write_bytes(raw[name].tobytes())
        args += ['-f', 'f32le', '-ar', str(RATE), '-ac', '1', '-i', folder/name]
        maps += ['-map', f'{i+1}:a', f'-metadata:s:a:{i}', f'handler_name={name}',
                 f'-filter:a:{i}', 'anull' if name == 'Mic' else 'pan=stereo|c0=c0|c1=c0']
    sp.run([*args, *maps, '-pix_fmt', 'yuv420p', '-c:v', 'h264_nvenc', '-bf', '0', '-g', str(FPS),
            '-profile:v', 'high', '-video_track_timescale', str(FPS*1000), '-c:a', 'aac', '-b:a', '192k',
            '-f', 'mp4', path], check=True, creationflags=HIDDEN)


def magnitude(samples, hz):
    step = math.tau*hz/RATE
    return 2*abs(sum(s*complex(math.cos(step*i), math.sin(step*i)) for i, s in enumerate(samples)))/len(samples)


def compare(binary, source, folder, spans=((100, 500), (500, 700), (900, 1500))):
    """Playback and export must agree in level, fade shape and timing."""
    spans = [list(s) for s in spans]
    cuts = []
    for a, b in spans:
        if cuts and cuts[-1][1] == a:
            cuts[-1][1] = b
        else:
            cuts.append([a, b])
    louds = [[100]*4, [30, 100, 160, 100], [100, 60, 80, 100]]
    fades = [[[120, 0], [0, 0], [0, 240]], [[0, 0]]*3, [[0, 300], [0, 0], [240, 240]]]
    sounds = [dict(name='Game', muted=False, level=70), dict(name='Mic', muted=False, level=100),
              dict(name='Discord', muted=False, level=150)]
    out = export(dict(title='', source=str(source), folder=str(folder), bytes=source.stat().st_size, fps=FPS,
                      frames=FRAMES, spans=cuts, copy=False, sounds=sounds,
                      parts=[dict(span=s, fades=f, shot=dict(loud=v)) for s, f, v in zip(spans, fades, louds)]))
    valid = True
    weights = json.loads(job('weights', source, *NAMES)[1][-1])
    for heard, label in enumerate(['Mix', *NAMES]):
        order, result = folder/'order.json', folder/'heard.f32'
        order.write_text(json.dumps(dict(source=str(source), heard=heard, weights=weights,
                                         edit=dict(spans=spans, sounds=sounds, fades=fades, copy=False,
                                                   shots=[dict(loud=v) for v in louds]))))
        env = dict(os.environ, VESPER_LISTEN_ORDER=str(order), VESPER_LISTEN_OUT=str(result))
        sp.run([binary, 'render_like_the_export', '--ignored'], env=env, check=True, stdout=sp.DEVNULL,
               creationflags=HIDDEN)
        live, made = array('f'), array('f')
        live.frombytes(result.read_bytes())
        made.frombytes(sp.run([FF, '-v', 'error', '-i', out, '-map', f'0:a:{heard}', '-af',
                               'pan=stereo|c0=c0|c1=c0' if label == 'Mic' else 'anull', '-f', 'f32le', 'pipe:1'],
                              check=True, stdout=sp.PIPE, creationflags=HIDDEN).stdout)
        n = min(len(live), len(made))
        difference = math.sqrt(sum((a-b)**2 for a, b in zip(live, made))/n)
        loudness = math.sqrt(sum(v*v for v in made)/n)
        print(f'{label:8} export {20*math.log10(loudness):6.1f} dB, difference '
              f'{20*math.log10(difference/loudness):6.1f} dB below it, length {len(live)//2-1200*400:+}', flush=True)
        valid &= difference < loudness*.08 and len(live)//2 == 1200*400
    return valid


def paced(binary, source, folder):
    """Pieces at their own speed under a song. Stretched sound differs sample by
    sample, so compare tones and clicks in short windows."""
    tape, song = folder/'song.samples', folder/'song.wav'
    sp.run([FF, '-v', 'error', '-y', '-f', 'lavfi', '-i', 'sine=1000:r=48000:d=12', '-af', 'volume=1.6',
            '-ac', '2', song], check=True, creationflags=HIDDEN)
    sp.run([FF, '-v', 'error', '-y', '-i', song, '-f', 's16le', tape], check=True, creationflags=HIDDEN)
    spans, speeds = [[0, 240], [240, 480], [480, 1440]], [100, 50, 200]
    sounds = [dict(name=n, muted=False, level=100) for n in NAMES]
    base = {'file': str(song), 'from': .5, 'at': 1., 'level': 100, 'clip': 50, 'fade': 1.}
    look = dict(songs=[base, base | {'at': 4., 'from': 2.25, 'long': 2., 'level': 60, 'clip': 80}])
    made_by = export(dict(title='', source=str(source), folder=str(folder), bytes=source.stat().st_size, fps=FPS,
                          frames=FRAMES, spans=[[0, 1440]], copy=False, sounds=sounds, look=look,
                          parts=[dict(span=s, fades=[[0, 0]]*3, shot=dict(speed=v)) for s, v in zip(spans, speeds)]))
    order, result = folder/'order.json', folder/'heard.f32'
    order.write_text(json.dumps(dict(source=str(source), heard=0, weights=[1, 1, .4], tapes=[str(tape)]*2, edit=dict(
        spans=spans, sounds=sounds, fades=[[[0, 0]]*3]*3, shots=[dict(speed=v) for v in speeds], copy=False,
        share=True, look=look))))
    env = dict(os.environ, VESPER_LISTEN_ORDER=str(order), VESPER_LISTEN_OUT=str(result))
    sp.run([binary, 'render_like_the_export', '--ignored'], env=env, check=True, stdout=sp.DEVNULL, creationflags=HIDDEN)
    live, made = array('f'), array('f')
    live.frombytes(result.read_bytes())
    made.frombytes(sp.run([FF, '-v', 'error', '-i', made_by, '-ac', '2', '-f', 'f32le', 'pipe:1'], check=True,
                          stdout=sp.PIPE, creationflags=HIDDEN).stdout)
    live, made = live[::2], made[::2]
    worst = 0
    for at in range(2400, 10*RATE-9600, 9600):
        for hz in 440, 700, 1000:
            a, b = (magnitude(v[at:at+9600], hz) for v in (live, made))
            worst = max(worst, abs(a-b))
            if abs(a-b) > .015:
                print(f'         at {at/RATE:.2f} s, {hz} Hz: {a:.3f}, export {b:.3f}')
    print(f'Paced    length {len(live)-10*RATE:+}, export {len(made)-10*RATE:+}, largest tone difference {worst:.4f}', flush=True)
    return len(live) == 10*RATE and worst < .02


def listen(binary, source):
    env = dict(os.environ, VESPER_PLAYER_TEST=str(source))
    clocks, ends, errors = {}, {}, {}
    audio = Audio()
    with sp.Popen([binary, 'desktop_listening', '--ignored', '--nocapture'], env=env, creationflags=HIDDEN,
                  stdout=sp.PIPE, text=True) as player:
        guard = threading.Timer(90, player.kill)
        guard.start()
        times = (ct.c_uint64*4)()
        if not ct.windll.kernel32.GetProcessTimes(ct.c_void_p(int(player._handle)), *(
                ct.byref(times, n*8) for n in range(4))):
            raise ct.WinError()
        try:
            audio.start(BIN/'audio.exe', player.pid, times[0], player.pid)
            for line in player.stdout:
                now = time.perf_counter_ns()/1e9
                word, *rest = line.split()[-3:] if ' CLOCK ' in f' {line}' or ' SIGNAL ' in f' {line}' else ['']
                if word == 'CLOCK':
                    clocks.setdefault(rest[0], []).append((now, float(rest[1])))
                elif word == 'SIGNAL':
                    ends[rest[0]], errors[rest[0]] = now, float(rest[1])
                elif 'WEIGHTS' in line:
                    print(line.strip())
            player.wait(timeout=10)
            time.sleep(.2)
            track = audio.tracks[0]
            piece = lambda start, count: memoryview(track.cut(round(start*RATE), count)[0]).cast('h')[::2]
            tones = {label: {hz: round(magnitude(piece(ends[label]-.45, 14400), hz), 1) for hz in (440, 700)}
                     for label in ('own', 'mixed', 'half', 'muted', 'Discord', 'cut', 'twice')}
            late = {}
            for label in 'own', 'mixed', 'cut', 'twice':
                found = []
                points = clocks[label]
                for at in CLICKS:
                    at /= RATE
                    if label == 'cut' and not (2.1 < at < 2.9 or 8.3 < at < 13.5):
                        continue
                    # The second showing alone.
                    if label == 'twice' and not 1.15 < at < 2.35:
                        continue
                    close = [now-(position-at) for now, position in points if abs(position-at) < .15]
                    if len(close) < 12:
                        continue
                    # Lines arrive late at times but never early.
                    due = statistics.median(close)
                    heard = piece(due-.12, 11520)
                    peak = max(range(len(heard)), key=lambda i: abs(heard[i]))
                    if abs(heard[peak]) > 200:
                        found.append(1000*(peak/RATE-.12))
                late[label] = found
        finally:
            guard.cancel()
            player.kill()
            audio.close()
    for label, tone in tones.items():
        print(f'{label:8} 440 Hz {tone[440]:5.1f}, 700 Hz {tone[700]:5.1f}, smoothed clock error {errors[label]*1000:.1f} ms')
    for label, found in late.items():
        print(f'{label:8} clicks heard after the clock, ms:', *(f'{v:.1f}' for v in found))
    close = lambda label, game, chat: abs(tones[label][440]-game) < 3 and abs(tones[label][700]-chat) < 3
    timed = all(len(v) >= (1 if k == 'twice' else 3) for k, v in late.items())
    if timed:
        # Windows plays the encoder's lead-in, so its own sound is 1024 samples late.
        base = statistics.median(late['own'])-1024/48
        for label in 'mixed', 'cut', 'twice':
            print(f'{label} against the correct time: {statistics.median(late[label])-base:+.1f} ms')
            timed &= all(abs(v-base) < 30 for v in late[label])
    return (not player.returncode and timed and close('own', 40, 16) and close('mixed', 40, 16)
            and close('half', 20, 16) and close('muted', 0, 16) and close('Discord', 0, 40)
            and close('cut', 40, 16) and close('twice', 40, 16))


if __name__ == '__main__':
    os.environ['VESPER_AUDIO'] = 'Game'
    program = Path(sys.argv[1]).resolve()
    parts = sys.argv[2:] or ['render', 'speakers']
    with tempfile.TemporaryDirectory() as temp:
        temp = Path(temp)
        results = []
        if 'render' in parts:
            make(temp/'loud.mp4', temp, .2/12*4)
            results.append(compare(program, temp/'loud.mp4', temp))
            # Pieces in another order, two of them next to each other in the recording.
            results.append(compare(program, temp/'loud.mp4', temp, ((300, 700), (100, 300), (900, 1500))))
            results.append(paced(program, temp/'loud.mp4', temp))
        if 'speakers' in parts:
            make(temp/'quiet.mp4', temp, QUIET)
            results.append(listen(program, temp/'quiet.mp4'))
    if not results or not all(results):
        raise SystemExit('Live levels failed')
    print('PASSED')
