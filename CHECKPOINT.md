# Vesper M0 and M1 checkpoint · 22 December 2026

**23 December update.** Read [M1 acceptance](M1-ACCEPTANCE.md) before the historical notes below. Owner approval, native rounded corners, the stationary Siege off/off baseline and the follow-up probes are recorded there. The current verification log is `runs/m1-acceptance-verify.log` with 27 Rust, 38 lab and six kit tests passing, plus Clippy, the release build and the media fixture.

## Resume the review

Use the GitHub Desktop checkout under `C:\Vesper Project\Vesper\Vesper-Clipping`. The synced base was `2ea74b4`. Keep the separate Documents copy, build kit and downloads intact. Visual Studio Community installed Desktop C++ and the SDK and returned 3010. The requested restart is complete. GitHub Desktop authentication is separate from command-line authentication.

```powershell
.\vesper.ps1 doctor
.\vesper.ps1 verify
.\target\release\Vesper.exe
```

Open Home, cycle the buffer length and check the payload estimate. Siege is preselected. The game control cycles through lost, waiting and Siege. Ctrl+1 through Ctrl+5 switch pages. F11 toggles fullscreen. On Live, edit overlays, add and move the demo camera, press Escape, then repeat and Apply. Compare Capture. With the window focused, press F8 twice and open the newest Library tile. In Studio, mute Mic and queue a sample. The requested three seconds are capped at the clip duration. Minimise and restore. Close unloads the UI. Click the notification icon to restore or right-click for replay, navigation and Quit. Confirm Quit from the tray or use Settings before rebuilding.

The Rust egui/Glow shell is a provisional renderer. The five tabs start with blank media areas. Press F8 to create in-memory demo clips and then open one in Studio. Playback uses a simulated playhead. No stream, camera, mic, game or file recording starts. Settings includes low-space and missing-camera simulations. The Windows tray owner keeps the session in memory across UI launches. Global hotkeys, single-instance coordination, real media, durable state, output leases, history preservation on source switches and Follow Focus remain future work. The current demo clears history on source loss. No implicit desktop fallback.

The review build includes a saved **Settings → UI scale** preference. Auto selects 90% in large maximised or fullscreen windows. Manual choices run from 50% through 100% in 10% steps. The integrated title area follows Windows display scaling. At 2560 × 1440, Auto fits five recent slots and twelve Library tiles per page. See [M1 review](M1-REVIEW.md) for the latest fullscreen renders and Windows checks.

## Evidence

Local logs and screenshots stay out of Git. See `runs/machine.json`, `runs/visual-verify.log`, `runs/bench.log`, and `runs/M1-20261222-142935/`. To regenerate screenshots, set VESPER_REVIEW_DIR to a fresh empty directory before launching the demo. Clear the variable afterwards. The app captures its own render target and exits.

- Git 2.56.1.windows.2, Rust MSVC 1.100.1, rustfmt, Clippy, Windows SDK 10.0.26100.0, Python 3.12.10, FFmpeg/ffprobe 2d91dece3c, PresentMon 2.6.1, WPR, WPA and xperf were found. Both Rust and D3D11 test executables linked and ran. The Visual Studio install supplied the performance tools.
- Windows 11 26H2 build 26300.10251, Ryzen 7 5800X3D, RTX 4070 SUPER 610.88, Ultimate Performance, 2560 × 1440 at 240 Hz, DXGI color space 0, 10 bits, HDR10 inactive. Saved Siege configuration showed 239.97 Hz, 2560 × 1440, VSync 0 and FPSLimit 0. Game build, actual presentation mode, VRR, HAGS, thermal stability and paired off/off noise remain unverified.
- FilmCraft 0.9.0, Video2X Qt6 and 120FPS method present. No preset changes or personal media tests. Editor compatibility and blur workflow still open.
- The latest verification in `runs/m1-caption-verify.log` passed 26 Rust tests, Clippy with warnings denied, the release build, 31 probe-analysis tests and six kit tests. The fixture decoded 720 video frames with no grid errors and three AAC tracks. Earlier fixture-to-null P3/P1/P5 elapsed times were 1.270/0.876/2.525 seconds. P05 and P06 results remain in the README.
- Tested the UI with injected egui keyboard and pointer events at logical sizes corresponding to 1080p and 1440p at 100/125/150%. Native minimize/restore, close-to-tray and the restore callback worked. A posted mouse click timed out. Windows UI Automation later passed all four monitors at 96 DPI. The keyboard path covers two saves, Library, Studio, mic mute, queue, cancellation and the quit confirmation. Real mixed-DPI changes, manual review and longer lifecycle checks remain open.

