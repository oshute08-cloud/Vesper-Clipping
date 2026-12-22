"""P18. Check the stretched SDR transform on a synthetic 1920 by 1080 NV12 frame."""
from levels import BARS

W, H = 1920, 1080


def analyse_geometry(frame, width):
    if len(frame) != W * H * 3 // 2 or width not in (2560, 2293, 1920):
        raise ValueError('Unexpected dimensions')

    def pixel(x, y):
        uv = W * H + y // 2 * W + (x & ~1)
        return frame[y * W + x], frame[uv], frame[uv + 1]

    # Include the outermost samples. A wrong padding column can leave a
    # vertical line at the edge even when the patch centres look correct.
    errors = []
    for i, expected in enumerate([*BARS[:3], (235, 128, 128)]):
        errors.append(max(abs(v - ref)
                          for dx in range(32) for dy in range(32)
                          for v, ref in zip(pixel(W-1-dx if i & 1 else dx,
                                                  H-1-dy if i & 2 else dy), expected)))

    def extent(axis):
        indices = [i for i in range(-28, 28)
                   if frame[(540 + i * axis) * W + 960 + i * (1-axis)] >= 126]
        if not indices or len(indices) != indices[-1] - indices[0] + 1:
            raise ValueError('Missing or split reticle')
        return (indices[0] + indices[-1] + 1) / 2, len(indices)

    dx, span_x = extent(0)
    dy, span_y = extent(1)
    expected_x = (48 + width % 2) * W / width
    expected_y = 48 * H / 1440
    # Top-left red to background transition. Sample along both axes to
    # compare luma bounds to the even grid of chroma pairs.
    def boundary(vertical, plane):
        for i in range(0, 80, 2 if plane else 1):
            color = pixel(12, i) if vertical else pixel(i, 12)
            if color[plane] < (184 if plane else 50):
                return i
        raise ValueError('Missing red patch boundary')

    luma = [boundary(False, 0), boundary(True, 0)]
    chroma = [boundary(False, 2), boundary(True, 2)]
    expected = [64 * W / width, 64 * H / 1440]
    ok = (max(errors) <= 2 and max(abs(dx), abs(dy)) <= 1
          and abs(span_x - expected_x) <= 2 and abs(span_y - expected_y) <= 2
          and all(abs(y - ref) <= 1 and abs(c - y) <= 2
                  for y, c, ref in zip(luma, chroma, expected)))
    return dict(within_tolerance=ok, corner_max_error=errors, reticle_offset_px=[dx, dy],
                reticle_span_px=[span_x, span_y], red_luma_bounds=luma, red_chroma_bounds=chroma)
