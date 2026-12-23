import tempfile
import unittest
from pathlib import Path

from profile_capture import summarize


class ProfileTests(unittest.TestCase):
    def test_separates_states_and_excludes_transitions(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root/'samples.csv').write_text(
                'qpc,worker,preview,gpu,encoder,working_mb,cpu_seconds\n'+
                ''.join(f'{i*1000},{int(i>=15)},{i>=30},{99 if i%15<4 else 20},5,150,{i/10}\n'
                        for i in range(45)))
            (root/'trace.csv').write_text(
                'frequency,hz,deadline_qpc,after_qpc,hresult\n'+
                ''.join(f'1000,100,{i},{i+1},0\n' for i in range(0,45000,10)))
            rows = list(summarize(root))
            self.assertEqual([(r['worker'],r['preview']) for r in rows],
                             [(0,False),(1,False),(1,True)])
            for row in rows:
                self.assertEqual((row['fps'],row['p99_ms'],row['gpu'],row['cpu_core_pct']),
                                 (100,10,20,10))
