import io
import json
import subprocess as sp
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import replay
from selected import StatusFile


def payload(slot, data=b'0123456789'):
    start = max(0, slot+1-7200)//120*120
    stamp = 1000+slot*100
    header = f'LIVE {start} {slot} {len(data)} {stamp} {stamp+1} 1000 12000\n'
    return header.encode() + data


def stream(count, *clips):
    report = dict(converted=count, encoder=dict(packets=count), slots=count)
    return io.BytesIO(b''.join(clips) + b'END 65536 65536\n' + json.dumps(report).encode())


class Continuous(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.folder = Path(temp.name)
        self.events = []

    def receive(self, pipe):
        return replay.receive_live(pipe, self.folder, self.events.append)

    def success(self, source, size, dest, frames, batch, fps=120):
        self.assertEqual(source.read(size+1), b'0123456789')
        ticks = replay.ticks()
        return dict(file=dest.name, frames=frames,
                    qpc=dict.fromkeys(('writer', 'muxed', 'flushed', 'validated', 'published'), ticks))

    def test_status_retries_only_latest_after_disk_failure(self):
        status = StatusFile(self.folder)
        path = self.folder / 'events'
        status.flush('armed')
        with patch.object(Path, 'write_text', side_effect=OSError(28, 'disk full')):
            status.flush('request accepted')
            status.flush('low-space')
        self.assertEqual(path.read_text(), 'armed')
        status.flush()
        self.assertEqual(path.read_text(), 'low-space')
        self.assertIsNone(status.pending)

    def test_past_two_minutes_and_bounded_report(self):
        slots = range(360000, 360160)
        with patch.object(replay, 'mux', self.success):
            result = self.receive(stream(360160, *(payload(i) for i in slots)))
        self.assertEqual(result['saved'], 160)
        self.assertEqual(len(result['clips']), 128)
        self.assertEqual(result['clips'][-1]['frames'], 7240)

    def test_replay_restarted_during_recording(self):
        def clip(first, floor, slot=9839):
            stamp = 1000+slot*100
            return f'LIVE {first} {slot} 10 {stamp} {stamp+1} 1000 12000 {floor}\n'.encode()+b'0123456789'
        with patch.object(replay, 'mux', self.success):
            result = self.receive(stream(9840, clip(9600, 9600)))
            self.assertEqual(result['clips'][0]['frames'], 240)
            # The older range, or an unaligned start, must not pass as a clip.
            for bad in (clip(2640, 9600), clip(9600, 0), clip(9601, 9601)):
                with self.assertRaises(ValueError):
                    self.receive(stream(9840, bad))

    def test_custom_clock_and_history(self):
        for fps, history in [(30,15), (60,120), (144,30), (240,60)]:
            slot = (history+5)*fps+3
            stamp = 1000+slot*100
            header = f'LIVE {5*fps} {slot} 10 {stamp} {stamp+1} 1000 {fps*100}\n'
            with patch.object(replay, 'mux', self.success):
                result = replay.receive_live(stream(slot+1, header.encode()+b'0123456789'),
                                             self.folder, self.events.append, fps=fps, history=history)
            self.assertEqual(result['clips'][0]['frames'], history*fps+4)

    def test_partial_write_then_retry(self):
        def write(source, *args, **kwargs):
            if not self.events:
                source.read(3)
                raise BrokenPipeError()
            return self.success(source, *args, **kwargs)
        with patch.object(replay, 'mux', write):
            result = self.receive(stream(14431, payload(14400), payload(14430)))
        self.assertEqual(self.events, ['save-failed', 'ready replay-14430.mp4'])
        self.assertEqual((result['saved'], result['failed']), (1, 1))

    def test_same_slot_in_two_sessions_has_distinct_library_names(self):
        with patch.object(replay, 'mux', self.success):
            for session in ('1234', '5678'):
                replay.receive_live(stream(200, payload(100)), self.folder,
                                    self.events.append, session=session)
        self.assertEqual(self.events, ['ready Vesper-1234-100.mp4', 'ready Vesper-5678-100.mp4'])

    def test_disk_full_then_retry(self):
        with patch.object(replay.shutil, 'disk_usage', side_effect=[OSError(28, 'full'),
                                                                  replay.shutil.disk_usage(self.folder)]), \
                patch.object(replay, 'mux', self.success):
            self.receive(stream(200, payload(1), payload(10)))
        self.assertEqual(self.events, ['low-space', 'ready replay-10.mp4'])

    def test_stall_and_bad_mux(self):
        for failure in [sp.TimeoutExpired('mock', 30), ValueError('bad stream')]:
            with patch.object(replay, 'mux', side_effect=failure):
                result = self.receive(stream(120, payload(110)))
            self.assertEqual(result['saved'], 0)
            self.assertEqual(result['failed'], 1)

    def test_bad_time_fails_closed(self):
        with self.assertRaises(ValueError):
            self.receive(io.BytesIO(payload(10).replace(b'2000 ', b'2010 ')))
        self.assertFalse(self.events)

    def test_truncated_payload_is_fatal(self):
        with patch.object(replay, 'mux', side_effect=RuntimeError()), self.assertRaises(EOFError):
            self.receive(io.BytesIO(payload(10)[:-2]))
