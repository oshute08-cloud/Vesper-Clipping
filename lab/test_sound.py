import io
import os
import math
from pathlib import Path
import struct
import subprocess as sp
import tempfile
import unittest

import replay
import sound


class AudioTests(unittest.TestCase):
    def test_shared_clock_gap_cut_and_wrap(self):
        t = sound.Track('Game')
        t.append(10_000_000, 0, 0, b'abcd'*480)
        t.append(10_200_000, 960, 1, b'efgh'*480)
        t.append(10_300_000, 1440, 4, b'xxxx'*480)
        pcm, missing = t.cut(48000+240, 1440)
        self.assertEqual(pcm, b'abcd'*240+bytes(480*4)+b'efgh'*480+bytes(240*4))
        self.assertEqual((missing,t.missing,t.discontinuities),(720,480,1))
        t.append(1_200_000_000, 1, 1, b'ijkl'*480)
        self.assertEqual(len(t.packets),1)

    def test_only_silence_and_dither_are_shared(self):
        from types import SimpleNamespace
        def packet(second, pcm, peak):
            return struct.pack('<QQIIQQq', 10000000*second, 0, len(pcm)//4, 0, peak, len(pcm)//4, 0)+pcm
        quiet, dither, loud = bytes(1920), b'\1\0\xff\xff'*480, b'\2\0\0\0'*480
        t = sound.Track('Game')
        opened = struct.pack('<QQIIQQq', 0, 0, 0, 0, 1, 0, 0)
        t.read(SimpleNamespace(stdout=io.BytesIO(b'PCM3'+opened+packet(1, quiet, 0)+packet(2, dither, 1)
                                                 +packet(3, loud, 2)+packet(4, bytes(1924), 0))))
        kept = [data for _, _, data in t.packets]
        self.assertIs(kept[0], kept[1])
        self.assertEqual(kept, [quiet, quiet, loud, bytes(1924)])
        self.assertEqual(t.cut(3*48000, 480), (loud, 0))

    def test_retention_extends_only_while_a_save_can_wait(self):
        from unittest.mock import patch
        audio = sound.Audio(15)
        track = sound.Track('Game', audio.steady, audio.longest)
        audio.tracks.append(track)
        def feed(first, last):
            for i in range(first*100, last*100):
                track.append(100000*i+10000000, 0, 0, b'abcd'*480)
        def held():
            return (track.end-track.packets[0][0])/48000
        feed(0, 60)
        self.assertAlmostEqual(held(), 19, delta=.1)
        with patch.object(sound, 'SAVE_DELAY', .3):
            audio.hold()
            feed(60, 120)
            self.assertAlmostEqual(held(), 55, delta=.1)
            audio.timer.join(5)
        feed(120, 121)
        self.assertAlmostEqual(held(), 19, delta=.1)
        # A complete history is available without a hold, including alignment.
        self.assertEqual(track.cut(track.end-16*48000, 16*48000)[1], 0)
        audio.hold()
        audio.close()
        audio.hold()
        self.assertFalse(audio.timer.is_alive() and not audio.timer.finished.is_set())

    def test_native_peak_and_legacy_reader(self):
        from types import SimpleNamespace
        pcm = struct.pack('<hh', -32768, 5)
        for version, extra in [(b'PCM1', b''), (b'PCM2', struct.pack('<Q',32768))]:
            t = sound.Track('Game')
            packet = struct.pack('<QQII', 10000000,0,1,0)+extra+pcm
            t.read(SimpleNamespace(stdout=io.BytesIO(version+packet)))
            self.assertEqual(t.peak,32768)
            self.assertEqual(t.cut(48000,1),(pcm,0))
            t.live = True
            audio = sound.Audio()
            audio.tracks.append(t)
            self.assertEqual(audio.meters(),'100 -2 -2 -2')
            self.assertEqual(audio.meters(),'0 -2 -2 -2')

    def test_disabled_routes_do_not_activate(self):
        from unittest.mock import patch
        with patch.dict('os.environ', {'VESPER_AUDIO':''}), patch.object(sp,'Popen') as popen:
            audio = sound.Audio()
            audio.start('irrelevant',0,0,0)
            popen.assert_not_called()
            self.assertEqual(audio.meters(),'-2 -2 -2 -2')

    @unittest.skipUnless(os.name=='nt' and replay.FF.exists(), 'requires Windows FFmpeg')
    def test_isolated_mux(self):
        frames = 149
        raw = sp.check_output([replay.FF,'-v','error','-f','lavfi','-i',
            'color=black:size=1920x1080:rate=120','-frames:v',str(frames),
            '-c:v','libx264','-preset','ultrafast','-bf','0','-g','120','-f','h264','pipe:1'],
            timeout=15,creationflags=replay.HIDDEN)
        tracks={}
        for name,freq in zip(sound.ROUTES,[440,880,1320,1760]):
            data = bytearray()
            for i in range(400*frames):
                sample = int(4000*math.sin(2*math.pi*i*freq/48000))
                data += struct.pack('<hh',sample,sample)
            tracks[name]=data
        with tempfile.TemporaryDirectory() as tmp:
            path=Path(tmp)/'clip.mp4'
            result=replay.mux(io.BytesIO(raw),len(raw),path,frames,tracks=tracks)
            self.assertEqual(result['tracks'],['Mix','Game','Mic','Discord','Media'])
            self.assertEqual(result['grid_errors'],0)
            for index in range(5):
                data=sp.check_output([replay.FF,'-v','error','-i',path,'-map',f'0:a:{index}',
                    '-ac','1','-f','s16le','pipe:1'],timeout=10,creationflags=replay.HIDDEN)
                samples=memoryview(data).cast('h')[4800:9600]
                for j,hz in enumerate((440,880,1320,1760),1):
                    level=abs(sum(s*math.sin(2*math.pi*i*hz/48000) for i,s in enumerate(samples)))/2400
                    self.assertEqual(level>1000,index in (0,j),(index,hz,level))
                    if index == 0 and j == 1:
                        game = level
                    if index == 0 and j >= 3:
                        self.assertAlmostEqual(level/game, .5, delta=.06)
                    if index == j >= 3:
                        self.assertGreater(level, 3300)
