# Vesper M1 review and capture feasibility · 23 December 2026

**Decision.** Close the M1 demo and selected-window feasibility milestone. The owner approved the interface. The automated walkthrough, synthetic encoder evidence and constraints are documented below. Real recording, the paired live performance budget and device synchronisation have separate acceptance tests. No production recorder or stream has been enabled.

Local SHA-256 build identifiers for the review executable and final probe are `BBBD53ABB764ABD8A77708DF98F1BF14007C0A135267B817DC1B4ECA63802B2F` and `37873246BECF647C7ECB7B1B2884F530D61100C6CF7C22C6C1BE09F2668BE75F` respectively.

**Owner review.** The owner approved the graphite shell at `8100aa3` and requested rounded window corners as a final detail. Keep the integrated title area, white V, blank media slots, shared controls and Auto or 50–100% scale. The new Windows build requests rounded corners in a normal window and square edges in maximised and F11 views. Compositor policy can override the request.

**Scope.** The build kit separates the M1 UI walkthrough and independent moving-counter probe from the M2 replay implementation and the M3 matched gameplay and audio tests. The demo has no live recording backend. The only Siege data collected here is presentation timing. No game pictures, screen content, keyboard or mouse events, microphone, chat or playback audio were captured.

## Frozen demo behaviour for the next stage

| Action | Observable contract |
|---|---|
| Home, Library, Capture, Studio, Live | One header in that order. Ctrl+1–5 selects a tab. Settings returns to the previous tab. F11 toggles fullscreen. |
| Replay and saves | Show available history and the estimate for the selected length. In the focused demo F8 creates a new ID per accepted save. Early saves use available history. Source loss, replay off or low space cannot publish a new clip. |
| Editing | Open a private, revision-checked draft for exactly one output. Escape and Cancel leave the committed layout unchanged. Apply validates the camera and geometry. A Live camera does not enter a Capture save. |
| Library and Studio | Show newest first. Opening a clip selects its ID. A queued sample snapshots the playhead, track mix and at most three available seconds. Cancellation removes the sample. |
| Window lifetime | Minimise stops drawing. Close unloads the view and retains the session, draft and scale in the tray. Restore pauses playback. Confirm a simulated recording stop before quitting. Quit discards demo state. Only the scale preference persists across launches. |

The combined walkthrough test exercises the normal window with the title area, buffer changes, a camera move on Live, cancel then apply, two early F8 saves, opening the newest clip, muting Mic and queueing the sample. The keyboard, negative-path and session tests exercise the remaining contracts. The M2 backend must give real saves an explicit pending state and only publish validated output. Demo IDs are in-memory only.

Windows reported corner preferences 2 → 1 → 2 for normal, maximised and restored, then 2 after both tray restores. All 21 Capture buttons stayed in bounds across four monitors, each at 96 DPI. Static and minimised samples each drew zero frames in one second. See `runs/Displays-20261223-005350-739.json` and `runs/P23-20261223-005356-723.json`. Different display scales were simulated. A physical mixed-DPI move remains untested.

## Siege control

The owner held a fixed view in the shooting range. Vesper was fully closed at both checks. Intel PresentMon 2.6.1 targeted RainbowSix.exe PID 20952 for 245 seconds after a 15-second delay, with input and GPU tracking off. The trace contained 55,685 presents on one DXGI swap chain. The analyser uses adjacent 120-second windows beginning two seconds after the first present and drops only the first interval of each window.

| Off window | Mean FPS | 1% low FPS | p99 ms | p99.9 ms | Worst ms | Over 8.33 ms |
|---|---:|---:|---:|---:|---:|---:|
| A | 227.25 | 169.81 | 5.5753 | 6.2803 | 10.2875 | 3 |
| B | 227.31 | 171.48 | 5.5604 | 6.0840 | 8.9079 | 1 |

Both windows used Hardware Independent Flip with zero reported drops. Average FPS changed +0.026%, 1% lows +0.985% and p99 −0.0149 ms. This measures within-session stationary drift only. There were no independent pairs, moving routes, recorder-on comparisons or means to rule out ETW loss. GPU utilisation at the endpoints rose from 21% to 97% and temperature from 50 to 72 °C. Encoder utilisation was 39% at both checks with Vesper off. No other process was stopped. The machine used the RTX 4070 SUPER, driver 610.88 and Ultimate Performance. The game file reported only 1.0.0.0, so its precise patch, current graphics options, VRR and frame generation are unverified.

The raw CSV, session and result are under `runs/Range-20261223-004715-130/`. The lab script requires an explicit running Siege PID and administrator consent for the signed, pinned Intel executable. It changes no group membership. Run only with the owner's timing consent and the game ready.

## Independent probe evidence

