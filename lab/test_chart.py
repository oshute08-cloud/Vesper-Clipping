import unittest

from chart import compare, W, H


class ChartTests(unittest.TestCase):
    def test_subpixel_center_and_chroma_are_measured_separately(self):
        chart = bytearray(W*H*3//2)
        origin = W*540+960
        for d in range(-18, 18):
            chart[origin+d] = chart[origin+d*W] = 235
        changed = chart.copy()
        changed[(H+72)*W+96] = 16
        data = compare(changed, chart)
        self.assertEqual(data['offset'], [0, 0])
        self.assertEqual(data['reticle']['peak'], 0)
        self.assertEqual(data['chroma']['peak'], 16)
        changed[origin] = 0
        with self.assertRaises(ValueError):
            compare(changed, chart)
        with self.assertRaises(ValueError):
            compare(chart[:-1], chart)
