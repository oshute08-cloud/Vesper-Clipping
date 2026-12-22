# Vesper M0 and M1 checkpoint · 22 December 2026

## Resume after Windows restarts

Use the GitHub Desktop checkout under `C:\Vesper Project\Vesper\Vesper-Clipping`. The synced base was `fb446a0`. Keep the separate Documents copy, build kit and downloads intact. Visual Studio Community installed Desktop C++ and the SDK and returned 3010. Windows still needs a restart. GitHub Desktop authentication is separate from command-line authentication.

```powershell
.\vesper.ps1 doctor
.\vesper.ps1 verify
.\target\release\vesper-ui.exe
```

Open Home, cycle the buffer length and check the payload estimate. Siege is preselected. The game control cycles through lost, waiting and Siege. Ctrl+1 through Ctrl+5 switch pages. On Live, edit overlays, add and move the demo camera, press Escape, then repeat and Apply. Compare Capture. With the window focused, press F8 twice and open the newest Library tile. In Studio, mute Mic and queue a sample. The requested three seconds are capped at the clip duration. Minimise and restore. Close hides the window in the notification area. Click the tray icon to restore. Quit from Settings before rebuilding.

The Rust egui/Glow shell is a provisional renderer. The five tabs use synthetic mountain stills, simulated meters, a playhead and in-memory clip and job state. No stream, camera, mic, game or file recording starts. Settings includes low-space and missing-camera simulations. Native tray hiding retains this process, including UI resources. Global hotkeys, separate tray ownership, real media, durable state, output leases, history preservation on source switches and Follow Focus remain future work. The current demo clears history on source loss. No implicit desktop fallback.

## Evidence

Local logs and screenshots stay out of Git. See `runs/machine.json`, `runs/verified.log`, `runs/bench.log`, and `runs/M1/`. To regenerate screenshots, set VESPER_REVIEW_DIR to a fresh empty directory before launching the demo. Clear the variable afterwards. The app captures its own render target and exits.

- Git 2.56.1.windows.2, Rust MSVC 1.100.1, rustfmt, Clippy, Windows SDK 10.0.26100.0, Python 3.12.10, FFmpeg/ffprobe 2d91dece3c, PresentMon 2.6.1, WPR, WPA and xperf were found. Both Rust and D3D11 test executables linked and ran. The Visual Studio install supplied the performance tools.
- Windows 11 26H2 build 26300.10251, Ryzen 7 5800X3D, RTX 4070 SUPER 610.88, Ultimate Performance, 2560 × 1440 at 240 Hz, DXGI color space 0, 10 bits, HDR10 inactive. Saved Siege configuration showed 239.97 Hz, 2560 × 1440, VSync 0 and FPSLimit 0. Game build, actual presentation mode, VRR, HAGS, thermal stability and paired off/off noise remain unverified.
- FilmCraft 0.9.0, Video2X Qt6 and 120FPS method present. No preset changes or personal media tests. Editor compatibility and blur workflow still open.
- Six Rust tests, Clippy with warnings denied, release build, two probe-analysis tests and six kit tests passed. The fixture decoded 720 video frames with no grid errors and three AAC tracks. Fixture-to-null P3/P1/P5 elapsed times were 1.270/0.876/2.525 seconds. Earlier P05 and P06 results remain in the README.
- Tested the UI with injected egui keyboard and pointer events at logical sizes corresponding to 1080p and 1440p at 100/125/150%. Native minimize/restore, close-to-tray and the restore callback worked. A posted mouse click timed out. Windows UI Automation successfully invoked Settings and Quit on the same test process. Physical multi-monitor DPI changes, manual keyboard-only navigation and idle memory checks remain open.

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

## Before M2

Review the shell with the owner. Run repeatable Siege off/off controls and log variance separately. Prioritize selected-window acquisition with timestamped callbacks, frame-pool and interval comparisons, P07 clock calibration and GPU conversion diagnostics before adding a replay ring. The FFmpeg test does not expose per-stage QPC timings or prove a zero-copy path. Keep Live offline and require explicit opt-in for any desktop scope.