All local run names below are relative to `runs/`. Earlier raw logs, screenshots and detailed trials are indexed in [M1 review](M1-REVIEW.md) and [checkpoint](CHECKPOINT.md). Required rows evaluate feasibility. Optional comparison rows do not authorise a change of capture scope.

| Kit IDs | Result and decision |
|---|---|
| P07 | The 3 ms minute below recorded 3,801 silent WASAPI clock readings over 60.98 s. Drift was −14.91 ppm and the final relative offset −0.91 ms. No repeated position, empty buffer or low-accuracy sample. A separate offline H.264/AAC file injected 0, +25 and −25 ms offsets at three instants. All nine detections were within three samples at 48 kHz, with zero measured drift. See `Markers-20261223-005904-492498`. Capture-device packet timing, live lip sync and 30-minute stability remain for the audio stage. |
| P08–10 | Window-only WGC, two versus three buffers, OS default, 8.33, 4.17 and shorter intervals. Keep two buffers. The moving counter and the independent Siege off sample do not establish game capture cost. |
| P11–12 | Defer the alternative Rust adapter benchmark. Keep monitor capture disabled. The selected-window path met cadence and desktop capture lacks opt-in. |
| P13–14 | Six eight-second WGC runs at 240 Hz with one second of pre-roll each, in mirrored order. See the table below. Keep selection before conversion and a high-resolution timer plus arrival events. |
| P15–18 | Tested video processing, RGB and fused compute. Both compute group sizes produced identical full NV12 images on four spatial phases. All crosshair offsets were zero. See `Chart-20261223-005709-194182` and the earlier three stretched-crop tests. |
| P19–20 | Four, six and eight slots tested. Retain six for comparison. Two stress runs each rejected 31 obsolete completions after bitrate changes. Handles were stable between resets, though these short trials do not prove leak freedom. |
| P21–22 | P1, P3 and P5 plus P3 buffer variants on one uncompressed input. See below. Gameplay quality and the paired game cost of each profile remain unmeasured. |
| P23 | Four-display and tray restore checks passed as described above. |

### Selection results

Each suffix identifies a `P03-20261223-` run. Input counts exclude warm-up. Age is measured from the WGC timestamp. Wakes include warm-up.

| Run | Policy | Inputs | Conversions | Misses | Age p99 ms | Wake lateness p99 ms | Frame / timer wakes |
|---|---|---:|---:|---:|---:|---:|---:|
| 005503-556563 | Every arrival | 1601 | 1601 | — | — | — | 1801 / 0 |
| 005517-199560 | Arrival only | 1578 | 959 | 1 | 10.164 | 6.066 | 1783 / 0 |
| 005530-867611 | Timer | 1621 | 960 | 0 | 7.967 | 0.545 | 1819 / 960 |
| 005544-431497 | Timer | 1585 | 960 | 0 | 7.799 | 0.623 | 1785 / 960 |
| 005558-032843 | Arrival only | 1602 | 960 | 0 | 10.678 | 6.250 | 1801 / 0 |
| 005611-609231 | Every arrival | 1546 | 1546 | — | — | — | 1744 / 0 |

Timed runs converted 1,920 of 3,206 received frames. The extra lookahead surface increases observed local GPU residency by about 10.93 MiB relative to converting every input. These are counts and snapshots, not measured savings in total GPU time.

### Scaling and encoder quality

The offline chart compares 2560 × 1440 BGRA to 1920 × 1080 NV12, with an FFmpeg Lanczos reference. The table gives mean absolute differences in code values across four spatial phases. The first three columns measure luma. The final column combines U and V. Differences include chroma siting and filter choices. Check real footage before interpreting a lower number as a visual preference.

| Path | Reticle | HUD | Wire | Wire chroma |
|---|---:|---:|---:|---:|
| Video processor | 2.160 | 0.918 | 5.321 | 10.829 |
| Fused 8 × 8 and 16 × 8 | 2.160 | 0.919 | 5.326 | 5.430 |
| Offline bilinear | 2.237 | 1.305 | 3.938 | 2.748 |

Each D3D path reads the same uploaded chart. The visible BGRA payload is 14,745,600 bytes and NV12 output is 3,110,400 bytes. The fused shader writes no intermediate image. These are surface sizes, not physical memory bus measurements. Full readback is confined to the offline chart tool.

In `Motion-20261223-005332-322300`, FFmpeg supplied the same 720 raw frames to NVENC at a target 40 Mbps, 1080p120, 120-frame GOP, zero B frames, no lookahead or AQ. All five files passed the packet timeline and frame-count checks. The actual rates differ. These are short codec-only comparisons, not native live throughput measurements. Review the per-frame metric files and reference-over-decoded HUD crops alongside the summary.

