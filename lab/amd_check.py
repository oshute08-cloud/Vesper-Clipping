"""Records a window through lab/amd_encoder.h and a stand-in for AMD's library,
which can also misbehave. This shows that the calls fit and that Windows' way
takes over. It says nothing about real AMD cards. About a minute, no focus.

    VESPER_BIN=target/amdbox python -B lab/amd_check.py
"""
import json
import os
import re
import subprocess as sp

import upright_check as uc
from replay import BIN, FF, HIDDEN

# This folder is laid out like an installed copy, so sessions run in it.
uc.ROOT = BIN.resolve()
LOG = uc.ROOT/'runs'/'stand-in.txt'


def film(rate):
    """One second of pictures that were encoded before."""
    path = uc.ROOT/f'stand-{rate}.h264'
    if not path.exists():
        params = 'aud=1:repeat-headers=1:sliced-threads=0:slices=1'
        sp.run([FF, '-v', 'error', '-f', 'lavfi', '-i', f'testsrc2=s=1920x1080:r={rate}:d=1', '-pix_fmt', 'yuv420p', '-c:v', 'libx264', '-profile:v',
             'high', '-preset', 'veryfast', '-crf', '24', '-bf', '0', '-g', str(rate), '-sc_threshold', '0', '-x264-params', params, '-f', 'h264', path], check=True, creationflags=HIDDEN)
    return str(path)


def attempt(faults, quality='20', adaptive='0', profile='120,40,15', lines=1080, seconds=2.5):
    LOG.unlink(missing_ok=True)
    os.environ.update(STAND=faults, STAND_LOG=str(LOG), STAND_H264=film(int(profile.split(',')[0])), VESPER_ENCODER='amd',
                      VESPER_QUALITY=quality, VESPER_ADAPTIVE=adaptive)
    try:
        size, _, _ = uc.record(1920, 1080, seconds=seconds, profile=profile, lines=lines, at=(0, 0))
        name = uc.record.report['native']['encoder']
        name.setdefault('name', 'NVIDIA')
    except RuntimeError as error:
        size, name = None, {'name': str(error)[-150:]}
    text = LOG.read_text() if LOG.exists() else ''
    runs = [dict(re.findall(r'(\w+)=(\S+)', line)) for line in text.splitlines() if line.startswith('INIT')]
    return size, name, runs, text


def main():
    size, name, runs, text = attempt('ok')
    print('   ', json.dumps(name))
    assert size == (1920, 1080) and name['name'].startswith('AMD AMF 1.5') and name['unknown_options'] == 0, name
    last = runs[-1]
    wanted = dict(Usage='0', QualityPreset='1', Profile='100', FrameRate='120/1', RateControlMethod='2', TargetBitrate='40000000',
                  PeakBitrate='40000000', MinQP='20', IDRPeriod='120', EnableVBAQ='0', FillerDataEnable='0', BPicturesPattern='0')
    wrong = {k: (v, last.get(k)) for k, v in wanted.items() if last.get(k) != v}
    assert len(runs) == 2 and not wrong, wrong
    # The settings of Vesper arrive.
    _, name, runs, _ = attempt('late waits', quality='0', adaptive='1', profile='60,60,15')
    last = runs[-1]
    assert name['name'].startswith('AMD') and name['waits'] == 1, name
    assert (last['RateControlMethod'], last['EnableVBAQ'], last['FrameRate'], last['PeakBitrate'], last['IDRPeriod']) == ('1', '1', '60/1', '60000000', '60'), last
    for faults, check in [('headless', lambda n: n['added_headers'] > 1), ('full', lambda n: n['busy'] > 0), ('old', lambda n: n['unknown_options'] >= 3),
                          ('plain', lambda n: True)]:
        size, name, _, _ = attempt(faults)
        assert size == (1920, 1080) and name['name'].startswith('AMD') and check(name), (faults, name)
        print('    AMD, although', faults, '-', name['packets'], 'pictures')
    # Another encoder takes over where AMD's cannot start.
    for faults in 'refuse', 'dead', 'mixed':
        size, name, _, _ = attempt(faults)
        assert size == (1920, 1080) and not name['name'].startswith('AMD'), (faults, name)
        print('    Windows, because', faults, '-', name['name'])
    # It dies after two seconds. The replay starts again without it.
    size, name, _, text = attempt('die-240', seconds=6)
    assert size == (1920, 1080) and not name['name'].startswith('AMD') and text.count('INIT') == 2, (name, text)
    print('    Windows, after AMD died -', name['name'])
    print('PASSED')


if __name__ == '__main__':
    main()
