"""Audit raw native H.264 against selection, source and driver-completion traces."""
import csv
import json
import re
import subprocess as sp

from levels import BARS
from measure import decode_stripe
from selection import distribution


def nal_types(packet):
    # Annex B prevents start-code emulation inside a payload.
    return [part[0] & 31 for part in packet.split(b'\x00\x00\x01')[1:] if part]


def check_packet(data, expected_idr):
    types = nal_types(data)
    if not ({1, 5} & set(types)):
        raise ValueError('Missing coded slice')
    if expected_idr != (5 in types):
        raise ValueError('Unexpected IDR cadence')
    if expected_idr and not (7 in types and 8 in types and types.index(7) < types.index(8) < types.index(5)):
        raise ValueError('Missing parameter sets before IDR')


def trace_rows(folder, path):
    with (folder / path).open() as f:
        for row in csv.DictReader(f):
            yield {key: int(value) for key, value in row.items()}


def audit(folder, meta, hz):
    enc = meta['encoder']
    frequency = meta['frequency']
    size, restart = enc['pool'], enc['reconfigure_every']
    if size not in (4, 6, 8) or frequency <= 0 or restart not in (0, 30):
        raise ValueError('Unexpected encoder configuration')
    ids = (folder / 'ids.bin').read_bytes()
    picks = [r for r in trace_rows(folder, 'selection.csv') if r['sample'] >= 0]
    stamps = [r['system_100ns'] for r in trace_rows(folder, 'wgc.csv')]
    presents = {r['slot']: r['before_qpc'] for r in trace_rows(folder, 'trace.csv') if not r['hresult']}
    if not (len(picks) == enc['packets'] == meta['converted'] == len(ids) // 20
            and picks and len(ids) % 20 == 0):
        raise ValueError('Packet and decode count mismatch')
    last_free = [0] * size
    times = {name: [] for name in ('selection_to_ready', 'submit_to_ready', 'stamp_to_ready',
                                   'present_to_ready', 'map', 'ready_to_release')}
    previous_ready = previous_release = idrs = resets = total = count = 0
    largest = 0
    with (folder / 'native.h264').open('rb') as stream:
        for row in trace_rows(folder, 'encode.csv'):
            i, index = row['sequence'], row['index']
            gen = i // restart if restart else 0
            if (i != count or i >= len(picks) or index != i % size or gen != row['generation']
                    or row['slot'] != picks[i]['slot']):
                raise ValueError('Invalid generation, slot or sequence')
            pick = picks[i]
            mapped, submitted, returned, ready, released = (row[key + '_qpc'] for key in
                ('map', 'submit', 'return', 'ready', 'released'))
            if not (last_free[index] <= mapped and pick['selected_qpc'] <= mapped <= submitted
                    <= returned <= pick['returned_qpc'] and returned <= ready <= released
                    and previous_ready <= ready and previous_release <= released):
                raise ValueError('Slot reused early or invalid completion order')
            if restart and i and i % restart == 0:
                resets += 1
                if mapped < previous_release:
                    raise ValueError('Old generation still live')
            last_free[index] = previous_release = released
            previous_ready = ready
            length = row['bytes']
            if not 0 < length <= 16 * 1024 * 1024:
                raise ValueError('Invalid packet length')
            data = stream.read(length)
            if len(data) != length:
                raise ValueError('Truncated packet')
            keyframe = i % (restart or 120) == 0
            check_packet(data, keyframe)
            idrs += keyframe
            largest = max(largest, length)
            total += length
            count += 1
            for key, dt in [('map', submitted - mapped), ('selection_to_ready', ready - pick['selected_qpc']),
                            ('submit_to_ready', ready - submitted), ('ready_to_release', released - ready)]:
                times[key].append(dt * 1000 / frequency)
            stamp = stamps[pick['sample']]
            times['stamp_to_ready'].append((ready * 10_000_000 - stamp * frequency) / (frequency * 10_000))
            slot = decode_stripe(ids[i*20:(i+1)*20], hz)
            if slot in presents:
                if presents[slot] > pick['selected_qpc']:
                    raise ValueError('Decoded source postdates selection')
                times['present_to_ready'].append((ready - presents[slot]) * 1000 / frequency)
        if stream.read(1) or count != len(picks) or resets != enc['stale_rejected']:
            raise ValueError('Incomplete packet or reconfiguration trace')
    if 'reconfigure_handles' in meta:
        handles = meta['reconfigure_handles']
        if len(handles) != resets or any(n <= 0 for n in handles):
            raise ValueError('Incomplete reconfiguration handle trace')
    return dict(idrs=idrs, resets=resets, bytes=total, max_packet=largest,
                **{key + '_ms': distribution(values) for key, values in times.items()})


def sps_timing(log):
    fields = {}
    for name in ('num_units_in_tick', 'time_scale', 'fixed_frame_rate_flag'):
        match = re.search(r'\b' + name + r'\s+[01]+\s+=\s+(\d+)', log)
        if not match:
            raise ValueError(f'Missing H.264 timing field {name}')
        fields[name] = int(match[1])
    fields['fixed_120'] = (fields['num_units_in_tick'] > 0 and fields['fixed_frame_rate_flag'] == 1 and
                           fields['time_scale'] == 240 * fields['num_units_in_tick'])
    return fields


def check_output(folder, ff, meta, hz):
    result = audit(folder, meta, hz)
    if meta.get('gpu_us') and any(meta['gpu_us']):
        result['transform_gpu_us'] = distribution(meta['gpu_us'])
    elif 'gpu_us' in meta or meta.get('gpu_disjoint'):
        result['transform_gpu_unavailable'] = 'disjoint' if meta.get('gpu_disjoint') else 'zero spans'
    clip = folder / 'native.h264'
    fields = dict(codec_name='h264', width=1920, height=1080, has_b_frames=0,
                  profile='High', level=51, pix_fmt='yuv420p', color_range='tv',
                  color_space='bt709', color_transfer='bt709', color_primaries='bt709')
    output = sp.check_output([ff.with_name('ffprobe.exe'), '-v', 'error', '-select_streams', 'v:0',
                              '-show_entries', 'stream=' + ','.join(fields), '-of', 'json', clip], timeout=15)
    stream, = json.loads(output)['streams']
    # Raw Annex B has no packet time base. Check the progressive sequence
    # header independently of FFmpeg's guessed input or normalized ID rate.
    header = sp.run([ff, '-nostdin', '-hide_banner', '-v', 'info', '-i', clip, '-frames:v', '1',
                     '-c', 'copy', '-bsf:v', 'trace_headers', '-f', 'null', '-'],
                    stderr=sp.PIPE, check=True, timeout=15).stderr
    result['sps'] = sps_timing(header.decode('utf-8', errors='replace'))
    result['stream'] = stream
    result['expected_format'] = result['sps']['fixed_120'] and all(stream.get(k) == v for k, v in fields.items())
    frame = sp.check_output([ff, '-nostdin', '-v', 'error', '-xerror', '-i', clip,
                             '-frames:v', '1', '-pix_fmt', 'yuv420p', '-f', 'rawvideo', '-'], timeout=15)
    def patch(x, y):
        uv = 1920 * 1080 + (y // 2) * 960 + x // 2
        return (frame[y * 1920 + x], frame[uv], frame[uv + 960 * 540])
    bars = [patch(160 + 320*i, 270) for i in range(6)]
    result['first_idr_bars'] = bars
    result['max_code_error'] = max(abs(a-b) for got, expected in zip(bars, BARS)
                                   for a, b in zip(got, expected))
    return result
