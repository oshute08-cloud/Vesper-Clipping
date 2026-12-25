# M4 · Capture composition

Open **Capture → Clip framing** with replay stopped. The three local slots hold independent framing settings. Apply saves the slots and activates the selected one. Discard, Esc or leaving Capture drops the draft. Reset restores the original full-window stretch for the selected slot. Preview can stay disabled while editing.

- Stretch scales the window to 1920 × 1080. Fit keeps its aspect ratio with black bars. Fill crops to 16∶9.
- Zoom ranges from 100 to 300%. X and Y choose the anchor within the available crop or letterbox space. At 50% the picture is centred.
- The clip layout is frozen when replay starts. A size change recomputes the rectangles when the capture worker reconnects. Existing files and the independent Live scene are unaffected.

The UI and native worker share `lab/framing.h`. The compute path uses a constant buffer for framed clips and compiles out framing for an identity mapping. The video processor handles odd input sizes.

## Clip image layer

With replay stopped, open **Capture → Clip framing → Image layer**. Each of the three slots can hold one PNG or JPEG. Choose an image, drag it on the placement grid, adjust size and opacity, then select **Apply**. **Image off** keeps the reference without drawing it. **Remove** clears the reference. Neither action deletes the original. **Discard** or Esc cancels the draft. New slots start clean.

An enabled image is permanently included in new replay clips and disk recordings. It does not change existing files or the simulated Live layout. The placement grid uses the selected window's visible bounds, or a 16∶9 guide if no source is available. Position and scale are relative to the visible game picture, excluding Fit bars. The GPU preview shows the composite after replay starts. Setup and fallback window thumbnails show the source alone.

The local settings retain the path and a fingerprint. If the enabled file goes missing or changes, reselect or disable it before starting a new session. Files are limited to 20 MiB, 8192 pixels per side and a bounded decoder allocation. The UI fits the image into 1024 × 1024, preserves aspect ratio and writes a premultiplied RGBA snapshot to the session folder for worker restarts. The supervisor removes it on normal exit. A forced termination can leave the snapshot in the session folder.

The worker blends into the selected owned input before conversion, once per fresh frame. A repeated input keeps its existing pixels. No overlay texture, blend pass or overlay shader is created when disabled.

## Graphics quality

**Settings → Liquid Glass** stores a local preference in `glass.json`. Adaptive uses Full with Vesper focused and Light in the background. Full uses an OpenGL 3.3 shader for the refracted wallpaper, curved edges, coloured highlights and pointer lighting. The wallpaper and diffuse textures are cached. If program creation fails, Settings shows Classic glass and the original mesh path supplies the optics. The shader never samples camera, game or desktop pixels.

Light skips the glass shader and the lens meshes, uses a simpler rounded wallpaper layer, removes glass shadows and reduces transitions and meter updates. The shared Capture card and Live game preview target 15 fps in Light, and expanded Capture targets 30 fps. Camera conversion is throttled independently. Capture cadence, replay duration, encoder settings and saved video quality are unchanged. The preview targets below describe Full. Gameplay cost and appearance at multiple DPI settings still require measurement.

## Preview subscription

Before replay starts, Capture uses a Windows thumbnail for setup. With replay armed, **GPU preview** copies the cropped BGRA input selected for encoding to a shared Direct3D 11 texture. The copy runs after encoder submission. A child surface displays that texture at the framed destination. This shows the selected source and framing before video colour conversion and compression. **Window preview** indicates the thumbnail fallback, which can differ at the borders. If the sharing device or swap chain fails, the next UI refresh can switch to that fallback. Toggle preview off and on to retry.

The producer targets 30 fps in the card and up to 60 fps expanded. A zero-timeout keyed mutex skips busy frames. The UI owns the texture and publishes a subscription scoped to the capture session and worker PID. Disabling preview, leaving Capture or minimizing releases the viewer. Full coverage by the selected foreground game pauses the subscription. If the viewer stops refreshing its heartbeat, the worker drops the texture after 650 ms plus the next preview opportunity. The disabled path checks a control word and issues no preview copies. No pixels enter the control mapping or travel through Python.