## Visual tuning

Use `Vesper.exe` for the current review. The earlier `vesper-ui.exe` can remain on disk after an incremental build. The app header, executable, window and tray share the white V geometry. The executable carries nine icon sizes. Windows returned the V at 16 and 32 pixels for the live window.

The tab indicator and page transition take 160 ms. Hover, press and toggle feedback take 105 ms. The demo follows the Windows client animation preference at launch. Keyboard shortcuts and clicks stay active while switching. Empty media slots are inert. Only F8 saves or the equivalent demo buttons add clips.

The short lifecycle rerun in `runs/P23-20261222-143029-426.json` measured zero draws while static and minimised, with 1.98 MiB private working set in the tray. The five UI Automation tab changes each triggered 42–43 app draws including input and focus. These counts do not establish display frame times. The headless test also exercises 100 rapid switches with no clips and checks that repaints settle.

## P23 window lifetime

Run `.\lab\check-tray.ps1 -Seconds 3 -Cycles 3` after a release build. The test drives only a fresh demo process and its children. The old hidden view consumed 3,296.9 ms of CPU in three seconds and retained 70.38 MiB private working set. See `runs/P23-20261222-140330-911.json`.

The new Windows owner waits for a child to exit, retains the serialized demo over inherited pipes and blocks on tray messages. Each restore launches a fresh renderer with the session clock, edits, clips and jobs. Playback stays paused. Quitting discards the session. No persistent file or communication service is needed. Unexpected process loss can still lose demo edits.

| Phase | Processes | App draws over 3 s | Private working set, MiB | Commit, MiB |
|---|---:|---:|---:|---:|
| Capture during warm-up | 2 | 6 | 66.75 | 160.07 |
| Minimised | 2 | 0 | 66.76 | 148.98 |
| Tray, three visits | 1 | 0 | 1.89–1.93 | 2.61–2.65 |
| Restored | 2 | 6 | 65.71–65.79 | 156.74–161.70 |
| Static, replay off | 2 | 0 | 66.12 | 161.86 |

See `runs/P23-20261222-141236-655.json`. CPU deltas were below measurement resolution. The window property counts application draws, not driver presents. Tray draws are zero by construction after verifying UI exit. All three restores returned to Capture at 144 fps. Settings → Quit exited cleanly. This meets the idle memory goal in a short demo test. It does not measure an active recording or establish long-term stability.

## Independent motion test

```powershell
.\lab\build-counter.ps1
py -3.12 -B lab\probe.py --hz 120 --seconds 6
py -3.12 -B lab\probe.py --hz 240 --seconds 60 --preset p3
```

The standalone C++ SDK test draws a moving bar and a 20-cell stripe on D3D11. It submits at origin-based QPC deadlines, skips late slots and logs calls and return values. The 16 low-first ID bits are followed by even parity, one flash each second, white and black. A successful Present measures API return, not physical scanout. Each run creates a separate folder. Keep the source visible and leave the GPU idle for a baseline.

Python checks the window's PID and passes only that HWND to FFmpeg gfxcapture. BGRA scales from 2240 × 1260 to 1920 × 1080 on this display. NVENC requests H.264, low latency, CBR 40 Mb/s, one pass, GOP 120, no B frames or lookahead. Output is explicitly paced at 120 fps. An offline decode reads the centre stripe per frame, checks parity, flash and guards, and compares IDs against successful submissions. Source traces include four extra seconds around the capture. Skipping alternate source IDs is expected for 240 to 120. GPU samples cover the entire adapter.

