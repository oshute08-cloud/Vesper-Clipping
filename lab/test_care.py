import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest import mock
import zipfile

import care


class CareTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.dir = Path(temp.name)
        self.settings = self.dir/'settings'
        (self.settings/'studio').mkdir(parents=True)
        patch = mock.patch.object(care, 'SETTINGS', self.settings)
        patch.start()
        self.addCleanup(patch.stop)

    def test_reports_leave_people_out(self):
        text = '\n'.join((r'saved C:\Users\Somebody Else\Videos\My diary.mp4', '"D:\\\\Games\\\\a b\\\\x.exe"',
                          'rtmps://live.example.com/app/abc', 'me@example.com', r'\\server\share\thing',
                          'key live_1234567_AbCdEfGhIjKlMnOpQr', 'id {0.0.1.00000000}.{aaaa-bbbb}',
                          f"by {os.environ.get('USERNAME', 'nobody')} now", 'packets 876'))
        out = care.scrub(text)
        for word in ('Somebody', 'diary', 'Games', 'example', 'server', 'live_123', 'aaaa', os.environ.get('USERNAME', '?')):
            self.assertNotIn(word.lower(), out.lower())
        self.assertIn('packets 876', out)
        self.assertIn('<path>.mp4', out)

    def test_report_is_written_from_a_real_check(self):
        clips = self.dir/'clips'
        target = self.dir/'report.txt'
        care.report(clips, target)
        text = target.read_text(encoding='utf-8')
        self.assertIn('OK    Program files: complete', text)
        self.assertIn('H.264 encoder', text)
        self.assertNotIn(os.environ['USERNAME'].lower(), text.lower())
        self.assertEqual(list(clips.iterdir()), [])

    def test_backup_and_restore(self):
        (self.settings/'recording.json').write_text('{"fps":120}')
        (self.settings/'studio'/'a.json').write_text('[1]')
        (self.settings/'huge.bin').write_bytes(b'x')
        saved = care.backup(self.dir/'keep')
        (self.settings/'recording.json').write_text('{"fps":30}')
        care.restore(saved, self.dir/'keep')
        self.assertEqual(json.loads((self.settings/'recording.json').read_text()), {'fps': 120})
        # The settings that were replaced are safe too.
        before = next((self.dir/'keep').glob('Before restore*.zip'))
        with zipfile.ZipFile(before) as pack:
            self.assertEqual(json.loads(pack.read('recording.json')), {'fps': 30})
            self.assertEqual(sorted(pack.namelist()), ['recording.json', 'studio/a.json'])

    def test_unsafe_backups_change_nothing(self):
        (self.settings/'recording.json').write_text('{"fps":120}')
        for name, data in (('../evil.json', '1'), ('C:/evil.json', '1'), ('run.exe', '1'), ('recording.json', '{broken'),
                           ('studio/../../x.json', '1')):
            bad = self.dir/'bad.zip'
            with zipfile.ZipFile(bad, 'w') as pack:
                pack.writestr('glass.json', '"Light"')
                pack.writestr(name, data)
            with self.assertRaises(ValueError):
                care.restore(bad, self.dir/'keep')
            self.assertEqual([p.name for p in care.files()], ['recording.json'])


if __name__ == '__main__':
    unittest.main()