## Local Live scenes and webcam

Open **Live → Find cameras** to enumerate Windows Media Foundation video sources. If there is more than one, cycle the device name to select the intended one. **Start local camera** explicitly activates that exact device. There is no automatic fallback to another device. **Stop camera** releases the feed. Escape stops it and discards unsaved changes. Switching away, minimizing, opening Settings, editing widgets, or opening the background picker stops the camera. Restoring the app never reopens it.

Start replay on **Capture**, then choose **Live → Use captured game**. Each Live scene can use the selected game as its background with independent **Stretch**, **Fit** or **Fill** framing. Fit is the default. Turning the game off restores the scene's still background. The Live switch is independent of Capture's preview toggle. With game enabled and no armed replay, the scene waits for Capture. A failed GPU subscription stops the camera and shows an error. Toggle Game off and on to retry. Full overlap by the foreground game pauses the viewer and stops the camera.

Each of three Live scenes holds a position, size, mirror choice, game switch, framing choice and optional PNG or JPEG background. Drag the camera rectangle even with the camera off. The placeholder uses 4∶3 until the actual sensor aspect ratio is known. **Apply** saves all three drafts and the selected index in local `live-scene.json`. **Discard** restores all three. Camera identity, start state and frames stay out of the settings file and tray snapshot. The preview and setup widgets both need to be visible to start the feed.

The Live viewer uses a second subscription scoped to the worker PID. It receives the whole selected game surface before the clip image is drawn. When a clip image is enabled, only fresh inputs can be shared with Live because a repeated input already contains the logo. Without a clip image the copy follows encoder submission. The UI samples the shared texture on its own D3D11 device, draws the optional mirrored webcam into a 1920 × 1080 preview at a target of 30 fps and keeps the game pixels on the GPU. Camera data is uploaded only on new frames. No Live scene pixels return to the encoder.

The scene preview itself does not transmit (see [Live](M6-LIVE.md) for streaming). It does not record camera video, open a microphone, or write into the clip pipeline. The reader prefers 640 × 480 at 30 fps and accepts native modes up to 1280 × 720. It requests RGB32 conversion and keeps one latest frame for a CPU upload to the UI. Unsupported formats, stalls and lost devices require a manual restart. This path has separate CPU and GPU costs when running. Direct GPU camera acquisition and stream output remain pending.

## Segmented recording

**Capture → Start replay → Record to disk · 10s parts** starts a local recording at the next one-second keyframe. The status bar shows recording while active. The clip shortcut still saves normal replay history. **Stop recording · Keep replay** ends the file sequence at the next keyframe. The tray menu can start and stop recording. **Stop capture** stops both and requests publication of the remaining part. Closing the window to the tray continues capture.

Before starting a file, click **Auto-stop off** to cycle through 5, 15, 30, 60 or 120 minutes and back to off. The selection also applies to recordings started from the tray. The worker checks the timer at keyframes, including while paused. Time spent paused counts toward the limit. Expiry stops disk recording and leaves replay running.

**Pause recording** closes the current part at the next keyframe. **Resume recording** starts a new part at the next keyframe. **Split now** closes one part and starts another at the same boundary. The tray and Capture controls offer the same actions. Wait for **File paused** before relying on the pause. Replay keeps buffering video and enabled audio during a file pause, so a replay clip can include that time. Use **Stop capture** to stop both.

The native recorder holds references to compressed replay pages from the part's first keyframe through the final packet before the next part. It uses the same NVENC stream, layout and audio timeline as replay. Each part is a standalone MP4 named `Recording-<session>-<first>-<last>.mp4` in the selected Library folder. No automatic joining or deletion occurs. At 40 Mbps allow roughly 18 GB per hour plus audio and MP4 overhead. This can create 360 files per hour.

