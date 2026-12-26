# Capture performance trial

The 23 December 2026 desktop trial used a 2240 × 1260 synthetic motion counter paced at 240 Hz. Vesper was open on Capture at 1080p120, 40 Mbps, 60 seconds, game audio only. The game was also open. No elevated trace session was used.

| Replay | Preview | Measured seconds | Counter fps | p99 return interval (ms) | GPU % | Encoder % | Working set (MiB) |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Off | Off | 19.65 | 239.80 | 4.765 | 46.57 | 0 | 134.41 |
| On | Off | 25.55 | 239.73 | 4.696 | 50.96 | 11.48 | 227.70 |
| On | On | 30.49 | 234.92 | 9.731 | 52.44 | 11.72 | 232.51 |
| Off | On | 12.74 | 240.00 | 4.796 | 48.00 | 0 | 135.69 |

The recorder emitted 8,292 packets for 8,292 slots, with 20 repeated input frames, zero recovered slots and zero encoder starvation. Recording lasted 69.1 seconds. No save was requested during this trial. A separate 60 fps recording test saved 85 frames with zero timing errors and 68,000 game audio samples without padding.

The counter measures successful Present returns. A paced source can hide loss of headroom. The simultaneous preview and capture interval showed clustered misses. Repeat with reversed ordering and a matched foreground game workload before attributing the difference to the preview. GPU and encoder utilization are device-wide. Memory and CPU include the main release Vesper processes, wgc and audio helpers, excluding the Python bridge. The low complexity synthetic source compresses unusually well.

## Stationary Siege run and follow-up

Before the reconnect and independent preview visibility changes, the 2560 × 1440 aiming-lane session `window-1798048467596863800` ran for 332.60 seconds at 1080p120. It produced 39,912 encoded slots, including 4,163 repeats and no encoder starvation. The totals include time with the game in the background. The video pool allocated 307,888,128 bytes. Two game-audio replays passed full decode and packet grid validation, with zero padded audio samples. Dispatch-to-ready took 3.193 and 3.136 seconds. Run `python -B lab/check_soak.py <replay.json> <clip-folder>` for a comparable run with at least two full clips.

The foreground HUD showed 142–145 fps across six baseline readings and 134–145 fps across recording spot checks. These sparse readings include the cost of observing the window. Standard-user PresentMon access was denied. They cannot establish frame-time percentiles or a causal FPS difference.

The final recovery test `window-1798058850802559500` used a synthetic presentation stall followed by a window minimise/restore. It completed two reconnects and three saves. The preview uses a separate visibility check while registered so a blocked UI repaint need not keep the thumbnail visible. The desktop geometry check passed on Siege, but the updated background visibility behavior still needs a foreground game retest.

## Game first · pending gameplay validation

Capture → Recording → Priority is available with replay stopped. Auto chooses Game first for the verified RocketLeague.exe process and Standard for other applications. A manual selection applies to all windows until changed. The active mode appears in the Recording panel. The choice persists in capture-priority.json alongside recording.json.

Game first requests an input interval of two thirds of an output frame period (5.56 ms at 120 fps) with the usual 2 ms minimum. This can reduce WGC traffic at high source rates and can also increase repeated images. The output grid, bitrate and retention are unchanged. Vesper requests a lower scheduling priority on its own D3D device, uses below-normal priority for FFmpeg and ffprobe saves, and publishes meter snapshots less frequently while the game has focus.

Session window-1798062730610385800 overlapped a Rocket League session. At 2560 × 1440 input and 120 fps output it logged 717,495 frame wakes over 382,747 output slots, two recovered slots and no encoder starvation. These are recorder counters. They cannot establish game frame times, input latency or packet loss. Future replay.json reports include input frames, texture copies, superseded inputs, requested and applied capture interval, and whether the GPU priority request succeeded.

Compare replay off, Standard and Game first at the same Rocket League frame cap, map and graphics settings. Check game frame-time percentiles separately from recorder repeats, and use the game's network indicators for packet loss. Include steady play and a hotkey save as separate intervals.

## Memory · 24 December 2026

`lab/memory_probe.py` plays a local clip in a window, records it through the desktop bridge and samples private working set across the recorder processes. The motion counter compresses too well for this test. These are single runs on one source clip at 1080p120, 40 Mbps with game audio. The app window is not included.