| Local run under runs/P03-20261222- | Capture | Successful source slots | Distinct / decoded | Repeats |
|---|---|---:|---:|---:|
| 131027-937468 | P3 60 s, local inference active | 14316 / 15360 | 5930 / 7200 | 1270 |
| 131353-151857 | P3 60 s, inference released | 15360 / 15360 | 7151 / 7200 | 49 |
| 131613-136955 | 120 Hz source only | 720 / 720 | — | — |
| 131619-551505 | P1 6 s | 2400 / 2400 | 717 / 720 | 3 |
| 131630-166375 | P5 6 s | 2400 / 2400 | 714 / 720 | 6 |

All four paced files had zero corrupt, backward or unrecognized IDs. The cleaner P3 run produced 60 seconds of 1080p H.264 at 120/1 with zero B frames, but 0.68% repeated images. This misses the motion target. It does not isolate acquisition versus scheduling or quantify Siege overhead. Do not pick a preset from unequal runs. The earlier explicit scale_d3d11 NV12 attempt returned 0x80070057 creating a texture. The BGRA passthrough timing trial had nonmonotonic DTS. Both logs are retained. The controller-assisted analyser attempt disconnected and produced no usable implementation. The separate lab/measure.py check was implemented and tested independently.

## After the restart · 22 December 2026

The Windows reboot is complete. Both SDK executables compiled. The release build, Clippy with warnings denied, six Rust tests, eight local Python checks, six kit tests and the 720-frame fixture passed. See `runs/post-restart.log`. GitHub main was still `2ea74b4` at the start of this pass. Keep the standalone experiments separate from the demo.

### Motion comparison

Each row is a separate 60-second P3 MP4 on the 240 Hz synthetic counter. Acquisition limit and pre-roll are FFmpeg settings. All files had 7,200 H.264 packets, correct PTS, DTS and durations at 120/1, zero B frames, no invalid stripe IDs, no unknown IDs, no regressions and no source slot misses. Logs are under `runs/P03-20261222-<run>/`. The baseline was rechecked in `recheck.json`. Each later run includes `summary.json` and `repeat_slots.csv` with zero-based positions.

| Run | Limit | Pre-roll | Unique | Repeats | Longest repeat streak |
|---|---:|---:|---:|---:|---:|
| 133607-400377 | 120 | 0 s | 7014 | 186 | 8 |
| 133720-820622 | 240 | 0 s | 7197 | 3 | 2 |
| 133919-401413 | 240 | 2 s | 7200 | 0 | 0 |
| 134245-548452 | 240 | 2 s | 7199 | 1 | 1 |
| 134353-155748 | 240 | 2 s | 7199 | 1 | 1 |

The last two files each repeated slot 4. Raising the acquisition ceiling is the more promising change. The effect of warm-up alone is uncertain. Keep the original 120 limit available as the control. Dropping excess inputs from a 240 Hz source during rate conversion is expected. This test spends GPU work on scaling excess frames and does not measure gameplay impact or final recorder performance.

### Windows acquisition and clock checks

The native WGC probe accepts only the sibling counter executable, PID, HWND and window class. The capture pool signals an owner thread, which drains a bounded number of frames. The callback time is a wake signal that may cover multiple frames. Each 8-second test simulated 840 output deadlines after one second of warm-up. This offline model uses all timestamps and does not implement a bounded production queue. Repeats here count reused timestamps, not decoded images.

| Run | Buffers | Applied interval | Acquired/s | Simulated repeats | p99 selected age |
|---|---:|---:|---:|---:|---:|
| 134118-988997 | 2 | 16 ms default | 58.88 | 427 | 18.35 ms |
| 134131-384572 | 2 | 4.17 ms | 222.75 | 0 | 5.04 ms |
| 134143-788482 | 2 | 8.33 ms | 113.00 | 51 | 12.01 ms |
| 134156-190467 | 3 | 16 ms default | 58.88 | 428 | 17.63 ms |
| 134208-590180 | 3 | 4.17 ms | 194.25 | 3 | 8.32 ms |
| 134220-990494 | 3 | 8.33 ms | 109.75 | 81 | 10.10 ms |

