import json
import tempfile
import unittest
from pathlib import Path

from window_report import check


class WindowReport(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.path = Path(work.name)
        native = dict(frequency=12000000, origin=12000000, converted=3,
                      repeated_frames=1, encoder=dict(packets=3))
        (self.path/'replay.json').write_text(json.dumps(dict(native=native)))
        (self.path/'wgc.csv').write_text(
            'system_100ns,acquired_qpc\n9999999,11999999\n10166666,12199999\n')
        (self.path/'selection.csv').write_text(
            'slot,deadline_qpc,selected_qpc,sample\n0,12000000,12000001,0\n'
            '1,12100000,12100001,-2\n2,12200000,12200001,1\n')
        (self.path/'encode.csv').write_text(
            'slot,sequence,generation,bytes,submit_qpc,ready_qpc\n'
            '0,0,0,10,12000002,12012000\n1,1,0,10,12100002,12112000\n'
            '2,2,0,10,12200002,12212000\n')

    def test_repeat_and_clock_rescale(self):
        report = check(self.path)
        self.assertEqual(report['fresh_hz'], 80)
        self.assertEqual(report['repeats'], 1)
        self.assertEqual(report['deadline_to_ready_p99_ms'], 1)
        self.assertGreater(report['all_age_p99_ms'], 8)

    def test_reject_future_sample(self):
        path = self.path/'wgc.csv'
        path.write_text(path.read_text().replace('12199999', '12200001'))
        with self.assertRaises(ValueError):
            check(self.path)

    def test_final_slot_must_be_newest(self):
        with (self.path/'wgc.csv').open('a') as f:
            f.write('10166666,12199999\n')
        path = self.path/'wgc.csv'
        path.write_text(path.read_text().replace('10166666,12199999','10160000,12199998',1))
        self.assertEqual(check(self.path)['buffered'], 1)
        report = self.path/'replay.json'
        report.write_text(json.dumps(dict(json.loads(report.read_text()), clips=[dict(last=2)])))
        with self.assertRaises(ValueError):
            check(self.path)
