"""Optional helpers around one capture session: extra shortcuts, bookmarks,
shorter clips, microphone mute, save sounds and notes for the Library.

They live in the supervisor, so they keep working while the window is closed to
the tray, and they never touch the game or the capture process. Everything is
off unless the app asks for it.
"""
from collections import deque
import ctypes as ct
import io
import json
import math
import os
from pathlib import Path
import struct
import threading
import time
import wave

from replay import ticks

ACTIONS = ('short', 'record', 'mark', 'mute', 'shot')
NOTES_LIMIT = 4_000_000


def bindings(text):
    """Read `short=2167,mark=...`. Values hold the key and its modifiers."""
    keys = {}
    for item in filter(None, text.split(',')):
        name, _, value = item.partition('=')
        if name in ACTIONS and value.isascii() and value.isdigit():
            value = int(value)
            key, mods = value & 255, value >> 8
            if 0 < value < 2048 and 0x30 <= key <= 0x79 and value not in keys.values():
                keys[name] = value
    return keys


def tone(notes, level=.16):
    """A short soft sound as WAV bytes. `notes` are (hertz, seconds)."""
    rate = 48000
    samples = []
    for hertz, seconds in notes:
        count = int(rate*seconds)
        for i in range(count):
            # Quick attack and a natural decay, without clicks.
            shape = min(1, i/240)*math.exp(-5*i/count)*min(1, (count-i)/240)
            samples.append(int(32767*level*shape*math.sin(2*math.pi*hertz*i/rate)))
    data = io.BytesIO()
    with wave.open(data, 'wb') as out:
        out.setnchannels(1)
        out.setsampwidth(2)
        out.setframerate(rate)
        out.writeframes(struct.pack(f'<{len(samples)}h', *samples))
    return data.getvalue()


SOUNDS = {
    'saved': [(784, .07), (1175, .16)],
    'record-on': [(587, .07), (880, .14)],
    'record-off': [(880, .07), (587, .14)],
    'mark': [(1319, .09)],
    'mute': [(440, .1)],
    'unmute': [(660, .1)],
    'shot': [(1568, .05), (1319, .05)],
    'refused': [(220, .12), (220, .12)],
}


class Extras:
    def __init__(self, session, event=lambda message: None, env=os.environ):
        self.session = session
        self.event = event
        self.keys = bindings(env.get('VESPER_KEYS', ''))
        seconds = env.get('VESPER_SHORT', '')
        self.short_seconds = int(seconds) if seconds in ('10', '15', '20', '30') else 15
        self.chime = env.get('VESPER_CHIME') == '1'
        self.game = ' '.join(env.get('VESPER_GAME', '').split())[:80]
        notes = env.get('VESPER_NOTES')
        self.notes = Path(notes) if notes else None
        self.marks = deque(maxlen=512)
        self.muted = threading.Event()
        self.short = threading.Event()
        self.thread = None
        self.thread_id = 0
        self.failed = []
        self.sounds = {}

    # Shortcuts
    def start(self):
        if self.keys:
            ready = threading.Event()
            self.thread = threading.Thread(target=self.listen, args=(ready,), daemon=True)
            self.thread.start()
            ready.wait(2)
            if self.failed:
                self.event('extra-keys '+' '.join(self.failed))

    def listen(self, ready):
        from ctypes import wintypes
        user = ct.WinDLL('user32')
        self.thread_id = ct.WinDLL('kernel32').GetCurrentThreadId()
        message = wintypes.MSG()
        user.PeekMessageW(ct.byref(message), None, 0, 0, 0)
        names = {}
        for i, (name, value) in enumerate(self.keys.items(), 1):
            if user.RegisterHotKey(None, i, 0x4000 | value >> 8, value & 255):
                names[i] = name
            else:
                self.failed.append(name)
        ready.set()
        try:
            while user.GetMessageW(ct.byref(message), None, 0, 0) > 0:
                if message.message == 0x312 and message.wParam in names:
                    self.act(names[message.wParam])
        finally:
            for i in names:
                user.UnregisterHotKey(None, i)

    def close(self):
        if self.thread and self.thread_id:
            ct.windll.user32.PostThreadMessageW(self.thread_id, 0x12, 0, 0)
            self.thread.join(timeout=2)

    def signal(self, action, on=None):
        """Use one of the worker's named events. Without `on`, read it."""
        kernel = ct.windll.kernel32
        kernel.OpenEventW.restype = ct.c_void_p
        handle = kernel.OpenEventW(0x100002, False, f'Local\\Vesper-{self.session}-{action}')
        if not handle:
            return None
        handle = ct.c_void_p(handle)
        try:
            if on is None:
                return kernel.WaitForSingleObject(handle, 0) == 0
            return bool((kernel.SetEvent if on else kernel.ResetEvent)(handle))
        finally:
            kernel.CloseHandle(handle)

    def act(self, name):
        if name == 'mark':
            self.marks.append(ticks())
            self.event('mark')
            self.play('mark')
        elif name == 'mute':
            muted = not self.muted.is_set()
            (self.muted.set if muted else self.muted.clear)()
            self.event('mic-muted' if muted else 'mic-on')
            self.play('mute' if muted else 'unmute')
        elif name == 'short':
            self.short.set()
            if not self.signal('save', True):
                self.short.clear()
                self.play('refused')
        elif name == 'shot':
            if not self.signal('shot', True):
                self.play('refused')
        elif name == 'record':
            on = self.signal('record')
            if on is None or not self.signal('record', not on):
                self.play('refused')
            # The worker answers with its own event, which plays the sound.

    # Feedback
    def play(self, name):
        if not self.chime:
            return

        def sound():
            import winsound
            try:
                data = self.sounds.setdefault(name, tone(SOUNDS[name]))
                winsound.PlaySound(data, winsound.SND_MEMORY | winsound.SND_NODEFAULT)
            except RuntimeError:
                pass
        threading.Thread(target=sound, daemon=True).start()

    def hear(self, message):
        """Follow the session's own events."""
        if message.startswith('request '):
            accepted = message == 'request accepted'
            if not accepted:
                self.short.clear()
            self.play('saved' if accepted else 'refused')
        elif message == 'shot':
            self.play('shot')
        elif message == 'part-on':
            self.play('record-on')
        elif message in ('part-off', 'part-timed'):
            self.play('record-off')
        elif message in ('save-failed', 'low-space', 'part-failed', 'shot-failed'):
            self.play('refused')

    # Clips
    def shorten(self, first, last, fps):
        """The first frame to keep, for a save asked for with the short key."""
        if not self.short.is_set():
            return first
        self.short.clear()
        return max(first, (last+1-self.short_seconds*fps)//fps*fps)

    def note(self, file, first, last, origin, freq, fps):
        """Remember the game and the bookmarks of a saved file."""
        if not self.notes:
            return
        marks = []
        for mark in list(self.marks):
            slot = (mark-origin)*fps//freq
            if first <= slot <= last:
                marks.append(round((slot-first)/fps, 3))
        if not self.game and not marks:
            return
        line = dict(file=file, at=int(time.time()))
        if self.game:
            line['game'] = self.game
        if marks:
            line['marks'] = marks
        try:
            if self.notes.exists() and self.notes.stat().st_size > NOTES_LIMIT:
                return
            self.notes.parent.mkdir(parents=True, exist_ok=True)
            with self.notes.open('a', encoding='utf-8', newline='\n') as out:
                out.write(json.dumps(line, ensure_ascii=False)+'\n')
        except OSError:
            # Notes are a convenience. The clip is already safe.
            pass
