"""Installs, updates and removes Vesper in a folder of its own.

Makes no shortcuts and leaves an installed copy alone. The older version comes
from its zip. About a minute, opens no window.

    python lab/install_check.py dist/Vesper-0.9.3.zip
"""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess as sp
import sys
import tempfile
import zipfile

from replay import HIDDEN, ROOT

SETUP = ROOT/'dist/VesperSetup.exe'
KEYS = (r'HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Vesper', r'HKCU\Software\Microsoft\Windows\CurrentVersion\Run')


def registry():
    return [sp.run(['reg', 'query', k, '/s'], capture_output=True, text=True).stdout for k in KEYS]


def setup(*args):
    return sp.run([SETUP, '--quiet', '--no-shortcuts', *map(str, args)], timeout=120, creationflags=HIDDEN).returncode


def whole(place):
    about = json.loads((place/'package.json').read_text(encoding='utf-8-sig'))
    names = {n for n in about['files'] if n not in ('Install.cmd', 'install.ps1')}
    wrong = [n for n in names if not (place/n).is_file() or
             hashlib.sha256((place/n).read_bytes()).hexdigest().upper() != about['files'][n]]
    assert not wrong, wrong
    return about['version'], names


def work(place, args, env):
    child = sp.Popen([place/'Vesper.exe', '--work', *map(str, args)], stdin=sp.PIPE, stdout=sp.PIPE, stderr=sp.PIPE, text=True,
                     creationflags=HIDDEN, env=env)
    child.stdin.write('\n')
    child.stdin.flush()
    out = child.stdout.read()
    return child.wait(), out


def main():
    before = registry()
    with tempfile.TemporaryDirectory(prefix='Install-', dir=ROOT/'runs', ignore_cleanup_errors=True) as temp:
        out = Path(temp)
        fresh = out/'A folder with spaces'/'Vesper'
        assert setup('--folder', fresh) == 0
        version, names = whole(fresh)
        print('fresh install:', version, len(names), 'files')
        # An older version, with a file that the new one no longer has.
        old = out/'old'
        with zipfile.ZipFile(sys.argv[1]) as z:
            z.extractall(old)
        old = old/'Vesper'
        was = json.loads((old/'package.json').read_text(encoding='utf-8-sig'))['version']
        (old/'my notes.txt').write_text('not ours')
        assert setup('--folder', old) == 0
        now, _ = whole(old)
        assert (old/'my notes.txt').read_text() == 'not ours'
        print(f'update: {was} to {now}, a file of someone else stays')
        # Settings of the person at this PC, on a copy.
        settings = Path(os.environ['LOCALAPPDATA'])/'Vesper'
        env = dict(os.environ, LOCALAPPDATA=str(out/'local'))
        if settings.is_dir():
            shutil.copytree(settings, out/'local/Vesper')
        kept = {p.relative_to(out/'local'): p.read_bytes() for p in (out/'local').rglob('*') if p.is_file()}
        clips = out/'Clips'
        clips.mkdir()
        code, text = work(old, ['care', 'check', clips], env)
        print('check with those settings:', code, text.strip().splitlines()[-1:])
        assert code == 0
        code, text = work(old, ['care', 'backup', clips], env)
        assert code == 0 and list((clips/'Vesper backups').glob('*.zip'))
        assert all((out/'local'/n).read_bytes() == data for n, data in kept.items()), 'settings changed'
        print('settings:', len(kept), 'files unchanged, and backed up')
        for place in fresh, old:
            assert setup('--uninstall-from', place) == 0
        assert not fresh.exists() and (old/'my notes.txt').is_file() and not (old/'Vesper.exe').exists()
        assert all((out/'local'/n).is_file() for n in kept), 'settings were removed'
        print('uninstalled: programs gone, settings and foreign files kept')
    assert registry() == before, 'the installed copy was touched'
    print('PASSED')


if __name__ == '__main__':
    main()
