"""What a session does when capture fails for a reason nobody planned for.

A stand-in takes the place of the capture program. It says it is ready, then
ends with an error that Vesper has no name for. Nothing is captured.
"""
import os
from pathlib import Path
import shutil
import subprocess as sp
import tempfile
import time

ROOT = Path(__file__).resolve().parent.parent
BIN = Path(os.environ.get('VESPER_BIN', ROOT/'target/release'))
CSC = Path(os.environ['WINDIR'])/'Microsoft.NET/Framework64/v4.0.30319/csc.exe'
STUB = r'''
using System; using System.IO; using System.Threading;
class P { static int Main() {
    File.AppendAllText(Environment.GetEnvironmentVariable("STUB_LOG"), DateTime.Now.Ticks+"\n");
    if (Environment.GetEnvironmentVariable("STUB_ARM")=="1") { Console.Error.WriteLine("ARMED"); Thread.Sleep(400); }
    Console.Error.WriteLine("NVENC status 20");
    return 1; } }
'''


def run(place, arm):
    name = f'window-{time.time_ns()}'
    folder, log = place/'runs'/name, place/f'{name}.txt'
    folder.mkdir(parents=True)
    env = dict(os.environ, VESPER_AUTO_SWITCH='1', VESPER_PROFILE='60,25,15', VESPER_START='replay', VESPER_AUDIO='',
               VESPER_DETECT='0', VESPER_CLIP_DIR=str(folder), STUB_LOG=str(log), STUB_ARM='1' if arm else '0')
    began = time.monotonic()
    code = sp.run([place/'Vesper.exe', '--work', 'session', name, '0', '0', '0', '--owner', str(os.getpid())],
                  env=env, timeout=90, creationflags=sp.CREATE_NO_WINDOW, stderr=sp.DEVNULL).returncode
    events = (folder/'events').read_text().splitlines()
    starts = len(log.read_text().splitlines())
    print(f'armed first: {arm}, capture started {starts} times in {time.monotonic()-began:.1f} s, code {code}, last {events[-1]!r}')
    return starts, code, events


def main():
    place = Path(tempfile.mkdtemp(prefix='Failure-', dir=ROOT/'runs'))
    (place/'target/release').mkdir(parents=True)
    shutil.copytree(ROOT/'.tools', place/'.tools', copy_function=os.link)
    shutil.copy(BIN/'Vesper.exe', place)
    (place/'stub.cs').write_text(STUB)
    sp.run([CSC, '/nologo', f'/out:{place}/target/release/wgc.exe', place/'stub.cs'], check=True)
    starts, code, events = run(place, True)
    # Three more tries, then it says so.
    assert starts == 4 and code and events[-1] == 'failed' and events.count('failed') == 1, events
    # One that never worked is not tried again.
    starts, code, events = run(place, False)
    assert starts == 1 and code and events[-1] == 'failed', events
    print('PASSED')


if __name__ == '__main__':
    main()