| Private working set (MB) | Before | After |
| --- | ---: | ---: |
| 60 s replay, buffer full | 388.0 | 362.7 |
| 60 s replay, peak during two overlapping saves | 505.5 | 449.2 |
| 60 s replay, after saves | 402.1 | 378.8 |
| 15 s replay of a quiet scene, encoder change alone | 134.5 | 112.8 |

- **Quality target.** Replay uses VBR with target quality 20. The selected bitrate is now a ceiling. The quiet scene averaged 27–28 Mbps instead of 38.7. Busy scenes still reach the ceiling and keep their full size.
- **Audio.** Each route keeps the history plus 4 s, down from 40 s extra. A save or recording part restores the longer window for 40 s so that a queued save keeps its sound. Packets with a peak of at most one 16-bit step share one silent block.
- **Pages.** Spare replay pages above one GOP return to Windows after a save or burst. Page lists move to the next group, which restores zero steady allocations in `arena_bench`.
- **Processes.** Helpers run detached, without a console host. Boundary checks decode on one thread.

The rate study used P1 H.264 through FFmpeg on six 5 s gameplay excerpts recorded at 138–265 Mbps. On the quiet excerpt, quality 20 used 29.07 Mbps against 40.28 for CBR, with VMAF 96.59 against 96.44 and SSIM 0.9973 against 0.9969. On the other five, mean VMAF differed by at most 0.10. The lowest 1% of frames ranged from 1.10 lower to 2.07 higher. HEVC at 28 Mbps, AV1 at 26 Mbps and H.264 P3–P5 at 34–36 Mbps all scored below 40 Mbps P1 in three busy excerpts, so none reduces memory at equal quality there.

Preventing D3D11 driver threading saved under 1 MB and was not kept. Compressed video is about 300 MB per busy minute at 40 Mbps. Below that needs a shorter history or a lower bitrate. Game frame times were not measured.

Run `python -B lab/memory_probe.py <clip.mp4>` for the full test, or add `--profile 120,40,15 --quick` for startup cost.

## Repeat

1. Open the main release, keep Capture visible and disable preview. Use the default profile and game audio only.
2. Run `.\lab\profile-capture.ps1 -Seconds 115` from the checkout in PowerShell 7 with nvidia-smi available. Choose only the Vesper motion counter in the window picker.
3. Leave replay off for approximately 25 seconds, start replay, then enable preview after 30 more seconds. Stop replay after a further 35 seconds. Keep the same window position throughout.
4. After the counter exits, run `python -B lab/profile_capture.py runs/capture-<timestamp>` using the printed directory. Inspect the matching replay.json for encoder errors. The script infers state from worker lifetime and the persisted preview preference. It discards four initial samples and two trailing samples per state. Keep the selected source visible throughout.

Local evidence is in `runs/capture-20261223-162430-994`, `runs/window-1798043096428422900` and `runs/window-1798042985908134000`.

## Replay and live together · 25 December 2026

`lab/cost_check.py` records a 240 fps test window at 1080p120, 40 Mbps for 60 seconds without sound, then adds a 1080p60, 6 Mbps rehearsal. Each row covers 15 seconds. CPU is a percentage of one core, and this processor has 16 threads. Two runs, before and after a change to the stream encoder:

| | CPU | Private memory | GPU | Encoder | Game p99 | Game p99.9 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Nothing | – | – | 16% | 0% | 4.59 ms | 4.64 ms |
| Replay | 2.9–8.9% | 251–254 MB | 22% | 12% | 4.60 ms | 4.66 ms |
| Replay and live, before | 23.9% | 938 MB | 29% | 23% | – | – |
| Replay and live, after | 32.3% | 705 MB | 31% | 24% | 4.68 ms | 4.90 ms |

The stream encoder now gets Direct3D textures and needs no CUDA context, which saves about 235 MB. The game kept 240 fps throughout. CPU differs between runs by more than the change itself, so no CPU saving is claimed. The test window is light and paced. A demanding game was not measured, so this does not show what a real game loses.

## Stalls keep the replay

The recorder used to restart after falling 250 ms behind, and after a game showed nothing new for one second. Each restart threw away the replay. A loading screen or a busy PC was enough, and this happened by itself right after a heavy build. It now catches up on delays of up to 2 seconds and repeats the last picture for up to 10. In `lab/stall_check.py` the recorder was frozen for 1.4 s and the game for 4 s. Two runs had no restarts, the right length and no timing errors.

## HEVC and AV1 for recording · 25 December 2026

