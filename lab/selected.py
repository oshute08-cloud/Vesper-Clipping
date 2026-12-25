"""Desktop replay bridge. One explicit window, or with VESPER_AUTO_SWITCH the
desktop and whichever game is in focus. A window of 0 starts on the desktop."""
import argparse
import csv
import ctypes as ct
import json
import os
from pathlib import Path
import re
import struct
import subprocess as sp
import threading
import time
from extras import Extras
from live_stream import Air
from sound import Audio, pin_microphone

from replay import ROOT, BIN, HIDDEN, receive, receive_live, measure_saves


class StatusFile:
    """Retain only the newest snapshot while the filesystem is unavailable."""
    def __init__(self, folder):
        self.folder = folder
        self.pending = None
        self.lock = threading.Lock()

    def flush(self, state=None):
        with self.lock:
            if state is not None:
                self.pending = state
            if self.pending is None:
                return
            temp = self.folder / 'events.new'
            try:
                temp.write_text(self.pending, encoding='ascii')
                temp.replace(self.folder / 'events')
            except OSError:
                # Keep consuming stderr and clip payloads even on a full disk.
                return
            self.pending = None


# These conditions are transient. Identity, hotkey and storage failures are terminal.
INTERRUPTIONS = {
    'Source resized': 'resize', 'Selected window unavailable': 'hidden',
    'Selected window too small': 'small', 'Source frame timeout': 'frames',
    'Capture deadline missed': 'deadline', 'Source stalled or encoder busy': 'gap',
}


def wait_for_window(folder, owner, hwnd, pid, delay, hidden=False):
    # A stopped tray must never restart recording. The native worker also
    # validates the process creation time before opening WGC on each attempt.
    kernel, user = ct.windll.kernel32, ct.windll.user32
    kernel.OpenProcess.restype = ct.c_void_p
    handle = kernel.OpenProcess(0x100000, False, owner)
    if not handle:
        return False
    window = ct.c_void_p(hwnd)
    until = time.monotonic()+delay
    try:
        while not (folder/'stop').exists():
            if kernel.WaitForSingleObject(ct.c_void_p(handle), 0) != 258:
                return False
            current = ct.c_ulong()
            user.GetWindowThreadProcessId(window, ct.byref(current))
            if pid and current.value != pid:
                raise RuntimeError('Selected window closed')
            visible, minimized = user.IsWindowVisible(window), user.IsIconic(window)
            if time.monotonic() >= until and (hidden or visible and not minimized):
                return True
            time.sleep(.2)
        return False
    finally:
        kernel.CloseHandle(ct.c_void_p(handle))


