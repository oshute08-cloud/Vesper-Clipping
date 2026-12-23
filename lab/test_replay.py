import io
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import subprocess as sp

import replay


class ReplayWriter(unittest.TestCase):
    def test_queue_and_publish_are_counted(self):
        native = dict(frequency=10000, hotkeys=[
            dict(status='accepted', slot=200, qpc=1000, ack_qpc=1005)])
        clip = dict(last=200, qpc=dict(writer=3100, muxed=4100, flushed=4200,
                                       validated=5000, published=5010))
        rows = [dict(slot='200', ready_qpc='1100')]
        replay.measure_saves(native, [clip], rows)
        self.assertEqual(clip['timing_ms'], dict(final_packet=10, queue=200, stream_copy=100,
                                                  flush=10, validation=80, publish=1,
                                                  dispatch_to_ready=401))
        with self.assertRaises(ValueError):
            replay.measure_saves(native, [clip], [])
        clip['qpc']['published'] = 4900
        with self.assertRaises(ValueError):
            replay.measure_saves(native, [clip], rows)

    def test_f8_receipts(self):
        native = dict(frequency=10000000, origin=100, hotkeys=[
            dict(id=1, qpc=99, ack_qpc=101, slot=-1, status='warming'),
            dict(id=2, qpc=83433, ack_qpc=83443, slot=1, status='accepted'),
            dict(id=3, qpc=83434, ack_qpc=83450, slot=2, status='busy')])
        replay.check_receipts(native, [dict(last=1)])
        self.assertEqual(native['hotkeys'][1]['admission_ms'], .001)
        with self.assertRaises(ValueError):
            replay.check_receipts(native, [])
        native['hotkeys'][1]['slot'] = 2
        with self.assertRaises(ValueError):
            replay.check_receipts(native, [dict(last=2)])

    def test_no_key_session(self):
        source = io.BytesIO(b'END 65536 65536\n{"origin":100,"frequency":10000000,"hotkeys":[]}')
        self.assertEqual(replay.receive(source, self.folder, None, 262144)['clips'], [])
        self.assertEqual(list(self.folder.iterdir()), [])

    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.folder = Path(work.name)
        self.path = self.folder / 'clip.mp4'

    def test_bad_header(self):
        for data in (b'', b'CLIP 0 121 8\n', b'CLIP 0 7319 20\n', b'CLIP 0 120 0\n'):
            with self.assertRaises(ValueError):
                replay.receive(io.BytesIO(data), self.folder, [7319 if b'7319' in data else 120], 262144)
        self.assertEqual(list(self.folder.iterdir()), [])

    def test_protect_existing(self):
        self.path.write_bytes(b'keep')
        with self.assertRaises(FileExistsError):
            replay.mux(io.BytesIO(), 10, self.path, 1)
        self.assertEqual(self.path.read_bytes(), b'keep')

    @unittest.skipUnless(replay.FF.exists(), 'requires local FFmpeg')
    def test_truncated_input(self):
        with self.assertRaises(EOFError):
            replay.mux(io.BytesIO(), 10, self.path, 1)
        self.assertEqual(list(self.folder.iterdir()), [])

    @unittest.skipUnless(replay.FF.exists(), 'requires local FFmpeg')
    def test_failed_validation_and_publish_race(self):
        sample = sp.check_output([replay.FF, '-v', 'error', '-f', 'lavfi', '-i',
                                  'color=size=1920x1080:rate=120', '-frames:v', '1',
                                  '-c:v', 'libx264', '-f', 'h264', '-'], timeout=10,
                                 creationflags=replay.HIDDEN)
        with self.assertRaises(ValueError):
            replay.mux(io.BytesIO(sample), len(sample), self.path, 2)
        self.assertEqual(list(self.folder.iterdir()), [])

        def collision(temp, frames, fps):
            self.path.write_bytes(b'other')
            return {}

        with patch.object(replay, 'validate', collision), self.assertRaises(FileExistsError):
            replay.mux(io.BytesIO(sample), len(sample), self.path, 1)
        self.assertEqual(self.path.read_bytes(), b'other')
        self.assertEqual(len(list(self.folder.glob('*.partial'))), 1)
