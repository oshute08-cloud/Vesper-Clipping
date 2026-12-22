import tempfile
import unittest
from pathlib import Path

from measure import measure


class EvidenceTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.trace = self.root / 'trace.csv'
        self.trace.write_text(
            'slot,deadline_qpc,before_qpc,after_qpc,hresult,frequency,hz\n'
            '0,100,101,102,0,1200,120\n'
            '1,110,111,112,1,1200,120\n'
            '4,140,141,142,0,1200,120\n')
        self.ids = self.root / 'ids.bin'

    @staticmethod
    def stripe(slot):
        flags = slot | ((slot.bit_count() % 2) << 16) | ((slot % 120 == 0) << 17) | (1 << 18)
        return bytes(255 if flags & (1 << bit) else 0 for bit in range(20))

    def test_missing_and_corrupt(self):
        self.ids.write_bytes(b''.join(map(self.stripe, [0, 0, 4, 1])) + bytes(20))
        result = measure(self.root, 1, 120, 1)
        self.assertEqual(result['successful'], 2)
        self.assertEqual(result['failed'], 1)
        self.assertEqual(result['skipped'], 117)
        self.assertEqual(result['longest_miss'], 115)
        self.assertEqual(result['invalid'], 1)
        self.assertEqual(result['repeated_neighbors'], 1)
        self.assertEqual(result['absent'], 1)
        self.assertEqual(result['regressions'], 1)

    def test_reject_partial_and_bad_clock(self):
        self.ids.write_bytes(bytes(19))
        with self.assertRaises(ValueError):
            measure(self.root, 1, 120, 1)
        self.trace.write_text(self.trace.read_text().replace('110', '109'))
        with self.assertRaises(ValueError):
            measure(self.root, 1, 120, 0)