The three-buffer 4.17 ms run also missed one source slot. Retain two buffers with a requested 41,667 × 100 ns interval for further tests. The first raw trace at 134029-201867 exposed WGC stamps ahead of dequeue. Median signed acquire minus WGC time was approximately −7 ms. Preserve these residuals and wait until both acquisition and source time are eligible. Verify actual clock behavior across adapters and WASAPI before using it for A/V sync.

### Native conversion

The optional P15 path checks format support, copies valid BGRA into one owned GPU texture and requests a progressive Rec.709 studio-range 1920 × 1080 NV12 video processor blit once per occupied 120 Hz acquisition bucket. A GPU event checks batch completion. The first trial timed out. Moving completion before session teardown and polling for the returned event value allowed 960 submissions in 8 seconds at 134721-221090. The 60-second repeat at 134800-196945 completed 7,189 conversions across 7,200 acquisition buckets. Eleven buckets had no submission, exceeding the seven-miss budget. The offline timestamp model counted five repeats over 7,080 deadlines after its one-second warm-up. This is a separate measure from live conversion. No CPU readback, image quality validation, NVENC interop or per-frame GPU cost measurement is included in this path.

```powershell
.\lab\build-counter.ps1
py -3.12 -B lab\probe.py --hz 240 --seconds 60 --preset p3 --limit 240 --warmup 2
py -3.12 -B lab\probe.py --hz 240 --seconds 8 --wgc --interval 41667 --buffers 2
py -3.12 -B lab\probe.py --hz 240 --seconds 60 --wgc --interval 41667 --buffers 2 --convert
```

## Deadline-based native conversion

The earlier 7,189 count measured occupied arrival buckets. A frame can arrive ahead of its WGC timestamp. Grouping by arrival lost opportunities and did not establish whether an output slot actually had an eligible picture. Keep that implementation as the `--convert` control. The new `--paced` trial uses a high-resolution timer plus capture events, one second of pre-roll and 120 deadlines per second derived from the QPC origin.

Two owned BGRA surfaces hold the candidate for the next deadline and one lookahead candidate. Incoming frames overwrite older choices for the same deadline. Only the newest eligible image is converted. The owner releases each WGC frame immediately after copying. Excess source copies are a cost to measure. No fallback to the desktop or duplicate blit is allowed. A late wake skips elapsed slots. A single completion event verifies the batch. The selection trace measures CPU submission times, not GPU completion latency.

| Run suffix | Requested interval | Conversions | Misses | p99 selection age |
|---|---:|---:|---:|---:|
| 135321-563656 | 4.17 ms | 7,195 | 5 | 8.112 ms |
| 135516-910203 | 3 ms | 7,200 | 0 | 8.146 ms |
| 135731-565059, diagnostic | 3 ms | 7,200 | 0 | 8.287 ms |
| 135837-203058 | 3 ms | 7,200 | 0 | 7.729 ms |
| 135942-753278 | 3 ms | 7,200 | 0 | 8.486 ms |

All trials used two WGC buffers and a 240 Hz source with no skipped source slots. Independent replay of the traces found five isolated deadlines with no new eligible input at 4.17 ms. See `cadence.json` for the first run and `summary.json` for subsequent runs. The three regular 3 ms trials met the miss budget. One exceeded the 8.33 ms p99 age goal. Use 3 ms as a candidate on this machine. These are short synthetic tests, with no Siege measurements.

