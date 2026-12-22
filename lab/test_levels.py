import tempfile
import unittest
from pathlib import Path

from levels import analyse_stripes, studio_709


class LevelTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.folder = Path(temp.name)
        (self.folder / 'trace.csv').write_text('slot,hresult,before_qpc\n1,0,2\n2,0,5\n')
        (self.folder / 'selection.csv').write_text('slot,sample,selected_qpc\n0,0,10\n1,1,20\n')
        self.data = self.folder / 'stripes.csv'
        self.header = 'slot,luma_hex,bars_yuv_hex\n'
        self.stripe = (bytes([235]+[16]*15+[235,16,235,16])).hex()
        self.bars = '3f66f0ad2a1a20f0761b80807d8080e08080'

    def test_known_levels_and_missing_readback(self):
        self.assertEqual(studio_709(0,0,0), (16,128,128))
        self.assertEqual(studio_709(1,1,1), (235,128,128))
        self.data.write_text(self.header + f'0,{self.stripe},{self.bars}\n')
        result = analyse_stripes(self.folder, 240, 1000)
        self.assertEqual(result['unread'], 1)
        self.assertEqual(result['distinct'], 1)
        self.assertEqual(result['outside_tolerance'], 0)

    def test_repeat_and_color_error(self):
        self.data.write_text(self.header + f'0,{self.stripe},{self.bars}\n1,{self.stripe},00{self.bars[2:]}\n')
        result = analyse_stripes(self.folder, 240, 1000)
        self.assertEqual(result['repeated'], 1)
        self.assertEqual(result['outside_tolerance'], 1)

    def test_reject_wrong_slot(self):
        self.data.write_text(self.header + f'2,{self.stripe},{self.bars}\n')
        with self.assertRaises(ValueError):
            analyse_stripes(self.folder, 240, 1000)
