"""Picture styles for exports that are meant to be watched, not edited again.

A look changes the frame, colour, speed or file size. It always encodes the
picture and carries one mixed sound track, which is what chat apps and phones
play. The recording and plain cuts never pass through here.
"""
from array import array
import json
from pathlib import Path
import shutil

from join_parts import LOCAL, require, run
from replay import BIN, PROBE

SHAPES = {'wide': (16, 9), 'tall': (9, 16), 'square': (1, 1), 'portrait': (4, 5)}
HEIGHTS = (720, 1080, 1440, 2160)
RATES = (30, 60, 120)
# Short side, and the video bitrate that still looks right at 60 fps.
LADDER = ((1080, 5500), (720, 2200), (540, 1200), (480, 0))
LEAST = 350
AUDIO = 128
# The colour table has this many steps for each of red, green and blue.
GRID = 33
TOOL = BIN/'enhance.exe'
FONT = Path('C:/Windows/Fonts/seguisb.ttf')


class TooLong(Exception):
    """The chosen file size cannot hold this much video."""


def number(value, low, high):
    value = float(value)
    require(low <= value <= high)
    return value


def read(look):
    """Check every setting and fill in the ones that were left alone."""
    known = dict(shape='wide', blurred=False, height=1080, rate=60, megabytes=0, zoom=100, x=50, y=50,
                 sharpen=0, speed=100, blur=0, rtx=True, caption='', place=88, lut='', av1=False)
    require(set(look) <= set(known))
    look = known | look
    require(look['shape'] in SHAPES and look['height'] in HEIGHTS and look['rate'] in RATES)
    for key, low, high in [('megabytes', 0, 4000), ('zoom', 100, 300), ('x', 0, 100), ('y', 0, 100),
                           ('sharpen', 0, 100), ('speed', 25, 200), ('blur', 0, 200), ('place', 0, 100)]:
        look[key] = number(look[key], low, high)
    look['caption'] = str(look['caption']).strip()[:120]
    for key in ('blurred', 'rtx', 'av1'):
        look[key] = bool(look[key])
    require(isinstance(look['lut'], str) and len(look['lut']) in (0, GRID**3*12))
    return look


def even(value):
    return max(2, round(value/2)*2)


def canvas(shape, short):
    """Output size from the shape and its shorter side."""
    w, h = SHAPES[shape]
    return (even(short*w/h), short) if w >= h else (short, even(short*h/w))


def budget(megabytes, seconds):
    """Video kilobits a second, short side and rate for a size limit."""
    kilobits = megabytes*8000*.955/seconds - AUDIO
    if kilobits < LEAST:
        raise TooLong()
    kilobits = min(kilobits, 40000)
    short = next(s for s, need in LADDER if kilobits >= need)
    return int(kilobits), short, 60 if kilobits >= 1800 else 30


def finisher(look, size, spans, fps, rate, total, work):
    """Arguments for the GPU tool and the size it makes, or None if the
    recorded frames already are what is wanted."""
    width, height = size
    ratio, zoom = width/height, look['zoom']/100
    if look['blurred'] and abs(ratio-16/9) > .01:
        # The whole width of the recording, between blurred edges.
        crop_w, crop_h, height = 1920/zoom, 1080/zoom, even(width*9/16)
    else:
        # The largest area with the output's shape, then closer by the zoom.
        crop_w, crop_h = (1920, 1920/ratio) if ratio > 16/9 else (1080*ratio, 1080)
        crop_w, crop_h = crop_w/zoom, crop_h/zoom
    crop_w, crop_h = even(crop_w), even(crop_h)
    left, top = (round((full-part)*at/100) for full, part, at in
                 [(1920, crop_w, look['x']), (1080, crop_h, look['y'])])
    step = fps*look['speed']/100/rate
    if ((crop_w, crop_h, width, height, step % 1) == (1920, 1080, 1920, 1080, 0)
            and not (look['blur'] or look['lut'] or look['sharpen'])):
        return None, size
    joins, at = [], 0
    for a, b in spans[:-1]:
        at += b-a
        joins.append(at)
    args = [TOOL, 'in', '1920,1080', 'out', f'{width},{height}', 'crop', f'{left},{top},{crop_w},{crop_h}',
            'step', repr(step), 'shutter', repr(step*look['blur']/100), 'frames', total,
            'sharpen', look['sharpen']/100, 'scaler', 'rtx' if look['rtx'] else 'clean']
    if joins:
        # Nothing moves from one side of a cut to the other.
        args += ['cuts', ','.join(map(str, joins))]
    if look['lut']:
        table = array('H', bytes.fromhex(look['lut']))
        (work/'grade').write_bytes(array('f', (v/65535 for v in table)).tobytes())
        args += ['lut', work/'grade']
    return list(map(str, args)), (width, height)


