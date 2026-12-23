# M2 replay lab

## Desktop preview

Build the native tools with `.\lab\build-counter.ps1` and the UI with `cargo build --release --workspace --target-dir target/m2-verify`. Launch `target\m2-verify\release\Vesper.exe`. This development build needs the checkout at build time and runtime, the local Python 3.12 installation under LocalAppData, the pinned FFmpeg tools and an NVENC GPU. Leave the native executables in target/release.

1. Open **Capture → Game window replay**. The picker lists visible application windows, including non-games. Refresh after launching your game. Choose the intended window by process ID, executable and title.
2. Select **Start window replay** to capture the whole selected window, including any visible in-window overlays. Keep it visible and at a fixed size. There is no automatic switch to a replacement window or desktop. Other tabs and the Library still show demo content.
3. After warm-up, press **F8** or click **Save replay**. The tray also offers save and stop. Closing to tray preserves the independent session. **Stop capture** ends it. A session lasts at most two minutes. Use Refresh and select again for another session.
4. Use **Play latest clip** or **Open clip folder**. Published files remain in `runs/window-<session>/replay-<slot>.mp4` after exit. These are local project files in an ignored directory. Move clips you want to keep before cleaning runs.

The selected path checks HWND, PID and process creation time. Titles and picker contents stay out of saved traces. The synthetic benchmark still requires the sibling counter. Never use the picker for a private window. The fixed 1080p120 profile scales to 16:9, so use a 16:9 game window. There is no audio yet. Low frame rates can repeat the last GPU input for up to half a second. A resize, source loss, missed deadline, encoder starvation or exhausted history can end the trial. There is no automatic rearm.

Run `cargo test -p vesper-ui selected_counter_roundtrip -- --ignored --nocapture` on the development desktop to exercise the selector with the synthetic window. This temporarily registers F8. The test checks stale identity rejection, drives the actual egui controls, serializes and restores the tray session, saves and stops. Run window-1797989728018773600 saved 196 frames with zero grid errors and a 305.68 ms dispatch-to-ready interval. Physical F8, live gameplay, sustained low-rate sources and independent tray operation still need manual validation.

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
