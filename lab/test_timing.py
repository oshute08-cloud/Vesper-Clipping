import tempfile
import unittest
from pathlib import Path

from timing import analyse_wgc, deadline


class TimingTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.path = Path(temp.name) / 'wgc.csv'
        self.header = 'system_100ns,signal_qpc,acquired_qpc,released_qpc\n'
        self.meta = dict(frequency=3_000_000, start=3_000_000, end=9_000_000)

    def test_rational_deadlines(self):
        for n, d in [(120, 1), (120000, 1001)]:
            self.assertEqual(deadline(7, n, 10_000_000, n, d), 7 + d*10_000_000)
            self.assertEqual(deadline(7, 7200, 10_000_000, n, d), 7 + (7200*10_000_000*d)//n)

    def test_future_stamp_cannot_be_selected_early(self):
        # At the first 2.000 s deadline, a 2.005 s stamp has already arrived.
        self.path.write_text(self.header + '20050000,5999650,5999700,5999710\n')
        result = analyse_wgc(self.path, self.meta)
        self.assertEqual(result['stamps_ahead'], 1)
        self.assertAlmostEqual(result['max_lead_ms'], 5.1)
        self.assertEqual(result['simulated_120']['empty'], 1)
        self.assertEqual(result['simulated_120']['slots'], 120)
        self.assertEqual(result['simulated_120']['repeats'], 118)

    def test_240_to_120(self):
        self.path.write_text(self.header + ''.join(
            f'{i*10_000_000//240},{i*12500},{i*12500},{i*12500+20}\n'
            for i in range(240,720)))
        result = analyse_wgc(self.path, self.meta)
        self.assertEqual(result['simulated_120']['repeats'], 0)
        self.assertEqual(result['simulated_120']['empty'], 0)
        self.assertEqual(result['acquired_fps'], 240)

    def test_bad_units_and_backward_clock(self):
        for body in ['1000,5999650,5999700,5999710\n',
                     '20050000,5999650,5999700,5999710\n20040000,6019650,6019700,6019710\n']:
            self.path.write_text(self.header + body)
            with self.assertRaises(ValueError):
                analyse_wgc(self.path, self.meta)
