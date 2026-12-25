import ctypes as ct
import io
import json
from pathlib import Path
import struct
import subprocess as sp
import tempfile
import threading
import time
import unittest
from unittest import mock

import live_stream
from live_stream import Air, address, louder, scene_text, state
from live_stream import FFMPEG
from rtmp import Queue, Refused, Connection, Publisher, pack, tags, unpack
from sound import RATE, Track


def clock():
    k = ct.windll.kernel32
    a, b = ct.c_longlong(), ct.c_longlong()
    k.QueryPerformanceCounter(ct.byref(a))
    k.QueryPerformanceFrequency(ct.byref(b))
    return a.value/b.value


class FakeAudio:
    """A game that clicks at every whole second of the system clock."""

    def __init__(self):
        track = Track('Game')
        track.opened = track.live = True
        self.tracks = [track]
        self.stop = threading.Event()
        threading.Thread(target=self.play, args=(track,), daemon=True).start()

    def play(self, track):
        at = int(clock()*100)
        while not self.stop.is_set():
            time.sleep(max(0, (at+1)/100-clock()))
            start = at*RATE//100
            pcm = b''.join(struct.pack('<hh', *(2*[12000 if (start+i) % RATE < 240 else 0])) for i in range(480))
            track.append(at*100000, 0, 0, pcm, 12000)
            at += 1