def record(folder, hwnd, pid, born, seconds=120, owner=None):
    fps, mbps, history = (120, 40, 60)
    if owner:
        fps, mbps, history = map(int, os.environ.get('VESPER_PROFILE', '120,40,60').split(','))
        if (fps not in (30,60,120,144,240) or mbps not in (25,40,60)
                or history not in (15,30,60,120) or history*mbps > 3600):
            raise ValueError('Unsupported replay profile')
    if owner:
        pin_microphone(BIN / 'audio.exe')
    interruption = None
    switching = bool(owner) and os.environ.get('VESPER_AUTO_SWITCH') == '1'
    view = window = game = ''
    attempts = consecutive = 0
    relaxed = int(os.environ.get('VESPER_GAME_FIRST') == '1')
    tuning = threading.Lock()
    status = StatusFile(folder)
    lock = threading.Lock()
    latest = ''
    preview_pid = 0
    saved = 0
    reason = ''
    phase = ''
    recording = 'part-off'
    mic = extra_keys = ''
    replay = 'replay-off' if owner and os.environ.get('VESPER_START') == 'record' else 'replay-on'

    def event(message):
        nonlocal latest, saved, reason, phase, recording, replay, view, window, game, mic, extra_keys
        if extras:
            extras.hear(message)
        with lock:
            if not owner:
                with (folder / 'events').open('a', encoding='ascii') as out:
                    print(message, file=out)
                return
            if message == 'part-failed':
                kernel = ct.windll.kernel32
                kernel.OpenEventW.restype = ct.c_void_p
                handle = kernel.OpenEventW(2, False, f'Local\\Vesper-{folder.name}-record')
                if handle:
                    kernel.ResetEvent(ct.c_void_p(handle))
                    kernel.CloseHandle(ct.c_void_p(handle))
                recording = 'part-failed'
            elif message in ('part-on', 'part-paused'):
                recording = message
            elif message in ('replay-on', 'replay-off'):
                replay = message
            elif message in ('recovering', 'failed') and (
                    recording in ('part-on', 'part-paused') or replay == 'replay-off'):
                recording = 'part-interrupted'
            elif message == 'part-timed' and recording in ('part-on', 'part-paused'):
                recording = message
            elif message in ('part-off', 'ended') and recording in ('part-on', 'part-paused'):
                recording = 'part-off'
            if message.startswith('ready '):
                saved += 1
                latest = message[6:]
            if message in ('hotkey', 'source', 'gap'):
                reason = message
            if message in ('view-game', 'view-desktop'):
                view = message
            if message.startswith('window '):
                window = message
            if message.startswith('game '):
                game, window = message, ''
            if message in ('mic-muted', 'mic-on'):
                mic = message
            if message.startswith('extra-keys '):
                extra_keys = message
            if message in ('armed', 'stopping', 'recovering'):
                phase = message
            # Replace a bounded snapshot so a long session never accumulates
            # an event log which the UI must re-read on every refresh.
            state = f'live {saved} {latest}\n{phase}\n{reason}\n{message}\n{recording}\n{replay}\npreview {preview_pid}\n{view}\n{game}\n{window}\n{mic}\n{extra_keys}\n'
            status.flush(state)

    # Shortcuts stay registered while the capture worker reconnects.
    extras = Extras(folder.name, event) if owner else None
    # A stream survives reconnections of the capture worker too.
    air = Air(folder) if owner else None

    # The game being followed. It changes only once the worker has accepted it.
    pipe = threading.Lock()
    offer = None

    def target(new, name=''):
        nonlocal hwnd, pid, born, relaxed
        hwnd, pid, born, relaxed = new
        command[1], command[2], command[13] = map(str, new[:3])
        extras.game = name
        event(f'game {hwnd} {pid} {born}' if pid else 'game none')

    def retune(child, current):
        # Games can come and go faster than a sound source opens.
        with tuning:
            if current is audio and not done.is_set():
                current.follow(BIN / 'audio.exe', pid, born, child.pid)

    def watch(child, finished):
        """Offer each game that comes into focus to the running worker."""
        nonlocal offer
        try:
            helper = sp.Popen([os.environ['VESPER_APP'], '--watch-games', str(os.getpid())],
                              stdout=sp.PIPE, stdin=sp.DEVNULL, creationflags=HIDDEN)
        except OSError:
            return

        def end():
            finished.wait()
            helper.kill()
        ender = threading.Thread(target=end, daemon=True)
        ender.start()
        with helper.stdout as lines:
            for line in lines:
                match = re.fullmatch(r'GAME ([1-9][0-9]*) ([1-9][0-9]*) ([1-9][0-9]*) ([01]) (.*)',
                                     line.decode('utf-8', 'replace').strip())
                if not match:
                    continue
                found = tuple(map(int, match.groups()[:4]))
                # A new window of the same game is followed by the worker.
                if found[1:3] == (pid, born):
                    continue
                offer = (found, ' '.join(match[5].split())[:80])
                try:
                    with pipe:
                        child.stdin.write(b'G'+struct.pack('<QQII', found[0], found[2], found[1], found[3]))
                        child.stdin.flush()
                except (OSError, ValueError):
                    break
        helper.wait()

    def listen(child):
        nonlocal interruption, hwnd, offer
        for line in child.stderr:
            msg = line.decode('ascii', 'replace').strip()
            if msg.startswith('PART_') or (msg.startswith('F8 #') and ' accepted ' in msg):
                audio.hold()
            if msg in ('PART_ON', 'PART_PAUSED', 'PART_TIMED', 'PART_OFF', 'PART_FAILED',
                       'REPLAY_ON', 'REPLAY_OFF', 'VIEW_GAME', 'VIEW_DESKTOP'):
                event(msg.lower().replace('_', '-'))
            elif re.fullmatch(r'WINDOW [1-9][0-9]*', msg):
                # The same game process replaced its window.
                hwnd = int(msg[7:])
                command[1] = str(hwnd)
                event(f'window {hwnd}')
            elif re.fullmatch(r'GAME_ADOPTED [1-9][0-9]*', msg):
                if offer and offer[0][1] == int(msg[13:]):
                    target(*offer)
                    offer = None
                    threading.Thread(target=retune, args=(child, audio), daemon=True).start()
            elif msg == 'GAME_LEFT':
                target((0, 0, 0, 0))
                threading.Thread(target=retune, args=(child, audio), daemon=True).start()
            elif switching and msg in ('Window identity lost', 'Selected process changed',
                                       'Source identity unavailable'):
                # The game closed while the worker was starting.
                interruption = 'hidden'
                event('recovering')
            elif msg in ('SHOT', 'SHOT_FAILED'):
                event(msg.lower().replace('_', '-'))
            elif msg == 'ARMED':
                event('armed')
            elif msg == 'STOPPING':
                event('stopping')
            elif msg.startswith('F8 #'):
                event('request ' + msg.split()[2])
            elif msg.startswith(('F8 unavailable', 'Shortcut unavailable')):
                event('hotkey')
            elif owner and msg in INTERRUPTIONS:
                interruption = INTERRUPTIONS[msg]
                event('recovering')
            elif msg in ('Source resized', 'Window identity lost', 'Selected window unavailable',
                         'Selected process changed', 'Selected window too small'):
                event('source')
            elif msg in ('Source stalled or encoder busy', 'Capture deadline missed'):
                event('gap')


    def control(child):
        polls = 0
        previous = None
        foreground = ct.windll.user32.GetForegroundWindow
        foreground.restype = ct.c_void_p
        # Desktop save and stop events wake the native worker directly.
        while not done.wait(.16 if owner else .04):
            try:
                if (folder / 'stop').exists():
                    with pipe:
                        child.stdin.write(b'Q')
                        child.stdin.flush()
                    return
                if owner:
                    polls += 1
                    # Meter snapshots replace a file. While playing, publish at
                    # most once a second. Audio capture and control keep running.
                    if audio.tracks and (not relaxed or polls % 6 == 0 or foreground() != hwnd):
                        levels = audio.meters()
                        if levels != previous:
                            try:
                                temp = folder / 'levels.new'
                                temp.write_text(levels, encoding='ascii')
                                temp.replace(folder / 'levels')
                                previous = levels
                            except OSError:
                                pass
                    if polls % 6 == 0:
                        status.flush()
                    continue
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
    command = [BIN / 'wgc.exe', str(hwnd), str(pid), '0' if owner else str(seconds), '2', '20000',
               folder / 'wgc.csv', '--continuous' if owner else '--selected',
               '6', '1', '0', 'cs16', 'f8', str(born)]
    if owner:
        command.extend(map(str, (owner, fps, mbps, history)))

    def run_once():
        nonlocal preview_pid
        # The worker reads this when it starts.
        os.environ['VESPER_GAME_FIRST'] = str(relaxed)
        with sp.Popen(command, stdin=sp.PIPE, stdout=sp.PIPE, stderr=sp.PIPE,
                      creationflags=HIDDEN) as child:
            preview_pid = child.pid
            threads = [threading.Thread(target=work, args=(child,)) for work in (listen, control)]
            if switching and os.environ.get('VESPER_APP'):
                threads.append(threading.Thread(target=watch, args=(child, done)))
            watchdog = threading.Timer(seconds+65, child.kill)
            if not owner:
                watchdog.start()
            for thread in threads:
                thread.start()
            try:
                if owner:
                    audio.start(BIN / 'audio.exe', pid, born, child.pid)
                    air.attach(child.pid, audio)
                    destination = os.environ.get('VESPER_CLIP_DIR')
                    report = receive_live(child.stdout, Path(destination) if destination else folder,
                                          event, session=session, audio=audio,
                                          fps=fps, history=history, extras=extras)
                    report.update(fps=fps, mbps=mbps, history=history)
                else:
                    report = receive(child.stdout, folder, None, 262144, lambda file: event('ready '+file))
                if child.wait(timeout=10):
                    raise RuntimeError('Capture failed')
            finally:
                done.set()
                if air:
                    air.attach(0, None)
                audio.close()
                child.stdout.close()
                try:
                    child.wait(timeout=10)
                except sp.TimeoutExpired:
                    child.kill()
                    child.wait()
                watchdog.cancel()
                for thread in threads:
                    thread.join()
        return report

    if extras:
        extras.start()
        air.start()
    try:
        while True:
            done = threading.Event()
            audio = Audio(history, extras and extras.muted)
            interruption = None
            started = time.monotonic()
            # Slot numbers reset after reconnection. Use a fresh numeric file ID.
            session = folder.name[7:] if not attempts else str(time.time_ns())
            try:
                report = run_once()
                report['reconnections'] = attempts
                break
            except (ValueError, RuntimeError, EOFError, OSError):
                if not owner or not interruption or phase == 'stopping':
                    raise
                if replay == 'replay-off':
                    # The recording has ended and there is no replay to refill.
                    event('ended')
                    return
                # Reconnect for replay only. Never restart a recording by itself.
                os.environ.pop('VESPER_START', None)
                attempts += 1
                consecutive = 1 if time.monotonic()-started > 15 else min(5,consecutive+1)
                try:
                    (folder/'recovery.json').write_text(json.dumps(dict(
                        count=attempts, last=interruption, saved=saved, at=time.time())))
                except OSError:
                    pass
                event('recovering')
                delay = .4*2**(consecutive-1)
                try:
                    resume = wait_for_window(folder, owner, hwnd, pid, delay, switching)
                except RuntimeError:
                    if not switching:
                        event('source')
                        raise
                    # The game has closed. Go on with the desktop.
                    target((0, 0, 0, 0))
                    resume = wait_for_window(folder, owner, 0, 0, delay, True)
                if not resume or (folder/'stop').exists():
                    event('ended')
                    return
    finally:
        if extras:
            extras.close()
            air.close()
    if not owner:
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
    parser.add_argument('--owner', type=int)
    args = parser.parse_args()
    if not re.fullmatch(r'window-[0-9]+', args.session) or (
            min(args.hwnd, args.pid, args.born) <= 0 and (args.hwnd or args.pid or args.born
            or os.environ.get('VESPER_AUTO_SWITCH') != '1')):
        parser.error('Invalid selection')
    folder = ROOT / 'runs' / args.session
    try:
        record(folder, args.hwnd, args.pid, args.born, owner=args.owner)
    except Exception:
        with (folder / 'events').open('a', encoding='ascii') as output:
            print('failed', file=output)
        raise
    finally:
        if args.owner and os.environ.get('VESPER_CLIP_IMAGE') == '1':
            try:
                (folder / 'overlay.rgba').unlink(missing_ok=True)
            except OSError:
                pass
