import unittest
from av_markers import detect, measure, FRAMES


class MarkerTests(unittest.TestCase):
    def test_both_lead_and_lag(self):
        for shift in (-1200, 1200):
            positions = [400*f+shift for f in FRAMES]
            self.assertEqual(measure(FRAMES, positions, shift)['max_error_samples'], 0)
            with self.assertRaises(ValueError):
                measure(FRAMES, positions, -shift)

    def test_extra_marker_and_drift_are_rejected(self):
        with self.assertRaises(ValueError):
            detect([0, 9, 0, 0]*4, 8, 3)
        with self.assertRaises(ValueError):
            measure(FRAMES, [24000, 144000, 264100], 0)