The opt-in `--inspect` trial samples two 1920 × 2 strips through a bounded, nonblocking staging ring. The 60-second diagnostic returned all 7,200 distinct IDs from successful source submissions with no parity, guard, chronology or readback failures. Black and white were 16 and 235. Six RGB patches mapped to studio-range Rec.709 within one code value. The measured p99 from the counter's Present call start to selection was 17.57 ms, distinct from WGC stamp age. This verifies the native NV12 output before any encoding. The existing FFmpeg NVENC tests use a separate path.

```powershell
.\lab\build-counter.ps1
py -3.12 -B lab\probe.py --hz 240 --seconds 60 --wgc --interval 30000 --buffers 2 --paced
py -3.12 -B lab\probe.py --hz 240 --seconds 60 --wgc --interval 30000 --buffers 2 --paced --inspect
```

## P18 stretched SDR geometry

The synthetic source paints four corner patches, a central cross and a moving ID. Each five-second run uses the entire visible crop stretched to 1920 × 1080. The odd source has one replicated right column in owned BGRA storage. Only the visible width enters the transform. The geometry diagnostic stages a single final NV12 frame outside the sampling loop. It checks corner levels to two code values, reticle centre to one pixel, span to two pixels, and the red edge in luma and chroma.

| Run suffix | Source | Reticle span in pixels | Centre offset | Red luma and chroma bounds |
|---|---|---|---|---|
| 141503-400405 | 2560 × 1440 | 36 × 36 | 0, 0 | 48 × 48 |
| 141513-855998 | 1920 × 1440 | 48 × 36 | 0, 0 | 64 × 48 |
| 141524-277596 | 2293 × 1440 | 42 × 36 | 0, 0 | 54 × 48 |

Each trial returned 600 distinct IDs with zero misses and matching corner values through the outermost pixels. The wider cross in the last two rows reflects the requested stretch. These checks cover the synthetic target on this driver. Other aspect policies, fine chroma phase, preview parity, HDR and game HUD quality remain untested.

```powershell
foreach ($width in 2560,1920,2293) {
    py -3.12 -B lab\probe.py --hz 240 --seconds 5 --wgc --interval 30000 --buffers 2 --paced --inspect --geometry $width
}
```

## P07 silent playback clock

Run `py -3.12 -B lab\probe.py --hz 240 --seconds 30 --wgc --interval 30000 --buffers 2 --paced --silent-clock` after building the probes. This flag opens a nonpersistent shared output stream with silent buffers. No input or loopback is opened. The report compares WASAPI IAudioClock positions against QPC over the same interval as WGC. Position frequency, mix rate and QPC frequency have distinct units.

At `runs/P03-20261222-141754-295888`, the device reported 3,072,000 position units/s, 384,000 Hz mix rate and 10 MHz QPC. There were 1,990 valid samples over 30.975 s with no empty buffers, repeated positions or low-accuracy returns. The fitted slope was +10.92 ppm, with a final offset of +0.302 ms relative to the first sample and a largest step of 0.187 ms. Median return minus audio stamp was +0.0007 ms. Median WGC acquisition minus stamp was −7.335 ms. Preserve those separate observations. Do not hardcode a correction.

The simultaneous run submitted all 3,600 conversions. The p99 selection age was 8.478 ms, above the stretch goal. A silent output clock cannot establish capture packet alignment, lip sync, long-term drift or device recovery.

## M1 native encoder follow-up

See [M1 review](M1-REVIEW.md) for the review steps, four-display check, 24 new screenshots and native encoder results. UI commit `0e649f9` includes the accessibility coordinate fix. Lab commit `d4f2e4d` includes the selected-window WGC → D3D11 → NVENC path and its trace auditor. The P1 six-slot video processor candidate delivered 7,200 unique frames in each of four synthetic minutes at 1080p120. P3 and P5 had consecutive misses in some runs. Inspect `runs/m1-native.csv` for successful and failed cadence trials.

## Earlier checklist before M2 · 22 December

Review the shell with the owner. Run repeatable Siege off/off controls and log variance separately. Validate capture packet timing with a controlled audio fixture. Measure video-processor GPU cost and real motion quality before selecting a production path. Keep Live offline and require explicit opt-in for any desktop scope.
