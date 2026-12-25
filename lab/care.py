"""Looks after a Vesper installation: check, report, back up and restore.

Everything stays on this PC. A report leaves out names, folders, window titles
and keys, and is a plain text file that can be read before it is shared.
Exit codes follow the other workers: 0 ok, 2 nothing to do, 4 disk, 5 failed.
"""
from __future__ import annotations

import ctypes as ct
import datetime as dt
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess as sp
import sys
import tempfile
import time
import zipfile

ROOT = Path(__file__).resolve().parent.parent
BIN = ROOT/'target'/'release'
TOOLS = ROOT/'.tools'
SETTINGS = Path(os.environ.get('LOCALAPPDATA', ''))/'Vesper'
HIDDEN = 0x08000000
LIMIT = 4 << 20
VERSION = '0.9.0'
# One line per codec that this graphics card can record.
CODECS = (('H.264', 'h264_nvenc'), ('HEVC', 'hevc_nvenc'), ('AV1', 'av1_nvenc'))
TRIAL = ['-f', 'lavfi', '-i', 'color=black:s=1920x1080:r=60', '-frames:v', '3']


def run(command, seconds=20):
    try:
        done = sp.run([str(c) for c in command], capture_output=True, text=True, errors='replace', timeout=seconds,
                      creationflags=HIDDEN, stdin=sp.DEVNULL)
        return done.returncode, done.stdout+done.stderr
    except (OSError, sp.TimeoutExpired) as err:
        return -1, type(err).__name__


def cards():
    """Graphics cards and drivers, from the registry."""
    import winreg
    found = []
    base = r'SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}'
    with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, base) as key:
        for i in range(32):
            try:
                with winreg.OpenKey(key, f'{i:04}') as card:
                    found.append(f"{winreg.QueryValueEx(card, 'DriverDesc')[0]}, driver "
                                 f"{winreg.QueryValueEx(card, 'DriverVersion')[0]}")
            except OSError:
                continue
    return found


def check(clips):
    """[(name, passed, detail)] with the most important problem first."""
    out = []
    needed = [BIN/f'{n}.exe' for n in ('wgc', 'audio', 'enhance', 'stream', 'read_text')]
    needed += [TOOLS/'ffmpeg.exe', TOOLS/'ffprobe.exe', ROOT/'lab'/'selected.py']
    missing = [p.name for p in needed if not p.is_file()]
    out.append(('Program files', not missing, 'Missing: '+', '.join(missing) if missing else 'complete'))
    build = sys.getwindowsversion().build
    # Windows 11 can capture without the yellow border.
    out.append(('Windows', build >= 19041, f'build {build}'))
    for name, codec in CODECS:
        code, log = run([TOOLS/'ffmpeg.exe', '-v', 'error', *TRIAL, '-c:v', codec, '-f', 'null', '-'])
        # Only H.264 is needed. The others are extras for exports.
        out.append((f'{name} encoder', code == 0 or name != 'H.264', 'ready' if code == 0 else 'not available'))
    try:
        clips.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryFile(dir=clips) as file:
            block = bytes(8 << 20)
            start = time.perf_counter()
            for _ in range(8):
                file.write(block)
            file.flush()
            os.fsync(file.fileno())
            speed = 64/(time.perf_counter()-start)
        free = shutil.disk_usage(clips).free/1e9
        out.append(('Clip folder', free > 5, f'{free:.0f} GB free'))
        # The highest quality writes about 15 MB each second.
        out.append(('Disk speed', speed > 40, f'{speed:.0f} MB/s'))
    except OSError:
        out.append(('Clip folder', False, 'cannot be written'))
    return out


def scrub(text):
    """Take names, folders, addresses and anything like a key out of a text."""
    # Windows paths, also escaped ones. The end of a name is kept for its type.
    text = re.sub(r'(?i)(?:\\\\\?\\)?\b[a-z]:[\\/][^"\'<>|\r\n]*?(\.[a-z0-9]{2,4})?(?=["\'<>|\r\n]|$)',
                  lambda m: '<path>'+(m[1] or ''), text)
    text = re.sub(r'\\\\[^\\\s"]+\\[^"\r\n]*', '<path>', text)
    text = re.sub(r'(?i)\b(?:rtmps?|https?|srt)://[^\s"\']+', '<address>', text)
    text = re.sub(r'[\w.+-]+@[\w-]+\.[\w.]+', '<email>', text)
    text = re.sub(r'\{[0-9a-fA-F.\-]{8,}\}(?:\.\{[^}]*\})?', '<device>', text)
    text = re.sub(r'\b(?=[\w-]*\d)(?=[\w-]*[A-Za-z])[\w-]{20,}\b', '<id>', text)
    for name in {os.environ.get(n, '') for n in ('USERNAME', 'COMPUTERNAME', 'USERDOMAIN')}:
        if len(name) > 2:
            text = re.sub(re.escape(name), '<name>', text, flags=re.I)
    return text


# Only values that say how Vesper is set up. Never titles, folders or devices.
SAFE = {'recording.json', 'glass.json', 'capture-priority.json', 'ui-scale.txt'}


