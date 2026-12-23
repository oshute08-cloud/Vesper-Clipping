import tempfile
from pathlib import Path
import unittest

from range_report import analyse, window


class RangeTests(unittest.TestCase):
    def test_single_chain_keeps_drops_and_flags_mode_switch(self):
        with tempfile.TemporaryDirectory() as d:
            path = Path(d)/'trace.csv'
            records = ['ProcessID,SwapChainAddress,TimeInSeconds,msBetweenPresents,PresentMode,Dropped']
            records.extend(f'9,0x1,{i/10},100,{int(i >= 1220)},{int(i == 100)}'
                           for i in range(2450))
            path.write_text('\n'.join(records))
            result = analyse(path, 9)
            self.assertFalse(result['stable_present_mode'])
            self.assertEqual(result['off_a']['intervals'], 1199)
            self.assertEqual(result['off_a']['dropped_flags']['1'], 1)
            self.assertEqual(result['off_b']['low1_fps'], 10)
            self.assertEqual(result['p99_change_ms'], 0)
            with self.assertRaises(ValueError):
                analyse(path, 8)
            with path.open('a') as f:
                f.write('\n9,0x2,245,100,1,0\n')
            with self.assertRaisesRegex(ValueError, 'one swap chain'):
                analyse(path, 9)
            self.assertEqual(analyse(path, 9, '0x1')['off_a'], result['off_a'])

    def test_incomplete_or_invalid_data_cannot_pass(self):
        for interval in (float('nan'), 0, -1, 10):
            with self.assertRaises(ValueError):
                window([(i/100, interval, 'flip', '0') for i in range(111)])
