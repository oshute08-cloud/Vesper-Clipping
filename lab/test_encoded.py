import tempfile
import unittest
from pathlib import Path

from encoded import audit, check_packet, sps_timing


class NativeTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.folder = Path(tmp.name)
        self.meta = dict(frequency=10000, converted=5, encoder=dict(
            pool=4, packets=5, reconfigure_every=0, stale_rejected=0))
        self.idr = b'\0\0\0\1\x67\0\0\1\x68\0\0\1\x65'
        self.pframe = b'\0\0\1\x41'
        (self.folder / 'native.h264').write_bytes(self.idr + self.pframe * 4)
        (self.folder / 'ids.bin').write_bytes(bytes([235]+[16]*15+[235,16,235,16])*5)
        (self.folder / 'trace.csv').write_text('slot,before_qpc,hresult\n1,100,0\n')
        (self.folder / 'wgc.csv').write_text('system_100ns\n100000\n')
        (self.folder / 'selection.csv').write_text('slot,sample,selected_qpc,returned_qpc\n' +
            ''.join(f'{i},0,{110+i*100},{150+i*100}\n' for i in range(5)))
        self.rows = ['generation,sequence,index,bytes,slot,map_qpc,submit_qpc,return_qpc,ready_qpc,released_qpc\n']
        for i in range(5):
            times = ','.join(str(i * 100 + x) for x in [120,130,140,160,170])
            length = len(self.pframe if i else self.idr)
            self.rows.append(f'0,{i},{i%4},{length},{i},{times}\n')

    def run_audit(self):
        (self.folder / 'encode.csv').write_text(''.join(self.rows))
        return audit(self.folder, self.meta, 240)

    def test_wrap_and_timing(self):
        result = self.run_audit()
        self.assertEqual(result['idrs'], 1)
        self.assertEqual(result['submit_to_ready_ms']['p99'], 3.)
        self.assertEqual(result['selection_to_ready_ms']['p99'], 5.)

    def test_real_idr_with_headers(self):
        with self.assertRaisesRegex(ValueError, 'cadence'):
            check_packet(self.pframe, True)
        with self.assertRaisesRegex(ValueError, 'parameter sets'):
            check_packet(b'\0\0\1\x65', True)

    def test_stale_generation(self):
        self.rows[5] = '1' + self.rows[5][1:]
        with self.assertRaisesRegex(ValueError, 'generation'):
            self.run_audit()

    def test_reuse_before_release(self):
        for i in range(1, 5):
            self.rows[i] = self.rows[i].rsplit(',', 1)[0] + f',{520+i}\n'
        with self.assertRaisesRegex(ValueError, 'early'):
            self.run_audit()

    def test_truncated_packet(self):
        path = self.folder / 'native.h264'
        path.write_bytes(path.read_bytes()[:-1])
        with self.assertRaisesRegex(ValueError, 'Truncated'):
            self.run_audit()

    def test_unmatched_handle_sample(self):
        self.meta['reconfigure_handles'] = [96]
        with self.assertRaisesRegex(ValueError, 'handle trace'):
            self.run_audit()

    def test_incomplete_trace(self):
        self.rows.pop()
        with self.assertRaisesRegex(ValueError, 'Incomplete'):
            self.run_audit()

    def test_header_timing(self):
        header = 'num_units_in_tick 011 = 1000\ntime_scale 101 = 240000\nfixed_frame_rate_flag 1 = 1'
        self.assertTrue(sps_timing(header)['fixed_120'])
        self.assertFalse(sps_timing(header.replace('240000', '120000'))['fixed_120'])
        with self.assertRaisesRegex(ValueError, 'Missing'):
            sps_timing('')
