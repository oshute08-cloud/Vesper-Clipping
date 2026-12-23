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
            self.assertEqual(audio.meters(),'100 -2 -2')
            self.assertEqual(audio.meters(),'0 -2 -2')

    def test_disabled_routes_do_not_activate(self):
        from unittest.mock import patch
        with patch.dict('os.environ', {'VESPER_AUDIO':''}), patch.object(sp,'Popen') as popen:
            audio = sound.Audio()
            audio.start('irrelevant',0,0,0)
            popen.assert_not_called()
            self.assertEqual(audio.meters(),'-2 -2 -2')

    @unittest.skipUnless(os.name=='nt' and replay.FF.exists(), 'requires Windows FFmpeg')
    def test_isolated_mux(self):
        frames = 149
        raw = sp.check_output([replay.FF,'-v','error','-f','lavfi','-i',
            'color=black:size=1920x1080:rate=120','-frames:v',str(frames),
            '-c:v','libx264','-preset','ultrafast','-bf','0','-g','120','-f','h264','pipe:1'],
            timeout=15,creationflags=replay.HIDDEN)
        tracks={}
        for name,freq in zip(sound.ROUTES,[440,880,1320]):
            data = bytearray()
            for i in range(400*frames):
                sample = int(4000*math.sin(2*math.pi*i*freq/48000))
                data += struct.pack('<hh',sample,sample)
            tracks[name]=data
        with tempfile.TemporaryDirectory() as tmp:
            path=Path(tmp)/'clip.mp4'
            result=replay.mux(io.BytesIO(raw),len(raw),path,frames,tracks=tracks)
            self.assertEqual(result['tracks'],['Mix','Game','Mic','Discord'])
            self.assertEqual(result['grid_errors'],0)
            for index in range(4):
                data=sp.check_output([replay.FF,'-v','error','-i',path,'-map',f'0:a:{index}',
                    '-ac','1','-f','s16le','pipe:1'],timeout=10,creationflags=replay.HIDDEN)
                samples=memoryview(data).cast('h')[4800:9600]
                for j,hz in enumerate((440,880,1320),1):
                    level=abs(sum(s*math.sin(2*math.pi*i*hz/48000) for i,s in enumerate(samples)))/2400
                    self.assertEqual(level>1000,index in (0,j),(index,hz,level))
                    if index == 0 and j == 1:
                        game = level
                    if index == 0 and j == 3:
                        self.assertAlmostEqual(level/game, .5, delta=.06)
                    if index == j == 3:
                        self.assertGreater(level, 3300)
