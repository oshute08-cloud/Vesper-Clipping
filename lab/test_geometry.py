import unittest

from geometry import analyse_geometry


class GeometryTests(unittest.TestCase):
    def setUp(self):
        self.frame = bytearray([16]) * (1920 * 1080) + bytearray([128]) * (1920 * 540)
        # Independent 2560x1440 -> 1920x1080 expectation.
        for x, y, luma, u, v in [(0, 0, 63, 102, 240), (1872, 0, 173, 42, 26),
                                 (0, 1032, 32, 240, 118), (1872, 1032, 235, 128, 128)]:
            for row in range(48):
                start = (y + row) * 1920 + x
                self.frame[start:start+48] = bytes([luma]) * 48
                start = (1080 + (y + row) // 2) * 1920 + x
                self.frame[start:start+48] = bytes([u, v]) * 24
        for i in range(-18, 18):
            self.frame[540 * 1920 + 960 + i] = 235
            self.frame[(540 + i) * 1920 + 960] = 235

    def test_aligned_stretch(self):
        result = analyse_geometry(self.frame, 2560)
        self.assertTrue(result['within_tolerance'])
        self.assertEqual(result['reticle_offset_px'], [0, 0])
        self.assertEqual(result['red_chroma_bounds'], [48, 48])

    def test_padding_and_crop(self):
        self.assertFalse(analyse_geometry(self.frame, 1920)['within_tolerance'])
        self.frame[1919] = 16
        self.assertFalse(analyse_geometry(self.frame, 2560)['within_tolerance'])

    def test_chroma_shift(self):
        self.frame[1920 * (1080+6) + 41] = 128
        self.assertFalse(analyse_geometry(self.frame, 2560)['within_tolerance'])

    def test_missing_reticle_and_truncated_buffer(self):
        self.frame[540 * 1920 + 960] = 16
        with self.assertRaisesRegex(ValueError, 'reticle'):
            analyse_geometry(self.frame, 2560)
        with self.assertRaisesRegex(ValueError, 'dimensions'):
            analyse_geometry(self.frame[:-1], 2560)
