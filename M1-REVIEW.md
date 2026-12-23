# Vesper M1 review and probe · 22 December 2026

**Update, 23 December.** The owner approved the UI. [M1 acceptance](M1-ACCEPTANCE.md) supersedes the earlier open decisions below and records the final corner, timing and quality checks. The native path is a separate synthetic experiment. The production recorder and live outputs remain off. See [the earlier checkpoint](CHECKPOINT.md) for the machine, fixture, source cadence, interval, crop and clock tests.

## UI review

Run `.\target\release\Vesper.exe` from the checkout. The shell simulates local actions in memory. No microphone, game, webcam, file recording or broadcast is started. The demo is separate from the capture experiment below.

| Action | Expected result |
|---|---|
| Launch, then change the replay length on Home | Siege starts warming up. The estimate follows the profile. Media areas remain blank until a simulated save. |
| Use Ctrl+1 through Ctrl+5 or Tab and Space | Home, Library, Capture, Studio and Live share one navigation bar. The indicator and page transition settle in 160 ms with Windows animations enabled. |
| Edit Live, add the camera, move it with arrows and press Escape | The private draft is discarded. Repeat with Apply. Capture stays unchanged. A disconnected camera blocks applying a visible camera. |
| Press F8 twice after warm-up begins | Two independent saves use the available history and appear newest first. F8 works while the demo has focus. Loss of source, replay off and low space cannot create a ready clip. |
| Open the newest Library tile, mute Mic and queue a sample | Studio snapshots the selected clip, audio mix and playhead, limiting duration to the shorter of three seconds and available media. Cancel removes the queued job. |
| Close and restore from the white V tray icon | The UI exits. The tray retains the in-memory session and recreates the view with playback paused. |
| Right-click the tray icon | Open Vesper, save a demo clip to Library, switch demo replay on or off, stop a simulated recording, open Library, Capture or Settings, or confirm Quit. While editing, Resume preserves the draft and shortcuts that would discard it are disabled. |
| Press F11 or maximise and restore | Text adapts to the physical window resolution. F11 toggles borderless fullscreen. |
| Open Settings and change UI scale | Auto uses 90% when fullscreen or maximised with at least 1540 × 946 physical pixels of content. Other windows keep 100%. Choose 50% through 100% in 10% steps to override Auto in every window mode. |
| Drag or double-click the top of the window | The neutral grey backdrop extends behind the window buttons. Drag to move, double-click to maximise or restore, or resize from an edge or corner. The buttons follow Windows display scaling. F11 hides the whole title area. |
| Record on Home, then choose **Stop demo and quit** in Settings | **Keep open** and Escape preserve the session. F8 and page shortcuts are blocked while confirming. **Stop and quit** exits and discards the session. |

`.\lab\check-tray.ps1 -Cycles 1 -Seconds 2 -Displays` checks a fresh process tree. In `runs/Displays-20261222-193809-764.json`, Windows UI Automation found all 18 Capture buttons inside the window on 3440 × 1440, both 2560 × 1440 monitors and the portrait 1080 × 1920 display. The first portrait check had exposed unscaled accessibility coordinates. The fix applies the same transform as the painted controls, including the page animation. All physical monitors reported 96 DPI. Mixed-DPI migration still requires a hardware check.

In `runs/P23-20261222-193815-788.json` the static and minimised windows drew zero frames over two seconds each. Tray-only private working set was 1.99 MiB, with 2.75 MiB committed. Restore retained the test's 144 fps selection. Static private working set was 63.50 MiB. These are short samples. The 42–43 app draws per tab change include input and focus updates.

Run `.\lab\review-ui.ps1` for the demo's own five tab screenshots, two editor drafts and Settings. The 24 PNGs in `runs/M1-20261222-194244-398/{100,125,150}/` use egui pixel densities of 1, 1.25 and 1.5 on the same 1400 × 860 surface. The separate input and accessibility tests exercise 1080p and 1440p with each scale. No Windows display settings are changed.

## Integrated title bar and compact layouts · 23 December 2026

The app draws its title area above the tabs, including on the overlay editor. Close still sends the demo to the tray. The windowed review surface is now 1400 × 892 at 96 DPI, reserving 32 display units for the title area. The 50% layout expands the working area and adds more Library rows.

