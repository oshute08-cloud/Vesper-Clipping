"""Runs Vesper's own jobs as the window does, on made-up clips."""
from array import array
import json
import math
import os
from pathlib import Path
import subprocess as sp
import tempfile
import time
import unittest

from replay import BIN, FF, PROBE

VESPER = BIN/'Vesper.exe'


def job(name, *args, wish=None, env=None):
    """(exit code, printed lines) of one job."""
    child = sp.Popen([VESPER, '--work', name, *map(str, args)], stdin=sp.PIPE, stdout=sp.PIPE, stderr=sp.DEVNULL,
                     env=env)
    child.stdin.write(json.dumps(wish).encode()+b'\n')
    child.stdin.flush()
    out = child.stdout.read().decode()
    code = child.wait()
    child.stdin.close()
    child.stdout.close()
    return code, out.splitlines()


def clip(path, color, loud, seconds=8, fps=120, size='1920x1080', sound=True):
    """A plain colour that is loud for one second, starting at `loud`."""
    args = [FF, '-v', 'error', '-y', '-f', 'lavfi', '-i', f'color={color}:s={size}:r={fps}:d={seconds}']
    if sound:
        args += ['-f', 'lavfi', '-i', f'sine=440:r=48000:d={seconds},volume=volume=\'if(between(t,{loud},{loud+1}),1,0.02)\':eval=frame',
                 '-c:a', 'aac']
    sp.run([*args, '-c:v', 'h264_nvenc', path], check=True)


def recording(path, start, frames, fps=60, names=('Mix', 'Game', 'Mic')):
    """A Vesper recording that continues a tone and a brightness ramp at `start`."""
    begin, seconds = start/fps, frames/fps
    args = [FF, '-v', 'error', '-y', '-f', 'lavfi', '-i',
            f"color=black:s=1920x1080:r={fps}:d={seconds},geq=lum='16+mod(N+{start},200)':cb=128:cr=128"]
    maps = ['-map', '0:v']
    for i, name in enumerate(names):
        wide = 1 if name == 'Mic' else 2
        tone = f'0.2*sin(2*PI*{300+100*i}*(t+{begin}))'
        args += ['-f', 'lavfi', '-i', f"aevalsrc='{'|'.join([tone]*wide)}':s=48000:d={seconds}"]
        maps += ['-map', f'{i+1}:a', f'-metadata:s:a:{i}', f'handler_name={name}']
    sp.run([*args, *maps, '-c:v', 'h264_nvenc', '-bf', '0', '-g', str(fps), '-profile:v', 'high', '-c:a', 'aac',
            '-video_track_timescale', str(fps*1000), '-f', 'mp4', path], check=True)


def level(pcm, hz):
    """The size of one tone in mono samples."""
    a = sum(v*math.cos(2*math.pi*hz*i/48000) for i, v in enumerate(pcm))
    b = sum(v*math.sin(2*math.pi*hz*i/48000) for i, v in enumerate(pcm))
    return 2*math.hypot(a, b)/len(pcm)


