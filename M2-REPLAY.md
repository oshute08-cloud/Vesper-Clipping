# M2 replay lab

## Desktop preview

Build the native tools with `.\lab\build-counter.ps1` and the UI with `cargo build --release --workspace --target-dir target/m2-verify`. Launch `target\m2-verify\release\Vesper.exe`. This development build needs the checkout at build time and runtime, the local Python 3.12 installation under LocalAppData, the pinned FFmpeg tools and an NVENC GPU. Leave the native executables in target/release.

1. Open **Capture → Game window replay**. The picker lists visible application windows, including non-games. Refresh after launching your game. Choose the intended window by process ID, executable and title.
2. Select **Start window replay** to capture the whole selected window, including any visible in-window overlays. Keep it visible and at a fixed size. There is no automatic switch to a replacement window or desktop. Other tabs and the Library still show demo content.
3. After warm-up, press **F8** or click **Save replay**. The tray also offers save and stop. Closing to tray preserves the independent session. **Stop capture** ends it. A session lasts at most two minutes. Use Refresh and select again for another session.
4. Use **Play latest clip** or **Open clip folder**. Published files remain in `runs/window-<session>/replay-<slot>.mp4` after exit. These are local project files in an ignored directory. Move clips you want to keep before cleaning runs.

The selected path checks HWND, PID and process creation time. Titles and picker contents stay out of saved traces. The synthetic benchmark still requires the sibling counter. Never use the picker for a private window. The fixed 1080p120 profile scales to 16:9, so use a 16:9 game window. There is no audio yet. Low frame rates can repeat the last GPU input for up to half a second. A resize, source loss, missed deadline, encoder starvation or exhausted history can end the trial. There is no automatic rearm.

Run `cargo test -p vesper-ui selected_counter_roundtrip -- --ignored --nocapture` on the development desktop to exercise the selector with the synthetic window. This temporarily registers F8. The test checks stale identity rejection, drives the actual egui controls, serializes and restores the tray session, saves and stops. Run window-1797989728018773600 saved 196 frames with zero grid errors and a 305.68 ms dispatch-to-ready interval. Physical F8, live gameplay, sustained low-rate sources and independent tray operation still need manual validation.

## Siege shooting range

On 23 December 2026 the on-device test used the 2560×1440 Rainbow Six window in the stationary aiming lane. The corrected UI executable is `target\release\Vesper-M2-controls.exe`. The older Vesper-M2.exe can still be running separately. The Capture controls popup, separate player window and correct Explorer session folder were all observed. F8 was sent through Computer Use with the game in focus. Only video from the selected window went to the recorder.

Use `py -3.12 -B lab\window_report.py runs\window-<session> --start 60 --seconds 60` to audit the second minute. Each run produces 7,200 output slots in this interval. The report separates distinct WGC input timestamps from intentional repeats. It checks input eligibility, packet order, encoder completion and the newest eligible frame at each saved endpoint. These counts cannot measure game FPS or prove visual uniqueness.

The initial session 1797994397295037300 received about 29 WGC frames/s while the game was in the background. Use the foreground portion only for the comparison. The first two full saves took 1.996 and 1.840 seconds. PresentMon denied unprivileged trace access. There is no matched game overhead measurement.

The 1 ms experiment 1797994649463096800 did not improve delivery. The selected mode therefore retains the 2 ms interval. It now has one additional GPU input so two pending frames can survive a short burst. The older candidate is used only when less than 8 ms old at selection and never at a save mark. A first attempt in 1797994841308204000 allowed two future arrivals to evict the only eligible frame. The offline checker rejected slot 772. The native regression test reproduces this arrival order.

The following measurements use the second minute of each stationary session with Siege in the foreground. They are single observations. Background load was not controlled. The 1 ms trial also included an offline decode during part of this interval.