class LiveTests(unittest.TestCase):
    def test_commands_survive_the_round_trip(self):
        values = ['connect', 1.0, {'app': 'live', 'ok': True, 'none': None}, None, 'ключ']
        self.assertEqual(unpack(b''.join(map(pack, values))), values)
        # Broken answers from a server never raise.
        for bad in (b'\2\xff\xff', b'\3\0', b'\x77', b'\0\1'):
            self.assertEqual(unpack(bad), [])

    def test_slow_network_drops_whole_groups(self):
        queue = Queue(1000)
        queue.put(18, 0, b'meta')
        queue.put(9, 0, b'\x17\0header')
        frames = [(b'\x17\1' if i % 60 == 0 else b'\x27\1')+bytes([i % 256]) for i in range(300)]
        for i, data in enumerate(frames):
            queue.put(9, i*1000//60, data)
        self.assertLessEqual(len(queue.items), 62)
        self.assertEqual(queue.items[0][2][0], 0x17)
        self.assertGreater(queue.dropped, 100)
        self.assertEqual(queue.headers[9], b'\x17\0header')
        # Nothing is out of order and no group has a hole.
        stamps = [item[1] for item in queue.items]
        self.assertEqual(stamps, sorted(stamps))

    def test_tags_stop_at_a_cut(self):
        tag = b'\x09'+(3).to_bytes(3, 'big')+b'\0\0\x10\1\0\0\0'+b'abc'+bytes(4)
        data = b'FLV\1\5\0\0\0\x09'+bytes(4)+tag+tag[:9]
        self.assertEqual(list(tags(io.BytesIO(data))), [(9, 0x1000010, b'abc')])

    def test_only_stream_addresses_are_used(self):
        self.assertTrue(address('twitch', 'rtmp://evil').startswith('rtmps://'))
        self.assertTrue(address('youtube', '').startswith('rtmps://'))
        self.assertEqual(address('custom', ' rtmp://127.0.0.1:1935/live/ '), 'rtmp://127.0.0.1:1935/live')
        for bad in ('', 'http://x/y', 'rtmp://a b/c', 'file:///c', 'rtmp://x/y?z', 'rtmp://u:p@host/app'):
            with self.assertRaises(ValueError):
                address('custom', bad)

    def test_scene_values_stay_on_their_line(self):
        text = scene_text(dict(game=True, mode=2, image='a\nhide 0', camera=dict(device='id\r\nmode 0', mirror=True)), True)
        lines = text.splitlines()
        self.assertEqual(lines[:3], ['mode 2', 'game 1', 'hide 1'])
        self.assertEqual(sum(line.startswith(('hide', 'mode')) for line in lines), 2)

    def test_louder_never_wraps(self):
        data = struct.pack('<4h', 30000, -30000, 100, -100)
        self.assertEqual(struct.unpack('<4h', louder(data, 200)), (32767, -32768, 200, -200))
        self.assertEqual(struct.unpack('<4h', louder(data, 50)), (15000, -15000, 50, -50))

    def test_recent_audio_matches_a_full_cut(self):
        track = Track('Game')
        for i in range(50):
            track.append(i*100000+10000000, 0, 0, bytes([i, 0])*960, 100)
        for start, count in ((RATE+100, 1920), (RATE-500, 1920), (RATE+23000, 1920), (RATE*3, 100)):
            self.assertEqual(track.recent(start, count), track.cut(start, count)[0])

    def test_connection_reports_each_change(self):
        """A receiver on this computer goes away and comes back."""
        events = []
        port = '19362'

        def receive():
            return sp.Popen([FFMPEG, '-v', 'error', '-listen', '1', '-i', f'rtmp://127.0.0.1:{port}/live/x',
                             '-f', 'null', '-'], stdin=sp.PIPE, stderr=sp.DEVNULL)
        source = sp.Popen([FFMPEG, '-v', 'error', '-re', '-f', 'lavfi', '-i', 'testsrc2=s=320x180:r=30', '-c:v',
                           'libx264', '-preset', 'ultrafast', '-g', '30', '-f', 'flv', 'pipe:1'],
                          stdout=sp.PIPE, stdin=sp.DEVNULL)
        receiver = receive()
        publisher = Publisher(f'rtmp://127.0.0.1:{port}/live', 'k', events.append, waits=(.3,))
        reader = threading.Thread(target=publisher.read, args=(source.stdout,), daemon=True)
        reader.start()
        try:
            until = time.monotonic()+15
            while 'live' not in events and time.monotonic() < until:
                time.sleep(.05)
            time.sleep(1)
            receiver.kill()
            receiver.wait()
            time.sleep(1)
            receiver = receive()
            while events.count('live') < 2 and time.monotonic() < until:
                time.sleep(.05)
            time.sleep(1)
            self.assertEqual(events.count('live'), 2, events)
            self.assertIn('lost', events[events.index('live'):])
        finally:
            began = time.monotonic()
            publisher.close()
            source.kill()
            source.communicate()
            receiver.kill()
            receiver.communicate()
            self.assertLess(time.monotonic()-began, 8)

    def test_the_sound_of_the_pc_never_reaches_a_stream(self):
        import ctypes as ct
        from sound import RATE, Track
        track = Track('Game')
        loud = b'\x00\x10'*960
        now, freq = ct.c_int64(), ct.c_int64()
        ct.windll.kernel32.QueryPerformanceFrequency(ct.byref(freq))

        def clock():
            ct.windll.kernel32.QueryPerformanceCounter(ct.byref(now))
            return now.value*RATE//freq.value
        track.take('pc', True)
        at = clock()
        track.append(at*10000000//RATE, 0, 0, loud, 4096)
        self.assertFalse(any(track.recent(at, 480)))
        self.assertTrue(any(track.cut(at, 480)[0]))
        track.take('game', False)
        # What was heard before the game stays private.
        self.assertFalse(any(track.recent(at, 480)))
        at = clock()+RATE//10
        track.append(at*10000000//RATE, 0, 0, loud, 4096)
        self.assertTrue(any(track.recent(at, 480)))
        # The silence between two sources is not missing sound.
        self.assertEqual(track.cut(at-4000, 4480)[1], 0)

    def test_a_long_stream_survives_many_refusals(self):
        """Each drop is followed by refusals until the old connection ends."""
        events, plan = [], ([None]+[Refused()]*6)*3

        class Link:
            socket = io.BytesIO()

            def __init__(self, *_):
                step = plan.pop(0) if plan else Refused()
                if step:
                    raise step
        with mock.patch('rtmp.Connection', Link), mock.patch.object(Publisher, 'pump', side_effect=ConnectionError):
            publisher = Publisher('rtmp://127.0.0.1/live', 'k', events.append, waits=(0,))
            publisher.thread.join(5)
        self.assertEqual(events.count('live'), 3)
        self.assertEqual(events[-1], 'refused')

    def test_a_silent_server_never_hangs_the_end(self):
        import socket
        with socket.socket() as server:
            server.bind(('127.0.0.1', 0))
            server.listen()
            with self.assertRaises((OSError, ConnectionError, Refused)):
                Connection(f'rtmp://127.0.0.1:{server.getsockname()[1]}/live', 'k', timeout=.5)

    def test_rehearsal_keeps_sound_on_the_clock(self):
        """The whole chain without a network: scene, sound, mute and the file."""
        with tempfile.TemporaryDirectory() as temp:
            folder = Path(temp)/'window-1'
            folder.mkdir()
            out = Path(temp)/'rehearsal.mp4'
            air = Air(folder)
            audio = FakeAudio()
            wish = dict(on=True, start=1, file=str(out), seconds=5, kilobits=6000, routes=dict(Game=100, Mic=80),
                        scene=dict(game=False))
            (folder/'air.json').write_text(json.dumps(wish))
            air.attach(0, audio)
            air.start()
            try:
                until = time.monotonic()+25
                found = {}
                began = 0
                while found.get('state') != 'ended' and time.monotonic() < until:
                    time.sleep(.05)
                    if air.show and air.show.start:
                        began = air.show.start
                    try:
                        found = json.loads((folder/'air.state').read_text())
                    except (OSError, ValueError):
                        pass
                self.assertEqual(found.get('state'), 'ended', found)
            finally:
                audio.stop.set()
                air.close()
            info = json.loads(sp.check_output([live_stream.FFMPEG.with_name('ffprobe.exe'), '-v', 'error', '-show_entries',
                                               'stream=codec_name,nb_frames,color_space', '-of', 'json', out]))
            self.assertEqual(info['streams'][0]['nb_frames'], '300')
            self.assertEqual(info['streams'][0]['color_space'], 'bt709')
            pcm = sp.check_output([FFMPEG, '-v', 'error', '-i', out, '-map', '0:a', '-ac', '1', '-ar', str(RATE),
                                   '-f', 's16le', 'pipe:1'])
            samples = memoryview(pcm).cast('h')
            clicks, at = [], 0
            while at < len(samples):
                if abs(samples[at]) > 4000:
                    clicks.append(at/RATE)
                    at += RATE//2
                at += 1
            self.assertGreaterEqual(len(clicks), 4)
            freq = ct.c_longlong()
            ct.windll.kernel32.QueryPerformanceFrequency(ct.byref(freq))
            for click in clicks:
                # Where the first frame started plus the click is a whole second.
                off = (began/freq.value+click+.5) % 1-.5
                self.assertLess(abs(off), .012, clicks)

    def test_state_file_is_always_whole(self):
        with tempfile.TemporaryDirectory() as temp:
            state(Path(temp), state='live', dropped=3)
            self.assertEqual(json.loads((Path(temp)/'air.state').read_text()), dict(state='live', dropped=3))


if __name__ == '__main__':
    unittest.main()
