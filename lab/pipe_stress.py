"""Exercise the production transfer queue, disk writer and recovery on disposable clips."""
import argparse
import json
from pathlib import Path
import subprocess as sp
import tempfile
import threading
import time
from unittest.mock import patch

import replay


def trial(fixture, batch, fault=False, save=True):
    events = []
    original = replay.mux

    def writer(source, size, path, frames, length, **_):
        if fault and not events:
            # Exercise failed writes after consuming a prefix from a real lease.
            source.read(262144)
            time.sleep(.25)
            raise OSError(28, 'Injected disk-full result')
        return original(source, size, path, frames, length)

    with tempfile.TemporaryDirectory(dir=replay.ROOT/'runs') as work:
        with sp.Popen([replay.BIN/'pipe_stress.exe', fixture, 'save' if save else 'baseline'],
                      stdout=sp.PIPE, stderr=sp.PIPE, creationflags=replay.HIDDEN) as producer:
            watchdog = threading.Timer(80, producer.kill)
            watchdog.start()
            try:
                # Both leases stay outstanding until the producer reaches 93 s.
                timing = json.loads(producer.stderr.readline())
                start = time.perf_counter()
                with patch.object(replay, 'mux', writer):
                    report = replay.receive_live(producer.stdout, Path(work), events.append, batch)
                drained = 1000*(time.perf_counter()-start)
                if producer.wait(timeout=3):
                    raise RuntimeError('Native transfer failed')
            finally:
                watchdog.cancel()
                producer.stdout.close()
        expected = [] if not save else ['low-space' if fault else 'ready replay-10799.mp4',
                                        'ready replay-10829.mp4']
        if (events != expected or report['failed'] != int(fault)
                or report['saved'] != len(list(Path(work).glob('*.mp4')))
                or any(Path(work).glob('*.partial')) or report['live'] > timing['live']):
            raise ValueError('Failed recovery or incorrect clip publication')
        return dict(timing, events=events, batch=batch, live_after=report['live'],
                    ready_ms=[clip['ready_ms'] for clip in report['clips']], drain_ms=round(drained, 2))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('fixture', type=Path)
    args = parser.parse_args()
    print(json.dumps([trial(args.fixture, 262144, save=False), trial(args.fixture, 262144),
                      trial(args.fixture, 1048576), trial(args.fixture, 262144, fault=True)], indent=2))
