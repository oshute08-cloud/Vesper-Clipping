import unittest

from measure import packet_grid
from probe import capture_graph


class ProbeTests(unittest.TestCase):
    def test_window_only(self):
        for limit in (120, 240):
            for convert in (False, True):
                graph = capture_graph(731, limit, convert, False)
                self.assertIn('hwnd=731:', graph)
                self.assertNotIn('monitor', graph)
                self.assertIn(f'max_framerate={limit}:dup_frames=0', graph)
                self.assertEqual('scale_d3d11' in graph, convert)
        with self.assertRaises(ValueError):
            capture_graph(0, 120, False, False)

    def test_grid_is_independent_of_frame_count(self):
        sample = {'streams': [{'time_base': '1/15360'}],
                  'packets': [dict(pts=i*128, dts=i*128, duration=128) for i in range(120)]}
        self.assertEqual(packet_grid(sample, 1)['grid_errors'], 0)
        sample['packets'][0]['pts'] = 1
        sample['packets'][9]['duration'] = 127
        sample['packets'][4]['dts'] = 10
        self.assertEqual(packet_grid(sample, 1)['grid_errors'], 3)
        self.assertFalse(packet_grid(sample, 2)['expected_packet_count'])
