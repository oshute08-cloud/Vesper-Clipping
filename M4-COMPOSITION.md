# M4 · Capture composition

Open **Capture → Clip framing** with replay stopped. The three local slots hold independent framing settings. Apply saves the slots and activates the selected one. Discard, Esc or leaving Capture drops the draft. Reset restores the original full-window stretch for the selected slot. Preview can stay disabled while editing.

- Stretch scales the window to 1920 × 1080. Fit keeps its aspect ratio with black bars. Fill crops to 16∶9.
- Zoom ranges from 100 to 300%. X and Y choose the anchor within the available crop or letterbox space. At 50% the picture is centred.
- The clip layout is frozen when replay starts. A size change recomputes the rectangles when the capture worker reconnects. Existing files and the simulated Live scene are unaffected.

The UI and native worker share `lab/framing.h`. DWM applies a source rectangle to the selected window preview. The compute path uses a constant buffer for framed clips and compiles out framing for an identity mapping. The video processor handles odd input sizes. The preview uses window thumbnails, so WGC and DWM can disagree about window borders. This is not an encoded-frame preview.

## Segmented recording

**Capture → Start replay → Record to disk · 10s parts** starts a local recording at the next one-second keyframe. The status bar shows recording while active. The clip shortcut still saves normal replay history. **Stop recording · Keep replay** ends the file sequence at the next keyframe. The tray menu can also stop recording. **Stop capture** stops both and requests publication of the remaining part. Closing the window to the tray continues capture.

The native recorder holds references to compressed replay pages from the part's first keyframe through the final packet before the next part. It uses the same NVENC stream, layout and audio timeline as replay. Each part is a standalone MP4 named `Recording-<session>-<first>-<last>.mp4` in the selected Library folder. No automatic joining or deletion occurs. At 40 Mbps allow roughly 18 GB per hour plus audio and MP4 overhead. This can create 360 files per hour.

The two-job writer reserves capacity for automatic parts during recording. Extra hotkey requests can return busy. A failed part or unavailable queue stops file recording. If the source reconnects, check the last saved part and start disk recording again. The current part and queued writes can be lost on interruption. The earlier completed parts remain independently playable. This mode shares the replay session and cannot keep recording after that session stops.

## Replay recovery

Use **Library → My clips → Recover saves** with capture stopped. The background worker checks only new Vesper partials with a v1 filename in the selected folder. The name records the expected frame count, frame rate and source mask, without device identities. Wait at least one minute after an interruption. The worker checks the video grid, keyframe, boundary decoding and expected AAC streams before a non-replacing rename. It leaves new, invalid, conflicting or changing files alone. A complete file can survive interrupted validation or publication. This cannot recover a truncated MP4, a lost RAM buffer or an earlier build's unlabelled files.

The writer checks free space using the snapshot size, expected AAC streams and duration. The check does not reserve disk space against other applications. Recovery covers completed recording parts as well as replay clips.

## Deferred validation

Pending checks include segment continuity, last-part flush, concurrent hotkey saves, tray stop, interruption during a split, interrupted saves, disk exhaustion, collisions, odd dimensions, ultrawide and portrait framing, GPU shader compilation at runtime, crop fidelity, preview alignment across DPI settings, slot persistence and gameplay cost. Shared texture subscriptions, camera and image layers, the separate Live compositor, independent recording sessions, pause/resume and joining parts are still pending.