The two-job writer reserves capacity for automatic parts during recording. Extra hotkey requests can return busy. A failed part or unavailable queue stops file recording. If the source reconnects, check the last saved part and start disk recording again. The current part and queued writes can be lost on interruption. The earlier completed parts remain independently playable. See **Recording without replay** to keep recording after replay stops.

## Recording without replay

Recording and replay share one capture and one encoder but switch separately. While recording, select **Stop replay** on Capture, or **Stop replay · Keep recording** in the tray menu or Capture controls. The change applies at the next keyframe. Parts continue without a gap, the replay memory is released over a few seconds and the clip shortcut declines with **Replay is off**. **Start replay** resumes with an empty buffer, so a clip never includes pictures from while replay was off.

Choose **Record only** on Capture to begin without replay. Set **Auto-stop** first if needed. With replay off, stopping the recording, the timer or a failed part ends the session. The clip shortcut stays reserved until then.

A source interruption, such as a window resize, ends the recording as before. With replay on, capture reconnects and replay refills. With replay off, the session ends and the earlier parts are kept. The unfinished part, up to ten seconds, is lost.

`py -3.12 -B lab\independent_check.py` runs four real sessions on synthetic windows in about a minute. It checks part continuity, the fresh replay clip, Record only, a one-minute timer and an interruption.

## Joining recording parts

Stop capture, open a recording part under **Library → My clips** and select **Join N parts** in the player header. The count includes the consecutive parts on both sides of the selected one. The worker requires the same session, exact frame adjacency, compatible H.264 parameters and matching audio streams. Gaps, including a file pause, separate runs. A manual split stays in the same run. Earlier lab captures and normal replay saves are excluded.

The Library shows progress and **Cancel join**. Keep the UI process open until completion. Closing to the tray requests cancellation. The worker runs below normal priority, copies compressed video, decodes each part's audio separately to trim AAC padding, then encodes each named audio track once. Audio is re-encoded, including the existing Mix when present. Temporary float audio needs about 0.69 GB per channel per hour in addition to the output MP4. The worker checks available space before processing.

The output is published as `Joined-<session>-<first>-<last>.mp4` after checking the frame grid, keyframe boundaries, end decoding, track metadata and source file stamps. Existing files are never replaced. The original parts stay in the Library. A forced exit or power failure can leave a `.vesper-join-*` working directory with temporary audio and a partial video, or a `.join-*.ffconcat` manifest. Recover saves does not publish these intermediates.

## Replay recovery

Use **Library → My clips → Recover saves** with capture stopped. The background worker checks only new Vesper partials with a v1 filename in the selected folder. The name records the expected frame count, frame rate and source mask, without device identities. Wait at least one minute after an interruption. The worker checks the video grid, keyframe, boundary decoding and expected AAC streams before a non-replacing rename. It leaves new, invalid, conflicting or changing files alone. A complete file can survive interrupted validation or publication. This cannot recover a truncated MP4, a lost RAM buffer or an earlier build's unlabelled files.

The writer checks free space using the snapshot size, expected AAC streams and duration. The check does not reserve disk space against other applications. Recovery covers completed recording parts as well as replay clips.

## Deferred validation

Pending checks include camera permissions, orientation, device disconnect, release on minimize, Live scene persistence, camera isolation during replay, clip logo exclusion from Live on repeated frames, independent Live framing, transparent PNG edges, opacity on repeat frames, GPU preview cadence, device sharing fallback, disconnect and resize, memory release, fullscreen transitions, pause boundaries, auto-stop in the tray, repeated pause requests, segment continuity, last-part flush, concurrent hotkey saves, tray stop, interruption during a split, interrupted saves, disk exhaustion, collisions, odd dimensions, ultrawide and portrait framing, GPU shader compilation at runtime, crop fidelity, preview alignment across DPI settings, slot persistence and gameplay cost. Joins still need runtime checks for AAC boundaries, long sessions, cancellation, drive exhaustion, existing outputs and missing parts. Recording without replay still needs checks with a real game, enabled audio, long sessions and memory release.