def plain(args, work):
    """FFmpeg filters that stand in for the GPU tool where it cannot run.

    Blur becomes an average of whole frames, and enlarging is ordinary.
    """
    given = dict(zip(args[1::2], args[2::2]))
    x, y, w, h = given['crop'].split(',')
    width, height = given['out'].split(',')
    steps = []
    mixed = min(64, round(float(given['shutter'])))
    if mixed > 1:
        steps.append(f'tmix=frames={mixed}')
    steps += [f'crop={w}:{h}:{x}:{y}', f'scale={width}:{height}:flags=lanczos']
    if 'lut' in given:
        table = array('f', Path(given['lut']).read_bytes())
        rows = (f'{table[i]:.6f} {table[i+1]:.6f} {table[i+2]:.6f}' for i in range(0, len(table), 3))
        (work/'grade.cube').write_text(f'LUT_3D_SIZE {GRID}\n'+'\n'.join(rows)+'\n', encoding='ascii')
        # The same colour matrix both ways, whatever the size of the picture.
        steps += ['scale=in_color_matrix=bt709:in_range=tv,format=gbrp10le', 'lut3d=grade.cube:interp=tetrahedral',
                  'scale=out_color_matrix=bt709:out_range=tv,format=yuv420p']
    if float(given['sharpen']):
        steps.append(f"unsharp=5:5:{float(given['sharpen'])}:5:5:0")
    return ','.join(steps)


def frame_filters(look, size, inner, work):
    """What is left between finished frames and the encoder."""
    width, height = size
    chain = []
    if inner != size:
        chain.append(f'split[back][front];[back]crop={even(inner[1]*width/height)}:{inner[1]},'
                     f'scale={even(width/8)}:{even(height/8)},'
                     f'gblur=sigma=6,scale={width}:{height},eq=brightness=-.1[soft];'
                     '[soft][front]overlay=(W-w)/2:(H-h)/2')
    if look['caption']:
        # Relative names need no escaping. FFmpeg runs inside the work folder.
        shutil.copyfile(FONT, work/'caption.ttf')
        text = look['caption']
        letters = min(width, height)*.052
        room = int(width*.86/(letters*.54))
        lines, line = [], ''
        for word in text.split():
            if line and len(line)+1+len(word) > room:
                lines.append(line)
                line = word
            else:
                line = f'{line} {word}'.strip()
        (work/'caption.txt').write_text('\n'.join([*lines, line]), encoding='utf-8', newline='\n')
        chain.append(f"drawtext=fontfile=caption.ttf:textfile=caption.txt:expansion=none:fontsize={letters:.0f}:"
                     f"fontcolor=white:borderw={max(2, round(letters*.07))}:bordercolor=black@.75:line_spacing=6:"
                     f"text_align=C:x=(w-text_w)/2:y=(h-text_h)*{look['place']/100:.3f}")
    chain.append('format=yuv420p')
    return ','.join(chain)


def tempo(speed):
    """Change the pace of sound without its pitch. One step goes to half speed."""
    steps = []
    while speed < .5:
        steps.append('atempo=.5')
        speed /= .5
    return ','.join([*steps, f'atempo={speed}'])


def encoder(kilobits, rate, short, av1=False):
    # Ten bits keep skies smooth, also when the source has eight.
    args = ['-c:v', 'av1_nvenc', '-preset', 'p5', '-tune', 'hq', '-highbitdepth', '1', '-g', str(rate*2),
            '-spatial-aq', '1', '-rc-lookahead', '16', '-rc', 'vbr'] if av1 else [
            '-c:v', 'h264_nvenc', '-preset', 'p5', '-tune', 'hq', '-profile:v', 'high', '-g', str(rate*2),
            '-spatial-aq', '1', '-rc-lookahead', '16', '-bf', '2', '-rc', 'vbr']
    if kilobits:
        return [*args, '-multipass', 'fullres', '-b:v', f'{kilobits}k', '-maxrate', f'{kilobits*3//2}k',
                '-bufsize', f'{kilobits*2}k']
    ceiling = {720: 20, 1080: 40, 1440: 70, 2160: 130}[short]
    return [*args, '-cq', '28' if av1 else '21', '-b:v', '0', '-maxrate', f'{ceiling}M', '-bufsize', f'{ceiling*2}M']


def check(path, size, rate, frames, sound, av1=False):
    """Read the result back before it gets its final name."""
    streams = json.loads(run([PROBE, '-v', 'error', *LOCAL, '-count_packets', '-show_entries',
                              'stream=codec_type,codec_name,width,height,avg_frame_rate,nb_read_packets,duration',
                              '-of', 'json', path], timeout=300))['streams']
    video, audio = streams[0], streams[1:]
    require((video['codec_name'], video['width'], video['height']) == ('av1' if av1 else 'h264', *size))
    require(abs(int(video['nb_read_packets'])-frames) <= 2 and len(audio) == int(sound))
    for a in audio:
        require(a['codec_name'] == 'aac' and abs(float(a['duration'])-frames/rate) < .1)
