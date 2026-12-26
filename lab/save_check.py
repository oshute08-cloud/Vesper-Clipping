"""Saves changes to a clip in Studio's own code, twice and with a look, then
takes them back. About 20 seconds. Opens no window and uses an empty profile.

    python -B lab/save_check.py <vesper-ui-test-exe>
"""
import hashlib
import os
from pathlib import Path
import subprocess as sp
import sys
import tempfile

from test_timeline import clip

with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as temp:
    f = Path(temp)
    name = f/'Vesper-1798000000000000000-1.mp4'
    clip(name, f, 0, ['Mix', 'Game', 'Mic'], '-c:v h264_nvenc -profile:v high')
    before = hashlib.sha256(name.read_bytes()).digest()
    test = sp.run([sys.argv[1], 'changes_are_saved', '--ignored', '--nocapture'], text=True, stdout=sp.PIPE, stderr=sp.STDOUT,
                  env=dict(os.environ, VESPER_SAVE_TEST=str(f), LOCALAPPDATA=str(f/'settings')))
    print(test.stdout)
    code = test.returncode
    if not code:
        assert '1 passed' in test.stdout, 'not the program with the tests'
        assert hashlib.sha256(name.read_bytes()).digest() == before, 'the recording is not what it was'
        print('PASSED')
raise SystemExit(code)
