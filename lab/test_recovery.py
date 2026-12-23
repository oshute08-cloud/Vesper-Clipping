import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import selected


class RecoveryTests(unittest.TestCase):
    def test_stop_while_minimized_prevents_restart(self):
        with tempfile.TemporaryDirectory() as temp, patch.object(selected.ct,'windll',create=True) as api:
            root = Path(temp)
            kernel = api.kernel32
            kernel.OpenProcess.return_value = 123
            kernel.WaitForSingleObject.return_value = 258
            api.user32.GetWindowThreadProcessId.side_effect = lambda hwnd,p: setattr(p._obj,'value',42)
            api.user32.IsIconic.return_value = True
            with patch.object(selected.time,'sleep',side_effect=lambda _: (root/'stop').touch()):
                self.assertFalse(selected.wait_for_window(root,1,2,42,0))
            kernel.CloseHandle.assert_called_once()

    def test_window_replacement_and_tray_exit(self):
        with tempfile.TemporaryDirectory() as temp, patch.object(selected.ct,'windll',create=True) as api:
            api.kernel32.OpenProcess.return_value = 123
            api.kernel32.WaitForSingleObject.side_effect = [258,0]
            with self.assertRaisesRegex(RuntimeError,'closed'):
                selected.wait_for_window(Path(temp),1,2,42,0)
            self.assertFalse(selected.wait_for_window(Path(temp),1,2,42,0))
            self.assertEqual(api.kernel32.CloseHandle.call_count,2)
