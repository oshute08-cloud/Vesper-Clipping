import io
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import subprocess as sp

import replay


class ReplayWriter(unittest.TestCase):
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

        def collision(temp, frames):
            self.path.write_bytes(b'other')
            return {}

        with patch.object(replay, 'validate', collision), self.assertRaises(FileExistsError):
            replay.mux(io.BytesIO(sample), len(sample), self.path, 1)
        self.assertEqual(self.path.read_bytes(), b'other')
        self.assertEqual(len(list(self.folder.glob('*.partial'))), 1)
