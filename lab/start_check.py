"""Vesper started with Windows: no window, replay running, one Vesper only.

Settings and clips go to a folder of this run. The desktop is recorded into memory only.
"""
import json
import os
from pathlib import Path
import subprocess as sp
import tempfile
import time

from cost_check import ROOT, family, usage
from extras_check import wait

EXE = Path(os.environ.get('VESPER_BIN', ROOT/'target/release'))/'Vesper.exe'


def main():
    out = Path(tempfile.mkdtemp(prefix='Start-', dir=ROOT/'runs'))
    settings, clips = out/'Vesper', out/'Clips'
    settings.mkdir()
    clips.mkdir()
    (settings/'clip-root.json').write_text(json.dumps(str(clips)))
    (settings/'advanced.json').write_text(json.dumps(dict(begin=True)))
    (settings/'capture-automation.json').write_text(json.dumps(dict(detect=True, follow=True)))
    env = {k: v for k, v in os.environ.items() if not k.startswith('VESPER_')} | dict(LOCALAPPDATA=str(out))
    tray = sp.Popen([EXE, '--tray'], env=env, cwd=ROOT)
    views = lambda: [p for p, exe in family(tray.pid).items() if exe == 'Vesper.exe' and p != tray.pid]
    try:
        wait(lambda: 'wgc.exe' in family(tray.pid).values(), 20, 'replay')
        time.sleep(4)
        assert tray.poll() is None
        parts = family(tray.pid)
        print('Hidden:', {exe: f'{usage(pid)[1]:.0f} MB' for pid, exe in parts.items()})
        hidden = len(views())
        # The recorder's own worker is a Vesper process too.
        assert hidden == 1, parts
        second = sp.run([EXE], env=env, cwd=ROOT, timeout=10)
        assert second.returncode == 0
        wait(lambda: len(views()) == 2, 10, 'window')
        time.sleep(4)
        assert sp.run([EXE], env=env, cwd=ROOT, timeout=10).returncode == 0
        assert sp.run([EXE, '--tray'], env=env, cwd=ROOT, timeout=10).returncode == 0
        time.sleep(1)
        assert len(views()) == 2 and tray.poll() is None, family(tray.pid)
        before = {pid: usage(pid)[0] for pid in family(tray.pid)}
        time.sleep(10)
        for pid, exe in family(tray.pid).items():
            cpu, private = usage(pid)
            print(f'    Open: {exe:12} {(cpu-before.get(pid, cpu))*10:5.1f}% of one core  {private:4.0f} MB')
    finally:
        left = family(tray.pid)
        tray.kill()
        tray.wait()
        time.sleep(6)
        for pid in left:
            sp.run(['taskkill', '/F', '/PID', str(pid)], capture_output=True)
    assert not list(clips.glob('*.mp4'))
    print('PASSED', out)


if __name__ == '__main__':
    main()