| Session | WGC setting | Arrivals/s | Fresh inputs/s | Repeats / 7,200 | Fresh age p99 | All frames age p99 | Deadline to encoded p99 |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1797994397295037300 | Original 2 ms | 137.67 | 113.53 | 388 | 8.66 ms | 13.89 ms | 16.94 ms |
| 1797994649463096800 | Original 1 ms | 136.62 | 111.85 | 489 | 8.71 ms | 13.40 ms | 18.13 ms |
| 1797995073178496100 | Buffered 2 ms | 137.57 | 116.80 | 192 | 11.40 ms | 13.45 ms | 17.88 ms |

The buffered variant reduced repeats by 50.5% in this comparison. It costs an extra BGRA input texture and increases the age of fresh inputs that would otherwise have been discarded and followed by a repeat. The 8 ms threshold controls when to retain a newer frame for later use. It cannot bound the age of that frame when no newer input arrives. The fresh age target of 8.33 ms at p99 remains open. Check a moving route before generalizing this result.

The final session completed all 14,400 output slots with zero NVENC starvation. The compressed page pool allocated 308,019,200 bytes. F8 published replay-9068.mp4 in 1.817 s, including 0.995 s validation. The 302,584,532-byte file lasted 60.575 s including IDR alignment. FFmpeg decoded all 7,269 frames with strict error handling. The grid and newest eligible endpoint checks passed. This proves the local video path only. Audio, continuous sessions, matched game frame-time costs and remaining M2 fault tests are still open.

## F8 saves

After building, run `py -3.12 -B lab\replay.py --seconds 30 --f8` to register global F8 temporarily for this synthetic session. Press F8 after warm-up. The console reports admission and then file readiness separately. No press means no clip. A conflicting hotkey owner causes a clear startup error. Registration ends when the capture loop exits or after 128 requests.

The capture thread timestamps WM_HOTKEY dispatch with QPC and reserves one of two native transfers. It targets the first deadline at or after dispatch and waits for that exact encoded slot. Requests during warm-up, after the last deadline, at a duplicate slot or beyond capacity are declined. A separate thread prints the result. The native hotkeys array in replay.json includes the request ID, mark, target slot, decision and internal admission time. This timing excludes keyboard delivery, console output and file writing.

Run `py -3.12 -B lab\replay.py --test-f8` for two thread-local messages without registering F8 or sending keyboard input to other applications. In runs/M2-20261223-012120-078474 the marks selected slots 181 and 211. Both clips decoded fully with 182 and 212 distinct IDs, zero timing errors and identical bytes for all 182 shared packets. Admission took 0.0017 and 0.0005 ms. A physical keypress remains unverified.

## Reproduce

For the full F8 timing trial use `py -3.12 -B lab\replay.py --test-f8 --seconds 93`. Test mode uses 90 and 90.25 seconds for sessions at least 92 seconds long, otherwise 1.5 and 1.75 seconds. These are message targets. The recorded QPC dispatch determines the actual slot. Look for timing_ms on each clip. The final packet interval starts at dispatch and includes admission. Queue time runs from NVENC completion notification to the start of writing, including the handoff and any wait behind the preceding save. Stream copy includes launching FFmpeg and finalizing the MP4. Flush, validation and publication are timed separately. Dispatch-to-ready includes every stage.

Use the M1 tools and NVIDIA machine from [M1 acceptance](M1-ACCEPTANCE.md). Run these commands from the repository root. The synthetic counter window closes automatically. The first line of the Python run identifies the new folder.

~~~powershell
.\lab\build-counter.ps1
py -3.12 -B lab\replay.py --seconds 93 --marks 119 240 10799 10829 --batch 1048576
~~~

Pass the printed folder to the offline checker with `py -3.12 -B lab\audit_replay.py <folder>`. It decodes every synthetic ID against the presentation trace and compares SHA-256 digests of overlapping MP4 packets. The resulting audit.json is separate from the save path. For a five-second smoke test, run lab\replay.py with no arguments. To compare page layouts against a prior unmodified 60-second native probe, pass its folder to target\release\replay_test.exe.

