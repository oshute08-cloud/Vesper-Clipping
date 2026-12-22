import tempfile
import unittest
from pathlib import Path

from calibration import analyse_clock


class CalibrationTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.trace = Path(temp.name) / 'clock.csv'
        self.audio = dict(position_hz=1_000_000, qpc_hz=12_000_000, buffer_frames=4800)
        self.video = dict(frequency=12_000_000, start=12_000_000, end=24_000_001)
        self.header = 'before_qpc,after_qpc,position,stamp_100ns,status,padding\n'
        self.rows = [f'{12000000+i*1200000},{12000120+i*1200000},{i*100005},'
                     f'{10000000+i*1000000},0,4000\n' for i in range(11)]

    def analyse(self):
        self.trace.write_text(self.header + ''.join(self.rows))
        return analyse_clock(self.trace, self.audio, self.video)

    def test_distinct_clock_rates_and_known_drift(self):
        self.rows[3] = self.rows[3].replace(',0,4000', ',1,0')
        result = self.analyse()
        self.assertEqual(result['samples'], 10)
        self.assertEqual(result['low_accuracy'], 1)
        self.assertEqual(result['empty_buffer'], 1)
        self.assertAlmostEqual(result['drift_ppm'], 50)
        self.assertAlmostEqual(result['end_offset_ms'], .05)
        self.assertAlmostEqual(result['return_minus_stamp_ms']['p50'], .01)

    def test_regression(self):
        self.rows[3] = self.rows[3].replace('300015', '5')
        with self.assertRaisesRegex(ValueError, 'regression'):
            self.analyse()

    def test_short_overlap(self):
        self.rows = self.rows[:6]
        with self.assertRaisesRegex(ValueError, 'coverage'):
            self.analyse()

    def test_wrong_timestamp_units(self):
        self.rows[0] = self.rows[0].replace('10000000', '1000000000')
        with self.assertRaisesRegex(ValueError, 'domain'):
            self.analyse()
