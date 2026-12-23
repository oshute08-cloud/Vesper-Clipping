import unittest

from motion_quality import N, gops, metrics


class QualityTests(unittest.TestCase):
    def test_peaks_are_measured_on_actual_packet_boundaries(self):
        packets = [dict(pts=i, dts=i, duration=1, flags='K' if i % 120 == 0 else '', size=1)
                   for i in range(N)]
        probe = dict(streams=[dict(time_base='1/120', width=1920, height=1080,
                                   has_b_frames=0, codec_name='h264')], packets=packets)
        packets[239]['size'] = 17
        self.assertEqual(gops(probe)['gop_bytes'], [120, 136, 120, 120, 120, 120])
        packets[5]['flags'] = 'K'
        with self.assertRaisesRegex(ValueError, 'GOP'):
            gops(probe)
        packets[5]['flags'] = ''
        packets[-1]['pts'] += 1
        with self.assertRaisesRegex(ValueError, 'timeline'):
            gops(probe)

    def test_metric_alignment_and_coverage(self):
        lines = [f'n:{i+1} Y:0.9 All:0.95 (13.01)' for i in range(N)]
        self.assertEqual(metrics(lines, ['Y', 'All'])[0], [0.9, 0.95])
        for bad in (lines[:-1], lines[1:], ['n:1 All:nan', *lines[1:]]):
            with self.assertRaises(ValueError):
                metrics(bad, ['All'])
