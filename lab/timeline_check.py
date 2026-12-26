"""Adds clips to a timeline in Studio's own code and plays it. About 30 seconds.

Opens no window and is not heard. Every picture carries its number.

py -3.12 -B lab/timeline_check.py <vesper-ui-test-exe>
"""
import os
from pathlib import Path
import subprocess as sp
import sys
import tempfile

from test_timeline import clip

with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as temp:
    f = Path(temp)
    clip(f/'one.mp4', f, 0, ['Mix', 'Game', 'Mic'], '-c:v h264_nvenc -profile:v high')
    clip(f/'two.mp4', f, 1000, ['Game'], '-c:v libx264 -preset ultrafast -profile:v main -refs 3')
    clip(f/'three.mov', f, 2000, ['Game'], '-c:v libx265 -preset ultrafast -x265-params log-level=none', 60, '1280:720', 240, 44100)
    with sp.Popen([sys.argv[1], 'clips_are_added', '--ignored', '--nocapture'], text=True, stdout=sp.PIPE, stderr=sp.STDOUT,
                  env=dict(os.environ, VESPER_TIMELINE_TEST=str(f), LOCALAPPDATA=str(f/'settings'))) as test:
        for line in test.stdout:
            print(line, end='', flush=True)
raise SystemExit(test.returncode)