def report(clips, target):
    lines = [f'Vesper {VERSION} diagnostics', dt.datetime.now().strftime('%Y-%m-%d %H:%M'),
             'Names, folders, titles, addresses and keys were left out.', '', '[This PC]',
             f'Windows {platform.version()}', platform.processor(), f'{os.cpu_count()} threads', *cards(), '',
             '[Check]']
    lines += [f"{'OK  ' if ok else 'FAIL'}  {name}: {detail}" for name, ok, detail in check(clips)]
    lines += ['', '[Settings]']
    for name in sorted(SAFE):
        try:
            lines.append(f'{name}: '+(SETTINGS/name).read_text(encoding='utf-8')[:400])
        except OSError:
            lines.append(f'{name}: default')
    sessions = sorted((ROOT/'runs').glob('window-*'), key=lambda p: p.stat().st_mtime, reverse=True)[:5]
    for i, folder in enumerate(sessions):
        lines += ['', f'[Capture {i+1}]']
        try:
            data = json.loads((folder/'replay.json').read_text(encoding='utf-8'))
            kept = {k: v for k, v in data.items() if isinstance(v, (int, float, bool))}
            lines.append(json.dumps(kept))
            lines += [json.dumps({k: c[k] for k in ('packets', 'grid_errors', 'expected_packet_count') if k in c})
                      for c in data.get('clips', [])[:10]]
        except (OSError, ValueError, AttributeError, TypeError):
            lines.append('No summary was written')
        try:
            words = (folder/'events').read_text(encoding='utf-8', errors='replace').split('\n')
            lines += [line[:80] for line in words if re.match(r'(live|saved|failed|error|ended|part|replay|air)', line)][-20:]
        except OSError:
            pass
        try:
            air = json.loads((folder/'air.state').read_text(encoding='utf-8'))
            lines.append('stream '+json.dumps({k: air.get(k) for k in ('state', 'reason', 'reconnects', 'dropped',
                                                                       'repeated', 'kilobits')}))
        except (OSError, ValueError, AttributeError):
            pass
    text = scrub('\n'.join(lines))+'\n'
    with open(target, 'x', encoding='utf-8') as file:
        file.write(text)


def stamp(folder, start, end):
    folder.mkdir(parents=True, exist_ok=True)
    day = dt.datetime.now().strftime('%Y-%m-%d %H%M%S')
    return folder/f'{start} {day}{end}'


def files():
    for path in sorted(SETTINGS.rglob('*')):
        if path.is_file() and path.suffix in ('.json', '.txt') and path.stat().st_size <= LIMIT:
            yield path


def backup(folder, start='Vesper settings'):
    """A zip of every setting and edit. Stream keys stay in Windows."""
    found = list(files())
    if not found:
        return None
    target = stamp(folder, start, '.zip')
    temp = target.with_suffix('.tmp')
    try:
        with zipfile.ZipFile(temp, 'w', zipfile.ZIP_DEFLATED) as pack:
            for path in found:
                pack.write(path, path.relative_to(SETTINGS).as_posix())
        os.rename(temp, target)
    finally:
        temp.unlink(missing_ok=True)
    return target


def restore(source, keep):
    """Put a backup's settings back. The current ones are backed up first."""
    good = {}
    with zipfile.ZipFile(source) as pack:
        if len(pack.infolist()) > 5000:
            raise ValueError('size')
        for item in pack.infolist():
            name = item.filename
            # Plain names only, at most in the studio folder.
            if not re.fullmatch(r'(?:studio/)?[\w.-]{1,120}\.(?:json|txt)', name) or item.file_size > LIMIT:
                raise ValueError('name')
            data = pack.read(item)
            if name.endswith('.json'):
                json.loads(data)
            good[name] = data
    if not good:
        raise ValueError('empty')
    backup(keep, 'Before restore')
    for name, data in good.items():
        target = SETTINGS/name
        target.parent.mkdir(parents=True, exist_ok=True)
        temp = target.with_name(target.name+'.restore')
        temp.write_bytes(data)
        os.replace(temp, target)


def main():
    task, clips = sys.argv[1], Path(sys.argv[2])
    folder = clips/'Vesper backups'
    try:
        if task == 'check':
            print('Checking this PC', flush=True)
            bad = [f'{name} {detail}' for name, ok, detail in check(clips) if not ok]
            print('Needs attention: '+bad[0] if bad else 'Ready to capture', flush=True)
            return 5 if bad else 0
        if task == 'report':
            print('Writing the report', flush=True)
            target = stamp(folder, 'Vesper diagnostics', '.txt')
            report(clips, target)
            print(target, flush=True)
        elif task == 'backup':
            target = backup(folder)
            if not target:
                return 2
            print(target, flush=True)
        elif task == 'restore':
            found = sorted(folder.glob('Vesper settings *.zip'))
            if not found:
                return 2
            restore(found[-1], folder)
        else:
            return 5
        return 0
    except (ValueError, zipfile.BadZipFile, KeyError):
        return 5
    except OSError:
        return 4


if __name__ == '__main__':
    raise SystemExit(main())