class Jobs(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.dir = Path(temp.name)

    def files(self):
        return {p.name: (p.stat().st_size, p.stat().st_mtime_ns) for p in self.dir.iterdir()}

    def test_reel_takes_the_right_moments(self):
        clip(self.dir/'a.mp4', 'red', 5)
        clip(self.dir/'b.mp4', 'lime', 1, fps=60)
        clip(self.dir/'c.mp4', 'blue', 0, size='1280x720', sound=False)
        before = self.files()
        wish = dict(each=3, clips=[dict(path=str(self.dir/'a.mp4')), dict(path=str(self.dir/'b.mp4'), at=1.5),
                                   dict(path=str(self.dir/'c.mp4'))])
        code, out = job('reel', self.dir, wish=wish)
        self.assertEqual(code, 0, out)
        self.assertIn('Finding highlights 3 / 3', out)
        made = next(self.dir.glob('Reel-*.mp4'))
        # Blends once turned the picture into 4:4:4, which Windows cannot play.
        kind = sp.check_output([FF.with_name('ffprobe.exe'), '-v', 'error', '-select_streams', 'v', '-show_entries',
                                'stream=profile,pix_fmt', '-of', 'csv=p=0', made], text=True).strip()
        self.assertEqual(kind, 'High,yuv420p')
        # Three parts of 180 frames share two blends of 18.
        total = 180*3-36
        raw = sp.check_output([FF, '-v', 'error', '-i', made, '-vf', 'scale=1:1', '-pix_fmt', 'rgb24', '-f', 'rawvideo', '-'])
        pixel = lambda i: max(range(3), key=lambda c: raw[i*3+c])
        self.assertEqual(len(raw), total*3)
        self.assertEqual([pixel(i) for i in (60, 150, 190, 300, 360, 460)], [0, 0, 1, 1, 2, 2])
        # The loud second of the first clip is in the reel, after its lead.
        pcm = array('h', sp.check_output([FF, '-v', 'error', '-i', made, '-ac', '1', '-ar', '8000', '-f', 's16le', '-']))
        loud = lambda a, b: max(map(abs, pcm[int(a*8000):int(b*8000)]))
        self.assertGreater(loud(1.6, 2.2), 8*loud(.4, 1))
        # The same wish never makes a second file, and nothing is left over.
        self.assertEqual(job('reel', self.dir, wish=wish)[0], 2)
        after = self.files()
        self.assertEqual(len(after), 4)
        self.assertEqual(before, {n: after[n] for n in before})

    def test_parts_join_without_a_seam(self):
        names = ['Recording-77-0-179.mp4', 'Recording-77-180-359.mp4', 'Recording-77-360-489.mp4']
        for name, start, count in zip(names, (0, 180, 360), (180, 180, 130)):
            recording(self.dir/name, start, count)
        before = self.files()
        wish = [[n, before[n][0]] for n in names]
        self.assertEqual(job('join', self.dir, wish=[wish[0], wish[2]])[0], 5)
        self.assertEqual(job('join', self.dir, wish=[wish[0], [names[1], 5]])[0], 5)
        self.assertEqual(self.files(), before)
        code, out = job('join', self.dir, wish=wish)
        self.assertEqual(code, 0, out)
        made = self.dir/'Joined-77-0-489.mp4'
        raw = sp.check_output([FF, '-v', 'error', '-i', made, '-vf', 'scale=1:1,format=gray', '-f', 'rawvideo', '-'])
        self.assertEqual(len(raw), 490)
        self.assertLess(max(abs(raw[i]-raw[i-1]) for i in (180, 181, 360, 361)), 4)
        labels = sp.check_output([PROBE, '-v', 'error', '-select_streams', 'a', '-show_entries',
                                  'stream_tags=handler_name', '-of', 'csv=p=0', made], text=True).split()
        self.assertEqual(labels, ['Mix', 'Game', 'Mic'])
        for i in range(3):
            pcm = array('f', sp.check_output([FF, '-v', 'error', '-i', made, '-map', f'0:a:{i}', '-af', 'pan=mono|c0=c0', '-f', 'f32le', '-']))
            # One tone goes through every seam. A gap would lower it.
            for at in (3, 6):
                near = pcm[int((at-.1)*48000):int((at+.1)*48000)]
                self.assertAlmostEqual(level(near, 300+100*i), .2, delta=.01)
        self.assertEqual(job('join', self.dir, wish=wish)[0], 2)
        after = self.files()
        self.assertEqual(before, {n: after[n] for n in before})
        self.assertEqual(len(after), 4)

    def test_interrupted_saves_return(self):
        stem = 'Vesper-88-899'
        partial = self.dir/f'.{stem}-v1-900-60-3-{"ab"*16}.partial'
        recording(partial, 0, 900)
        damaged = self.dir/f'.{stem[:-1]}8-v1-899-60-3-{"cd"*16}.partial'
        damaged.write_bytes(partial.read_bytes()[:-9000])
        # A save that may still be running stays as it is.
        self.assertEqual(job('recover', self.dir), (0, ['0 2']))
        for path in (partial, damaged):
            os.utime(path, (time.time()-120,)*2)
        size = partial.stat().st_size
        self.assertEqual(job('recover', self.dir), (0, ['1 1']))
        self.assertEqual((self.dir/f'{stem}.mp4').stat().st_size, size)
        self.assertTrue(damaged.exists() and not partial.exists())

    def test_titles_read_a_rendered_hud(self):
        font = 'C\\:/Windows/Fonts/segoeuib.ttf'
        draw = ','.join(f"drawtext=fontfile='{font}':text='{text}':expansion=none:fontsize={size}:fontcolor=white:"
                        f"x={x}:y={y}:enable='between(t,{a},{b})'" for text, size, x, y, a, b in [
                            ('2F Piano Room', 20, 890, 828, 0, 9), ('+100', 24, 950, 480, 3, 5),
                            ('+100', 20, 1620, 540, 3, 7), ('Kill', 18, 1630, 566, 3, 7)])
        path = self.dir/'clip.mp4'
        sp.run([FF, '-v', 'error', '-f', 'lavfi', '-i', 'color=0x404850:s=1920x1080:r=60:d=9', '-vf', draw,
                '-pix_fmt', 'yuv420p', '-c:v', 'libx264', '-b:v', '8M', path], check=True, timeout=120)
        code, out = job('titles', wish=dict(path=str(path), game=''))
        found = json.loads(out[-1])
        self.assertEqual((code, found['title'], found['game']), (0, 'Kill in Piano Room', 'Rainbow Six Siege'))
        self.assertAlmostEqual(found['evidence'][0][0], 3, delta=.6)
        self.assertEqual(job('titles', wish=dict(path=str(self.dir/'gone.mp4')))[0], 4)

    def test_report_backup_and_restore(self):
        home, clips = self.dir/'home', self.dir/'clips'
        (home/'Vesper'/'studio').mkdir(parents=True)
        setting = home/'Vesper'/'recording.json'
        setting.write_text('{"fps":120}')
        env = dict(os.environ, LOCALAPPDATA=str(home))
        care = lambda task: job('care', task, clips, env=env)
        self.assertEqual(care('restore')[0], 2)
        code, out = care('report')
        self.assertEqual(code, 0, out)
        text = Path(out[-1]).read_text(encoding='utf-8')
        self.assertIn('OK    Program files: complete', text)
        self.assertIn('H.264 encoder: ready', text)
        self.assertIn('recording.json: {"fps":120}', text)
        self.assertNotIn(os.environ['USERNAME'].lower(), text.lower())
        self.assertEqual(care('backup')[0], 0)
        setting.write_text('{"fps":30}')
        self.assertEqual(care('restore')[0], 0)
        self.assertEqual(setting.read_text(), '{"fps":120}')
        kept = sorted(p.name.split(' 20')[0] for p in (clips/'Vesper backups').iterdir())
        self.assertEqual(kept, ['Before restore', 'Vesper diagnostics', 'Vesper settings'])


if __name__ == '__main__':
    unittest.main()
