# M4 · Capture composition

Open **Capture → Clip framing** with replay stopped. The three local slots hold independent framing settings. Apply saves the slots and activates the selected one. Discard, Esc or leaving Capture drops the draft. Reset restores the original full-window stretch for the selected slot. Preview can stay disabled while editing.

- Stretch scales the window to 1920 × 1080. Fit keeps its aspect ratio with black bars. Fill crops to 16∶9.
- Zoom ranges from 100 to 300%. X and Y choose the anchor within the available crop or letterbox space. At 50% the picture is centred.
- The clip layout is frozen when replay starts. A size change recomputes the rectangles when the capture worker reconnects. Existing files and the simulated Live scene are unaffected.

The UI and native worker share `lab/framing.h`. DWM applies a source rectangle to the selected window preview. The compute path uses a constant buffer for framed clips and compiles out framing for an identity mapping. The video processor handles odd input sizes. The preview uses window thumbnails, so WGC and DWM can disagree about window borders. This is not an encoded-frame preview.

## Replay recovery

Use **Library → My clips → Recover saves** with capture stopped. The background worker checks only new Vesper partials with a v1 filename in the selected folder. The name records the expected frame count, frame rate and source mask, without device identities. Wait at least one minute after an interruption. The worker checks the video grid, keyframe, boundary decoding and expected AAC streams before a non-replacing rename. It leaves new, invalid, conflicting or changing files alone. A complete file can survive interrupted validation or publication. This cannot recover a truncated MP4, a lost RAM buffer or an earlier build's unlabelled files.

The writer checks free space using the snapshot size, expected AAC streams and duration. The check does not reserve disk space against other applications. Long recording will need a separate segmented writer and recovery index.

## Deferred validation

Pending checks include interrupted saves, disk exhaustion, collisions, odd dimensions, ultrawide and portrait framing, GPU shader compilation at runtime, crop fidelity, preview alignment across DPI settings, slot persistence and gameplay cost. Shared texture subscriptions, camera and image layers, the separate Live compositor and long recording are still pending.