Tested and not adopted. Three 12-second excerpts at 1080p60 were encoded with each codec at preset P1, low latency, no B-frames and target quality 20, as in replay. FFmpeg supplied the encoders. The excerpts came from H.264 clips, which may favour H.264 slightly.

| Ceiling | H.264 | HEVC | AV1 |
| --- | --- | --- | --- |
| 12 Mbps, VMAF | 90.4 · 79.9 · 82.3 | 90.5 · 80.1 · 82.8 | 90.9 · 81.2 · 83.5 |
| 20 Mbps, VMAF | 91.3 · 82.3 · 84.3 | 91.1 · 82.1 · 84.2 | 91.3 · 82.7 · 84.6 |

HEVC moved the score by less than half a point. AV1 gained up to 1.2 points and used 4 to 13% more data to do it. Neither saves replay memory at the same quality. Both would make clips harder to open in Windows and in editors. Slower AV1 exports do gain, so Studio offers them.

## The window at rest · 25 December 2026

With replay running and another window in front, the window drew twice a second and used 0.3 to 0.8% of one core and 152 MB. Closing it to the tray leaves 6 MB. Encoder options are measured in [Settings](SETTINGS.md).

AMD and Intel stay open, since this PC has no such graphics card. HDR screens are described in M2-REPLAY.md. What their conversion costs was not measured.

## Cards without NVENC

Capture tries NVENC first, then AMD's own library. Where both are missing it uses the graphics card's own encoder through Windows (`lab/windows_encoder.h`), which AMD, Intel and NVIDIA drivers all offer. Exports, joins, reels and streams do the same through `ui/src/work/coder.rs`, which rewrites the FFmpeg commands. `VESPER_ENCODER=windows` takes this way on any PC.

On an RTX 4070 SUPER, NVIDIA's encoder through Windows passed the capture, shortcut, start, failure and streaming checks, and 39 of 42 export and job tests. The other three show its limits: HDR export needs NVENC, AV1 has 8 bits instead of 10, and an exact cut encodes the picture again when another encoder made the recording. At about the same size its pictures measured 0.9 dB lower than NVENC's at 25 Mbps, and 1.3 dB lower at 8 Mbps.

**Recording with AMD's own library.** Since 1.2.1 an AMD card records through AMF, which its driver brings along (`lab/amd_encoder.h`). It is the same part of the card that Windows uses, but Picture quality, Favour dark areas and Encoder effort reach it now. Picture quality is a lowest quantiser under the chosen bitrate, because replay memory relies on that ceiling. Four pictures are encoded before each session. If that fails, or AMF fails later on, Vesper goes on through Windows. Each new capture tries AMF first again, and so does one that reconnects ten minutes after such a failure. A running replay is never interrupted for it. Pictures are still copied once, into a kind of texture that every AMD driver reads. Settings, This PC, shows who encodes and why. Without an AMD card here, `lab/amd_check.py` runs it against a stand-in for AMD's library (`lab/amf_stand_in.cpp`), which also answers late, refuses, mixes up pictures or dies. How a real card behaves has to be seen on one.

**Found on the way.** Asking which card a device is on gave back one reference too many, so every session through Windows' encoder crashed after its last clip was saved, and ended with an error. That was so since AMD and Intel cards could record. A clip above 480 MB, or a replay above 504 MB, was refused since 1.2.0 allowed larger ones; `lab/memory_check.py` now fills 925 MB and saves it. Also, NVIDIA's driver file alone no longer counts as an NVIDIA card: it can stay behind when the card is replaced.

**AMD's own encoder and upscaler.** Exports and conversions use AMD's encoder where its driver is installed and NVIDIA's is not (`ui/src/work/coder.rs`). Each kind of video is tried first with a few pictures. HEVC with ten bits makes HDR exports possible there. With **AMD upscaling** on, `sr_amf` enlarges the picture after the graphics tool, with version 1.1 or else 1.0. If a job fails that used either, it runs once more through Windows' encoder. Quality uses fixed quantisers near NVIDIA's numbers, which are a guess until someone compares pictures.

This was tested without such a card. FFmpeg accepted every option and stopped at the missing driver. A stand-in for FFmpeg (`lab/amd_stand_in.rs`) checked the options and had NVIDIA's encoder do the work, for a card that can do everything, an older one, one that refuses and one that fails halfway.

**No AMD or Intel card has been measured.** One person with an AMD card reported on 26 December 2026 that version 0.9.2 works, without details yet. Their drivers may differ in ways that only show there. A driver that sends its headers once, instead of with every keyframe, is prepared for but was not seen here.
