"""Desktop replay bridge. One explicit window, fixed lifetime, no display fallback."""
import argparse
import csv
import json
import re
import subprocess as sp
import threading

from replay import ROOT, BIN, HIDDEN, receive, measure_saves


def record(folder, hwnd, pid, born, seconds=120):
    lock = threading.Lock()

    def event(message):
        with lock, (folder / 'events').open('a', encoding='ascii') as out:
            print(message, file=out)

    def listen(child):
        for line in child.stderr:
            msg = line.decode('ascii', 'replace').strip()
            if msg == 'ARMED':
                event('armed')
            elif msg.startswith('F8 #'):
                event('request ' + msg.split()[2])
            elif msg.startswith('F8 unavailable'):
                event('hotkey')
            elif msg in ('Source resized', 'Window identity lost', 'Selected window unavailable',
                         'Selected process changed', 'Selected window too small'):
                event('source')
            elif msg in ('Source stalled or encoder busy', 'Capture deadline missed'):
                event('gap')

    done = threading.Event()

    def control(child):
        while not done.wait(.04):
            try:
                if (folder / 'stop').exists():
                    child.stdin.write(b'Q')
                    child.stdin.flush()
                    return
                (folder / 'save').unlink()
                child.stdin.write(b'S')
                child.stdin.flush()
            except FileNotFoundError:
                pass
            except (OSError, ValueError):
                return

    if (folder / 'stop').exists():
        event('ended')
        return
    command = [BIN / 'wgc.exe', str(hwnd), str(pid), str(seconds), '2', '20000',
               folder / 'wgc.csv', '--selected', '6', '1', '0', 'cs16', 'f8', str(born)]
    with sp.Popen(command, stdin=sp.PIPE, stdout=sp.PIPE, stderr=sp.PIPE,
                  creationflags=HIDDEN) as child:
        threads = [threading.Thread(target=target, args=(child,)) for target in (listen, control)]
        watchdog = threading.Timer(seconds+65, child.kill)
        watchdog.start()
        for thread in threads:
            thread.start()
        try:
            report = receive(child.stdout, folder, None, 262144, lambda file: event('ready '+file))
            if child.wait(timeout=10):
                raise RuntimeError('Capture failed')
        finally:
            done.set()
            child.stdout.close()
            try:
                child.wait(timeout=10)
            except sp.TimeoutExpired:
                child.kill()
                child.wait()
            watchdog.cancel()
            for thread in threads:
                thread.join()
    with (folder / 'encode.csv').open() as trace:
        measure_saves(report['native'], report['clips'], csv.DictReader(trace))
    (folder / 'replay.json').write_text(json.dumps(report, indent=2))
    event('ended')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('session')
    parser.add_argument('hwnd', type=int)
    parser.add_argument('pid', type=int)
    parser.add_argument('born', type=int)
    args = parser.parse_args()
    if not re.fullmatch(r'window-[0-9]+', args.session) or min(args.hwnd, args.pid, args.born) <= 0:
        parser.error('Invalid selection')
    folder = ROOT / 'runs' / args.session
    try:
        record(folder, args.hwnd, args.pid, args.born)
    except Exception:
        with (folder / 'events').open('a', encoding='ascii') as output:
            print('failed', file=output)
        raise