## How the lab saves

- Each mark is the last included zero-based slot at 120 Hz. A snapshot closes on that encoder completion. The oldest visible group starts at the most recent IDR at or before the desired start. Earlier saves include only available history. Frames cannot cross a generation or missing slot.
- The native producer checks the expected SPS, PPS and IDR ordering and one-second cadence for this fixed NVENC configuration. Each complete access unit is copied once from locked compressed output into reusable 64 KiB pages. Groups begin on fresh pages. A mark seals the current page. Readers share immutable bytes across wrap and release references as each span leaves the pipe worker.
- The page pool grows to at most 480,000,000 bytes rounded down to whole pages, leaving 32 MB of the 512 MB budget outside the payload. Admission also protects 32 MB of free or recyclable payload. These conservative limits do not measure total working set. The test tool keeps separate diagnostic traces.
- Two outstanding native transfers are allowed. The supervisor feeds FFmpeg in 256 KiB or 1 MiB batches with video stream copy. Only marked ranges go through stdout. The original M1 --nvenc mode still writes native.h264.
- The writer flushes an adjacent temporary MP4, checks packet extents, H.264 dimensions, duration, keyframe, exact PTS/DTS grid and boundary decodes, then renames without replacement. A failed publish leaves a validated partial available for recovery. A failed mux or validation removes the untrusted partial. A rename alone gives no power-loss guarantee.
- Ready times in replay.json start when the supervisor reads the clip header. They exclude waiting behind another save and cannot establish end-to-end hotkey latency.

## Evidence and remaining scope

The 93-second thread-local F8 run in runs/M2-20261223-012512-433918 measured the following QPC intervals in milliseconds. The two messages were dispatched 250.40 ms apart. The older ready_ms field used a coarse timer in that run. Use timing_ms for this comparison.

| Slot | Final packet | Queue | Stream copy | Flush | Validation | Publish | Dispatch to ready |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 10801 | 9.99 | 0.56 | 96.11 | 3.40 | 303.41 | 0.51 | 413.97 |
| 10831 | 9.41 | 154.34 | 93.78 | 3.43 | 338.53 | 0.43 | 599.91 |

The offline audit decoded 7,202 and 7,232 distinct counter IDs with no timing errors. Every shared packet matched. At roughly 6.25 MB each these clips exercise the rolling timeline and concurrent saves but cannot establish throughput for a 300 MB gameplay clip.

The 93-second run in runs/M2-20261223-011415-299537 used 1 MiB batches and returned 11,160 encoded frames with no encoder starvation. The pool allocated 8,060,928 bytes. All four saves had zero timing errors and every frame in each clip decoded to a distinct presented counter ID. All 7,200 packets shared by the two long clips were byte-identical. No continuous H.264 file was written.

| Inclusive mark | First slot | Frames | Writer through publish |
| ---: | ---: | ---: | ---: |
| 119 | 0 | 120 | 328 ms |
| 240 | 0 | 241 | 328 ms |
| 10799 | 3600 | 7200 | 468 ms |
| 10829 | 3600 | 7230 | 422 ms |

The longer second save retains the preceding keyframe. An earlier 256 KiB trial also passed the grid checks. The page recycling implementation changed between runs, so these trials do not establish which batch size is faster.

The native test exercises 64,000 generated packets across four generations with held snapshots, cancellations, page splits, wrap, malformed starts, reserve rejection and exhausted capacity. The M1 7,200-frame fixture round-tripped all 6,203,128 bytes with both page layouts. The 64 KiB layout allocated 7,864,320 bytes and the 256 KiB layout allocated 15,728,640 bytes for this unusually compressible scene.

The next steps are sustained bitrate and allocation measurements, full writer backpressure and fault recovery. The lab fails a run on a gap, scheduled queue overflow or broken pipe. It has whole-operation watchdogs and does not yet resume at a new IDR after a fault. Production acceptance also needs real gameplay overhead measurements. Audio belongs to M3.