Run `.\lab\review-ui.ps1 -UiScale '50%'` with or without `-Fullscreen`. The windowed Auto and 50% sets are in `runs/M1-20261223-003702-447/` and `runs/M1-20261223-003704-477/`. Fullscreen 50% and Auto are in `runs/M1-20261223-003706-152/` and `runs/M1-20261223-003707-138/`. All 16 fullscreen images measured 2560 × 1440.

The Windows test exercised minimise, maximise, restore, close to tray, the tray menu and all seven scale choices. All 21 buttons on Capture were in bounds on four displays at 96 DPI. See `runs/Displays-20261223-003842-150.json` and `runs/P23-20261223-003848-156.json`. Simulated pointer tests cover title drag, double-click and corner resize commands. The minimum-size 50% test uses simulated 100%, 125% and 150% Windows scaling.

## Earlier fullscreen layout and glass

The new navigation bar bends light from Vesper's own graphite background. The selected tab stretches as it moves, with pointer highlights on raised controls. The renderer follows the Windows animation preference. Media stays blank until the demo has content.

Auto at 2560 × 1440 fits five recent slots on Home and twelve Library tiles per page. The UI scale changes the layout and font rasterisation together. The eight images in `runs/M1-20261222-205425-172/Fullscreen/` measured 2560 × 1440 at 1.5069767 pixels per design point. The 24 images in `runs/M1-20261222-205426-936/` cover three pixel densities at 1400 × 860. Review renders disable transitions so each image shows the settled controls.

Interactive launches save the selection to `%LOCALAPPDATA%\Vesper\ui-scale.txt`. A two-launch test using an isolated preferences directory under `runs/Scale-20261222-205434-475/` measured 80% control width both after selection and after quitting and reopening. Test and review modes leave the user's preference alone.

The native test exercised all four choices, the tray menu, two restore cycles and all four 96 DPI displays. All 18 Capture controls stayed in bounds. Static and minimised samples recorded zero draws over one second each. See `runs/Displays-20261222-205240-251.json` and `runs/P23-20261222-205246-268.json`. The test now locates the tray window by process ID so other sessions are left alone.

## Earlier fullscreen and tray checks

The renderer now sizes the font atlas to the physical pixels available per design point. A large change takes effect on the next frame. Smaller changes settle after 80 ms so a resize drag can reuse the previous atlas. The renderer discards cached transition glyphs on a density change. The graphite surfaces use cached lighting gradients, translucent fills, rounded vector edges and soft shadows. The effect stays within the app and never samples the desktop.

Run `.\lab\review-ui.ps1 -Fullscreen` to capture only Vesper's render surface. The eight images in `runs/M1-20261222-202235-238/Fullscreen/` measured 2560 × 1440 at 1.6744186 pixels per design point. The 24 density comparisons in `runs/M1-20261222-202236-349/` use the fixed review surface. The 4K and mixed-scale resizing tests use simulated viewport inputs.

Run `.\lab\check-tray.ps1 -Cycles 2 -Seconds 1 -Menu -Displays` to exercise a fresh demo. The test opened the Windows menu, verified its replay command changed after use, enabled replay again and saved a clip that appeared in Library. Left-click restore retained the 144 fps selection. All four monitors exposed 18 Capture buttons in bounds. Neither the static nor minimised view drew any frames in the one-second samples. The tray measured 2.00–2.21 MiB private working set. See `runs/Displays-20261222-202215-908.json` and `runs/P23-20261222-202221-908.json`.

## Reproduce the capture probe