| Preset and VBV | Actual Mbps | Largest GOP bytes | Mean SSIM | Worst SSIM | HUD p01 | Reticle p01 |
|---|---:|---:|---:|---:|---:|---:|
| P3 default | 42.26 | 5,651,533 | .9184 | .9029 | .9102 | .8649 |
| P1 default | 42.16 | 5,598,531 | .9204 | .9073 | .9046 | .8673 |
| P5 default | 42.32 | 5,640,612 | .9182 | .9032 | .9160 | .8577 |
| P3 250 ms | 40.86 | 5,512,832 | .9170 | .8986 | .9094 | .8631 |
| P3 1 s | 41.77 | 5,670,101 | .9177 | .9011 | .9080 | .8670 |

P1 led the whole-frame SSIM results, while P5 led the lower tail of the HUD measurements. Text remained legible in the five worst whole-frame crops, with visible softening around fine lines. The smaller P3 buffer reduced peak GOP size at a lower measured bitrate and worsened the lowest whole-frame score. Retain P3 as the baseline and P1 as the performance candidate. Do not select a production quality setting from these patterns alone.

### Full-minute recheck

The synthetic 240 Hz counter fed two WGC buffers, timer plus arrival selection, the 16 × 8 shader and six NVENC P1 slots. Header, timestamps, source IDs, colour patches and slot ownership were rechecked from the saved output. See `runs/m1-intervals.csv` and `runs/P03-20261223-010008-099576/counter.png`. The last column includes time from the source Present call to observing encoder completion.

| Run | Requested interval | Acquisitions/s | Unique frames | Misses | Selection p99 ms | Median shader µs | Present to ready p99 ms |
|---|---:|---:|---:|---:|---:|---:|---:|
| 005747-664699 | 3 ms | 200.23 | 7,200 | 0 | 8.3680 | 14.112 | 21.1516 |
| 010008-099576 | 2 ms | 224.79 | 7,200 | 0 | 6.3285 | 13.984 | 16.2646 |
| 010230-267974 | 2 ms | 227.61 | 7,200 | 0 | 7.9082 | 13.952 | 18.3423 |

**M2 candidate.** Start with 2 ms when supported, two WGC buffers, the timer, fused 16 × 8 conversion, six slots and P1. Retain 3 ms and the video processor as controls. The 3 ms trial passed cadence but exceeded the 8.333 ms selection-age goal. Both 2 ms trials cleared it while acquiring 12–14% more inputs. The second 2 ms run observed 216.35 MiB private commit and 121.65 MiB local GPU residency before drain. These readings cover the instrumented capture process only. Verify the extra copies under load before choosing a default.

**Open validation.** Keep the results for P08 and P21 limited to the tested stages. A stationary off sample and a separate synthetic window cannot establish the cost of acquiring or encoding Siege. Obtain explicit game capture consent for a matched moving-route test, control background encoder activity, and measure the real replay backend when available. Mixed physical DPI, blind real-motion review, device capture alignment and long-session leak checks remain unverified. Do not enable monitor fallback.

The automated suite passed 27 Rust tests, 38 lab tests and six kit tests. See `runs/m1-acceptance-verify.log` for Clippy, release compilation and the 720-frame fixture. Keep the data under `runs/` local. The standalone lab programs do not link into the demo.

### Reproduction

From the checkout, run the GPU comparisons separately while the game is closed. The WGC probe shows its own animated test window. The quality test writes a 2.24 GB synthetic master to a fresh local folder.

```powershell
.\vesper.ps1 verify
.\lab\check-tray.ps1 -Cycles 2 -Seconds 1 -Menu -Displays
.\lab\build-counter.ps1
py -3.12 -B lab\chart.py
py -3.12 -B lab\motion_quality.py
py -3.12 -B lab\av_markers.py
$base = @('-3.12','-B','lab\probe.py','--hz','240','--wgc','--buffers','2')
foreach ($mode in 'every','arrivals','paced','paced','arrivals','every') {
    $flags = @(switch ($mode) { 'every' {'--every'} 'arrivals' {'--paced';'--arrivals'} 'paced' {'--paced'} })
    py @base --interval 30000 --seconds 8 @flags
}
foreach ($interval in 30000,20000,20000) {
    py @base --interval $interval --seconds 60 --paced --nvenc p1 --slots 6 --transform cs16 --silent-clock
}
```

The independent Siege control uses `.\lab\range-baseline.ps1 -GameId (Get-Process RainbowSix).Id` after fully quitting Vesper. Return to the range within 15 seconds of approving PresentMon and keep the view fixed for 245 seconds. Supply the printed run directory to `py -3.12 -B lab\range_report.py`. Check the presentation mode and background load before interpreting the result.
