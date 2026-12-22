import tempfile
import unittest
from pathlib import Path

from selection import analyse_selection


class SelectionTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.meta = dict(frequency=12000, start=12000, origin=24000, end=24400, slots=4, converted=2)
        self.wgc = self.root / 'wgc.csv'
        self.wgc.write_text('system_100ns,acquired_qpc\n'
                            '19990000,23980\n20000001,23990\n20100000,24199\n')
        self.trace = self.root / 'selection.csv'
        self.header = 'slot,deadline_qpc,selected_qpc,returned_qpc,sample\n'

    def test_missed_wake_and_empty_deadline(self):
        self.trace.write_text(self.header + '0,24000,24001,24004,0\n'
                              '2,24200,24200,24220,2\n3,24300,24300,24300,-1\n')
        result = analyse_selection(self.root, self.meta)
        self.assertEqual(result['late_wake'], 1)
        self.assertEqual(result['no_fresh_input'], 1)
        self.assertEqual(result['longest_miss'], 1)
        self.assertFalse(result['cadence_within_budget'])

    def test_older_candidate_and_late_submission(self):
        self.trace.write_text(self.header + '1,24100,24103,24112,0\n2,24200,24205,24302,2\n')
        result = analyse_selection(self.root, self.meta)
        self.assertEqual(result['stale_choices'], 1)
        self.assertEqual(result['late_return'], 1)
        self.assertEqual(result['longest_miss'], 4)

    def test_no_future_or_duplicate_input(self):
        for records in ['0,24000,24001,24004,1\n',
                        '0,24000,24001,24004,0\n1,24100,24104,24110,0\n']:
            self.trace.write_text(self.header + records)
            with self.assertRaisesRegex(ValueError, 'Future or reused'):
                analyse_selection(self.root, self.meta)

    def test_reject_wrong_blit_count(self):
        self.trace.write_text(self.header + '0,24000,24001,24004,0\n')
        with self.assertRaisesRegex(ValueError, 'count disagree'):
            analyse_selection(self.root, self.meta)