Run from the checkout in PowerShell. The test opens only the local D3D11 counter. It performs no desktop, audio, game or camera capture. The build pulls the [NVENC 13.0 API header](https://github.com/FFmpeg/nv-codec-headers/blob/e844e5b26f46bb77479f063029595293aa8f812d/include/ffnvcodec/nvEncodeAPI.h) on first use and checks the pinned file hash. The driver DLL loads from System32. The build uses the installed MSVC and Windows SDK.

```powershell
.\lab\build-counter.ps1
$probe = @('-3.12','-B','lab\probe.py','--hz','240','--wgc','--buffers','2','--interval','30000','--paced')
foreach ($n in 4,6,8,8,6,4) {
    py @probe --seconds 60 --nvenc p3 --slots $n
}
foreach ($p in 'p1','p5') {
    py @probe --seconds 60 --nvenc $p --slots 6
}
foreach ($m in 'video','cs16','cs8','rgb') {
    py @probe --seconds 10 --nvenc p3 --slots 6 --transform $m
}
py @probe --seconds 8 --nvenc p3 --slots 4 --reconfigure
py @probe --seconds 60 --nvenc p3 --slots 6 --transform cs16
1..2 | ForEach-Object { py @probe --seconds 60 --nvenc p1 --slots 6 }
py @probe --seconds 60 --nvenc p1 --slots 6 --transform cs16
py @probe --seconds 8 --nvenc p3 --slots 4 --reconfigure
py @probe --seconds 60 --nvenc p1 --slots 6
```

The session requests 1920 × 1080 progressive H.264 High 5.1 at 120/1, 40 Mb/s single-pass CBR, low-latency tuning, no B-frames, lookahead or AQ, IDR and SPS/PPS every 120 encoded pictures. The native device and capture adapter must match. One second of capture pre-roll precedes the first deadline. The test includes the first encoder submission and does not insert filler pictures for missed slots. The test pattern compresses easily and cannot establish the quality or rate of difficult game scenes.

Each local directory under `runs/P03-20261222-<suffix>` contains the source, WGC, selection and NVENC traces, raw `native.h264`, decoded counter IDs and session metadata. Use `py -3.12 -B lab/native_report.py <run-directory> [<run-directory> ...]` for a read-only comparison from the original files. The report checks the stream using FFprobe, SPS timing with FFmpeg and IDR NAL units with their parameter sets directly in each packet. Decoded ID order and source membership are checked against the stored counter trace. Annex B carries no MP4 packet grid. The raw decoder's guessed frame rate is unsuitable for this check.

## Native ownership

- Each encoder slot has an independent texture registered once, a compressed buffer and an auto-reset event. There is a separate end-of-stream event. A waiter observes completions in order. The owner locks, copies compressed data to the diagnostic file, unlocks and unmaps. Only then may another deadline use the slot. The test does not read CPU pixels during encoding.
- Original selection slot numbers survive the driver round trip. `encode.csv` records input mapping, submission, return, observed completion, release, slot, byte count, sequence and generation. A completion measurement includes waiter scheduling. It is an upper bound on device latency.
- The P20 run switches between 40 and 30 Mb/s after draining every 30 submissions. Each switch asks the driver to reset and force an IDR. The test deliberately presents an old generation token against a newly mapped slot with the current sequence. This exercises the rejection logic without racing real resource destruction.
- Run 154538-872128 produced 960 distinct frames, 32 real IDRs and 31 successful reconfigurations. All 31 injected tokens were rejected. This is an in-place bitrate test. Device removal, driver resets and resolution reallocation remain separate failure modes.

## P15 and P16 conversion controls

The 2240 × 1260 counter ran at 240 Hz on the RTX 4070 SUPER. Each 10-second run produced 1,200 distinct decoded IDs. Six first-IDR colour patches were within one code value of limited-range Rec.709. The HLSL paths sample four output pixels and write four luma samples plus one averaged chroma pair into NV12 UAVs. The RGB control uses BGRA video-processor scaling and NVENC conversion.

| Suffix | Transform | Sampled median GPU span | Selection to ready p99 |
|---|---|---:|---:|
| 155017-521784 | Video processor to NV12 | Unavailable | 1.86 ms |
| 155033-358636 | Compute 16 × 8 | 12.29 µs | 1.96 ms |
| 155049-284604 | Compute 8 × 8 | 13.31 µs | 1.95 ms |
| 155105-119569 | Video processor to RGB | Unavailable | 2.09 ms |

D3D11 timestamps sampled every 16th transform. The two video-processor paths returned zero spans, which do not measure their work on this setup. Do not infer zero cost. The compute timings cover the dispatch interval and exclude NVENC and capture. The first-frame patches do not settle fine chroma alignment or moving HUD quality.

## P19 and P21 minute trials

Each minute had 7,200 deadlines. A late submission and a missed wake both count against cadence. The limit is seven misses and no adjacent misses. The selection analysis flags stale choices separately. The decoded picture count alone cannot establish a pass.

| Run suffix | Preset | Slots | Transform | Distinct | Misses | Longest | Max map, ms | Selection to ready p99, ms |
|---|---|---:|---|---:|---:|---:|---:|---:|
| 154552-539151 | P3 | 4 | Video | 7,198 | 3 | 2 | 23.93 | 1.81 |
| 154659-066463 | P3 | 6 | Video | 7,200 | 0 | 0 | 1.19 | 1.92 |
| 154805-992372 | P3 | 8 | Video | 7,182 | 20 | 11 | 92.56 | 1.79 |
| 192536-707633 | P3 | 8 | Video | 7,194 | 8 | 5 | 45.12 | 1.81 |
| 192643-528971 | P3 | 6 | Video | 7,187 | 15 | 7 | 57.92 | 1.81 |
| 192750-358821 | P3 | 4 | Video | 7,183 | 19 | 9 | 76.62 | 1.91 |
| 192857-259812 | P1 | 6 | Video | 7,200 | 0 | 0 | 4.44 | 1.39 |
| 193004-548180 | P5 | 6 | Video | 7,196 | 6 | 2 | 20.98 | 3.81 |
| 193111-525630 | P3 | 6 | Compute 16 × 8 | 7,198 | 2 | 2 | 0.15 | 1.91 |
| 193826-286583 | P1 | 6 | Video | 7,200 | 0 | 0 | 1.61 | 1.58 |
| 193933-206468 | P1 | 6 | Video | 7,200 | 0 | 0 | 1.14 | 1.59 |
| 194040-130898 | P1 | 6 | Compute 16 × 8 | 7,200 | 0 | 0 | 0.39 | 1.55 |
| 194306-486575 | P1 | 6 | Video | 7,200 | 0 | 0 | 1.12 | 1.55 |

All 13 minute runs contained 60 IDRs and each emitted picture decoded to a distinct, successful source ID within its run. The counter skipped one tick in run 154659. The other minute runs had no source skips. Two earlier development failures during discovery and end-of-stream handling yielded no completed trial and are excluded from this table.

**P1 video processor** passed four separate minutes with 7,200 distinct IDs per minute, no late or missing submissions and no stale selections. The four p99 WGC stamp ages were 5.64, 7.78, 8.15 and 8.04 ms. The p99 time from source Present call start to observed completion ranged from 12.19 to 21.43 ms. This broader measure includes capture delay. The final run's first decoded frame is in `runs/P03-20261222-194306-486575/counter.png` beside its traces. `runs/m1-native.csv` summarizes all 21 completed trials, including the short controls.

## Process footprint

The final two runs use the added teardown checks and DXGI counters in `2c5b87c`. Each snapshot is for wgc.exe alone. Measurements exclude the source, UI, desktop compositor and subsequent FFmpeg analysis.

| Run | Phase | Handles | Private MiB | Local GPU MiB |
|---|---|---:|---:|---:|
| 194252-571112 · P3 stress | Before conversion and pool | 401 | 51.24 | 7.61 |
| | Before drain | 441 | 199.46 | 115.59 |
| | After release | 414 | 185.86 | 41.90 |
| 194306-486575 · P1 minute | Before conversion and pool | 401 | 50.34 | 7.61 |
| | Before drain | 442 | 213.79 | 121.59 |
| | After release | 413 | 193.94 | 47.90 |

P3 stress again delivered 960 pictures, 32 IDRs and 31 rejected stale tokens. All 31 post-reconfiguration handle counts were 441. Both trials completed encoder teardown without reported API errors. Resources still live at the last snapshot include the D3D device, timing and trace data, and process infrastructure. The values remained above the initial snapshots. These measurements do not establish the peak or exclude a leak. Repeat long sessions in one process before setting a production budget.

## Decision for review

- Carry forward P1 with six slots, two WGC buffers and a 3 ms requested interval as a performance candidate on the synthetic window. The video processor and the compute variant both warrant quality checks. Retain P3 as the comparison preset. There is no image-quality winner yet.
- P3 video processor runs with consecutive misses also showed large wall-clock spans at input mapping. More slots did not resolve this. No minute exhausted its pool or reported encoder busy. At most two slots were outstanding. Investigate the slow calls with a GPU trace before changing the queue.
- P3 compute run 193111 had a 26.10 ms acquisition-to-release interval around the two missed deadlines, despite fast input mapping. P5 missed six deadlines including a consecutive pair. One clean P3 run cannot establish repeatability. The P1 compute trial sampled a median dispatch of 13.952 µs.
- Keep WGC restricted to the selected window. The probe accepts only its own counter. Monitor capture remains opt-in and was not tested. Preserve the separate recording and Live scene drafts, focused F8, blank media areas and unload-on-close model pending owner review.
- Outstanding work includes the owner's visual and keyboard walkthrough, real mixed-DPI transitions, warmed Siege off/off variance controls, actual game frame-time and motion-quality comparisons, and clock calibration with controlled audio markers. P11, P12, P17 and P22 comparisons remain open. No real game, microphone, camera or desktop was recorded. M2 production integration is pending review.
