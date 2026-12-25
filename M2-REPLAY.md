# M2 replay lab

## Desktop preview

The current executable is `target/release/Vesper.exe`. See [M3 audio and playback](M3-AUDIO.md) for the latest audio and Library controls. Open **Settings → Clip shortcut → Change** or use the shortcut button in **Capture** before starting capture. Press F1–F10 or combine Ctrl or Alt with a letter or digit. Shift can be added. Esc cancels, and Reset restores F8. Windows checks availability when assigning and again when starting capture. The preference lives in `%LOCALAPPDATA%/Vesper/clip-key.txt`. Stop capture before rebinding.

The preview header shows the chosen window title immediately. Select the title to switch windows while stopped. Back and Esc cancel the picker. Disable preview releases the Windows compositor thumbnail without stopping replay. The UI checks the original window handle, PID and process creation time before displaying its current title. With **Find games** off, no window is ever selected for you. Only the numeric identity is retained for tray restore.

Build the native tools with `.\lab\build-counter.ps1` and the UI with `cargo build --release --workspace`. Launch `target\release\Vesper.exe`. This development build needs the checkout at build time and runtime, the pinned FFmpeg tools and an NVENC GPU. Leave the native executables in target/release.

1. Open **Capture → Select game window**. The picker lists visible application windows, including non-games. Refresh after launching your game. Choose the intended window by process ID, executable and title.
2. Select **Start replay** to capture the whole selected window, including any visible in-window overlays. With **Record desktop** off, keep it visible and at a fixed size, and nothing outside that window is recorded. Home, Library and Studio use actual clips. Live still shows demo content.
3. After warm-up, press your **clip shortcut** (default **F8**) or click **Save replay**. The tray also offers save and stop. Closing to tray preserves the independent session. **Stop capture** ends it. Recording continues until stopped, the tray host exits or capture fails. The session has a defensive limit of 2,147,483,647 frames. A valid selected window remains available after stop. A short clip and a full one can be asked for right after each other: each press only shortens its own clip.
4. Use **Play latest clip** or **Open clip folder**. New recordings go directly into your Windows Videos folder under `Vesper` as `Vesper-<session>-<slot>.mp4`. Diagnostics stay in `runs/window-<session>`.

Frame rate (30, 60, 120, 144 or 240 fps), bitrate (25, 40 or 60 Mbps) and history (15, 30, 60 or 120 seconds) apply before starting. The two-minute option requires 25 Mbps to fit the compressed video pool. The default is 120 fps, 40 Mbps and 60 seconds. See [M4 composition and recording](M4-COMPOSITION.md) for saved clip framing, recording to disk and recovery of interrupted saves. Output starts on a keyframe, so available history can include up to one extra second. The preview preference and valid recording settings are saved in `%LOCALAPPDATA%/Vesper/recording.json`. The Storage control changes the Library folder.

## Automatic capture

Both switches are at the bottom of **Capture → game picker**, are on for a new installation and are saved in `%LOCALAPPDATA%/Vesper/capture-automation.json`. Change them before starting.

**Record desktop** lets you start replay with no game open. The session records the monitor, with the pointer. When a game comes into focus it records the game instead, and it returns to the desktop when you switch away, minimise the game or close it. A second game takes over the same way. One session covers all of it, so the replay history and any recording to disk continue across every switch. You start it once, and it runs until you stop it or quit Vesper.

Anything visible on that monitor ends up in the replay, including messages and notifications. Other monitors are never recorded. With no game open it is the main monitor, later the one the last game was on. Focus must hold for 150 ms, and the old picture stays until the new source delivers its first frame. A resized game no longer clears the buffer in this mode. The desktop ignores clip framing and is shown whole. With the switch off, a session needs a window and ends with it.

The **Game** sound follows too. It holds the game's sound while one is open, also while you are alt-tabbed. With no game open it holds the sound of the PC, without Discord and media players, which have [their own switches](M3-AUDIO.md). A live stream never gets the desktop picture or the PC sound.

**Find games** looks for a running game every two seconds while capture is stopped and Vesper is open. It selects the game but never starts recording. During a session with **Record desktop**, a small helper (`Vesper.exe --watch-games`, 3 MB) checks the window in front with the same rules, also while Vesper is closed to the tray. It checks the program path against common store folders and the list Windows keeps under `HKCU\System\GameConfigStore`, then the window class of common engines. Store clients, browsers and similar tools are excluded. Picking a window by hand overrides it until that window closes, and Vesper remembers the program in `games.json`. It does not hook, inject into or read the memory of any process.

`lab/source_switch.h` holds the switching. Run `py -3.12 -B lab\focus_check.py` on an idle desktop to alt-tab, resize and minimise the synthetic counter in one session. It checks each frame of the saved clip, then deletes the clip because it shows the desktop. On 24 December 2026 it recorded seven switches with no reconnection, and the slowest took 25 ms to open. `cargo test -p vesper-ui detected_game_switches -- --ignored --nocapture` covers detection and the live preview. `lab/follow_check.py` starts with no game, opens two copies of the counter from a store folder, alt-tabs and closes them. On 25 December 2026 one 26.6 s clip held all eight switches with no reconnection, the slowest source took 86 ms to open, and PC sound was heard on the desktop only. None of these covers a real game, exclusive fullscreen, HDR or a second graphics card.

## Local Library

Open **Home** or **Library** and select a thumbnail to watch in place. The player uses the Windows Media Foundation Media Engine and draws each frame inside the app, so controls can sit on top of the picture. Drag quickly along the timeline to follow the pointer. Drag slowly to move one frame at a time, about every seven points of travel. The label above the timeline shows the time and frame number. Arrow keys skip five seconds, comma and full stop step one frame, square brackets change the speed, Space plays or pauses, and Esc returns. Speeds are 0.25×, 0.5×, 1×, 1.25×, 1.5× and 2×.

**Library → Choose folder** changes both the top-level MP4 list and future capture destination. Stop capture first. Vesper checks write access before saving the preference. It does not move existing files or scan nested folders. To see a different collection, select its folder. Windows supplies thumbnails on demand. Search by display title, date or filename. Stars are stored separately from media using filename, size and modification time. Moving a file without changing these keeps its star. Renaming or modifying it can lose that association. Preferences are local JSON files under `%LOCALAPPDATA%/Vesper`.

Hidden pages release what they loaded. Thumbnails unload when you leave Home and Library, and an open clip closes when you leave Library. Minimising also closes the clip's decoder, then restores it paused at the same frame. Background images unload once nothing shows them. Small compressed thumbnails, one Direct3D device and Media Foundation stay loaded after first use, because creating them again each time makes the graphics driver hold more memory.

Run `py -3.12 -B lab\switch_check.py` after a release build to switch tabs 400 times with a clip opened in Library and Studio in each round and five minimise and restore cycles. It uses the newest clip in `Videos\Vesper`, silently and read-only, and fails if private memory on Live, which shows no clips, grows by more than 12 MiB between the middle and last third of the run. On 24 December 2026 the medians were 274.2 and 281.4 MiB, with zero draws while minimised. Both that run and a later one that seemed to level off near 350 MiB used a test edit that shrank on every visit. With a whole edit it failed until Studio and Library kept their decoder between clips (see M5-STUDIO.md). Since then it passes: medians 308.9 and 314.8 MiB at 400 switches, 314.3 and 322.7 at 800. These are runs on one PC and do not cover replay or recording running at the same time.

**Earlier captures** reads the previous `runs/window-*/replay-*.mp4` files in place. If the default library starts empty, Vesper shows these automatically. Earlier files under 1 MB appear last to keep small counter fixtures out of the way. Keep these files when cleaning the project's ignored runs directory.

For the integration checks set `VESPER_PLAYER_TEST` to an absolute path to a 10+ second video-only MP4 and run `cargo test -p vesper-ui -- --ignored --test-threads=1 --nocapture` on the Windows desktop. The player test opens, pauses, seeks across keyframes, resumes, measures each playback speed and checks single frame steps. The recorder test uses an isolated Unicode folder under runs and exercises the handoff to the Library and Explorer.

The selected path checks HWND, PID and process creation time. Titles and picker contents stay out of saved traces. The synthetic benchmark still requires the sibling counter. Never use the picker for a private window. The 1080p profile scales to 16:9, so use a 16:9 game window. The initial M2 captures were video only. Desktop replay catches up in order for delays up to 2 seconds and retries a busy encoder queue. A missing frame can repeat the most recent image for up to ten seconds. Longer timeouts, a resize or a minimised source trigger Reconnecting. Vesper checks the same window, PID and process creation time before resuming. Stop cancels the wait. Saved clips remain intact, but the unsaved buffer starts fresh after reconnection. The latest reason and attempt count are in recovery.json. The final replay.json describes the last continuous segment.

Run `cargo test -p vesper-ui interruption_roundtrip -- --ignored --nocapture` with the rebuilt counter and Ctrl+Shift+F9 available to test a presentation outage followed by minimisation and restoration. The test saves a separate game-only clip in each of the three segments.

Run `cargo test -p vesper-ui selected_counter_roundtrip -- --ignored --nocapture` on the development desktop to exercise the selector with the synthetic window. This temporarily registers Ctrl+Shift+F9 and verifies that Windows releases it at stop. Run `cargo test -p vesper-ui editor_cancels -- --ignored` on a Windows desktop with Ctrl+Shift+F7 available to test rebinding and preferences in a temporary file. The test checks stale identity rejection, drives the actual egui controls, serializes and restores the tray session, saves and stops. Run window-1797989728018773600 saved 196 frames with zero grid errors and a 305.68 ms dispatch-to-ready interval. The following Siege tests also exercised global F8 with the game in focus.

## Siege shooting range

On 23 December 2026 the on-device test used the 2560×1440 Rainbow Six window in the stationary aiming lane. The earlier bounded UI executable was `target\release\Vesper-M2-controls.exe`. The older Vesper-M2.exe can still be running separately. The Capture controls popup, separate player window and correct Explorer session folder were all observed. F8 was sent through Computer Use with the game in focus. Only video from the selected window went to the recorder.

For the earlier bounded traces only, use `py -3.12 -B lab\window_report.py runs\window-<session> --start 60 --seconds 60` to audit the second minute. Each run produces 7,200 output slots in this interval. The report separates distinct WGC input timestamps from intentional repeats. It checks input eligibility, packet order, encoder completion and the newest eligible frame at each saved endpoint. These counts cannot measure game FPS or prove visual uniqueness.

The initial session 1797994397295037300 received about 29 WGC frames/s while the game was in the background. Use the foreground portion only for the comparison. The first two full saves took 1.996 and 1.840 seconds. PresentMon denied unprivileged trace access. There is no matched game overhead measurement.

The 1 ms experiment 1797994649463096800 did not improve delivery. The selected mode therefore retains the 2 ms interval. It now has one additional GPU input so two pending frames can survive a short burst. The older candidate is used only when less than 8 ms old at selection and never at a save mark. A first attempt in 1797994841308204000 allowed two future arrivals to evict the only eligible frame. The offline checker rejected slot 772. The native regression test reproduces this arrival order.

The following measurements use the second minute of each stationary session with Siege in the foreground. They are single observations. Background load was not controlled. The 1 ms trial also included an offline decode during part of this interval.

| Session | WGC setting | Arrivals/s | Fresh inputs/s | Repeats / 7,200 | Fresh age p99 | All frames age p99 | Deadline to encoded p99 |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1797994397295037300 | Original 2 ms | 137.67 | 113.53 | 388 | 8.66 ms | 13.89 ms | 16.94 ms |
| 1797994649463096800 | Original 1 ms | 136.62 | 111.85 | 489 | 8.71 ms | 13.40 ms | 18.13 ms |
| 1797995073178496100 | Buffered 2 ms | 137.57 | 116.80 | 192 | 11.40 ms | 13.45 ms | 17.88 ms |

The buffered variant reduced repeats by 50.5% in this comparison. It costs an extra BGRA input texture and increases the age of fresh inputs that would otherwise have been discarded and followed by a repeat. The 8 ms threshold controls when to retain a newer frame for later use. It cannot bound the age of that frame when no newer input arrives. The fresh age target of 8.33 ms at p99 remains open. Check a moving route before generalizing this result.

The final session completed all 14,400 output slots with zero NVENC starvation. The compressed page pool allocated 308,019,200 bytes. F8 published replay-9068.mp4 in 1.817 s, including 0.995 s validation. The 302,584,532-byte file lasted 60.575 s including IDR alignment. FFmpeg decoded all 7,269 frames with strict error handling. The grid and newest eligible endpoint checks passed. This proves the local video path only. See the continuous run below for subsequent results.

## F8 saves

After building, run `py -3.12 -B lab\replay.py --seconds 30 --f8` to register global F8 temporarily for this synthetic session. Press F8 after warm-up. The console reports admission and then file readiness separately. No press means no clip. A conflicting hotkey owner causes a clear startup error. Registration ends when the capture loop exits. The receipt ring keeps the latest 128 requests.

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
- The page pool grows to at most 504,000,000 bytes rounded down to whole pages, leaving 8 MB of the 512 MB budget for metadata and staging. Admission protects a 32 MB producer reserve within the pool. These conservative limits do not measure total working set. The test tool keeps separate diagnostic traces.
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

## Continuous desktop validation

The initial continuous run used `target/release/Vesper-M2-continuous.exe`. Continuous mode omits per-frame CSV traces. It keeps the latest 128 save summaries plus totals in replay.json on clean stop. The status file is replaced atomically and retried if the filesystem is unavailable. A failed clip is drained before the next header is read. The supervisor checks free space and times out stalled mux jobs.

In window-1797995958311057200, the selected Siege window ran for 26,773 slots (223.1 s). Two F8 requests through Computer Use and a button save produced three validated video clips. The recorder stopped from the UI. The session included background time and 1,690 repeated frames. No deadline recovery was needed.

| Slot | Frames | Dispatch to ready |
| ---: | ---: | ---: |
| 8293 | 7,214 | 1.839 s |
| 15833 | 7,314 | 2.462 s |
| 26307 | 7,228 | 1.452 s |

The foreground clip at slot 15833 was 304,798,792 bytes. A strict FFmpeg decode of the entire 60.95 s file passed. All three packet grids passed. The native process alone held a working set of 390,459,392 bytes and 498 handles at each of 15 samples from 137 to 207 seconds. Its compressed pool allocated 307,953,664 bytes. The longer run preceded the reusable group index change. The final native build passed the synthetic desktop round trip in window-1797996641044519400.

## M2 regression and pressure tests

Run from the checkout after the native build. Replace the fixture path with a 60-second M1 native counter run containing native.h264 and encode.csv. The stress test creates temporary synthetic MP4 files. The isolated Loom crate needs its locked dependencies cached for offline use.

~~~powershell
$fixture = 'runs/P03-20261223-010230-267974'
.\target\release\replay_test.exe $fixture
.\target\release\arena_bench.exe
py -3.12 -B lab/pipe_stress.py $fixture
cargo test --manifest-path lab/queue-model/Cargo.toml --target-dir target/queue-model --locked --offline
~~~

- P24–P27 and P32. All six combinations of 30, 40 and 60 Mbps with 64 and 256 KiB pages retained the required minute and shared overlapping pages. At 40 Mbps, 64 KiB used 2,776,320 slack bytes and had 66.4 µs p99 insert time. The larger pages used 14,572,800 slack bytes and took 172.3 µs at p99. Peak sampled pinned storage was 471,597,056 bytes. Each case measured zero general C++ allocations across 1,200 warm inserts. This excludes the rest of the GPU pipeline, snapshot creation and variable real-game bursts. The native test checks mark boundaries around IDRs and the union of pinned pages against a byte model.
- P28, P29 and P31. The accelerated 40 Mbps fixture withholds pipe reads through slot 11159. Two requests a quarter second apart were accepted and the third was declined as busy. Live pages grew from 302,776,320 bytes in the control to 317,980,672 with both saves held, falling to 302,841,856 after release. Producer p99 was 86.2 µs for the control, 84.6 µs for 256 KiB batches and 89.2 µs for 1 MiB. Maximum times were 101.9, 123.3 and 137.5 µs respectively. Writer times were 1275/1253 and 1380/1342 ms respectively. These are single runs with an artificial clock. They exclude queue delay and do not measure game hitches. After a simulated 250 ms stall and disk-full failure partway through the first clip, only the second clip was reported ready. No user disk was filled.
- P33. A fake driver exercises the same completion guard as NVENC across 64 generations with reordered, late and duplicate notifications. Two Loom tests model publication, wrap, failure and shutdown with a three-preemption bound. These checks cannot exhaust all Windows or driver schedules.

## Remaining validation

A broken transport, loss of the original source or exhausted history still ends recording and requires manual restart. A completely full volume can prevent status updates and final report publication until space returns. The two-transfer limit applies to native leases. A previously transferred clip may still be under validation. Audio and synchronized game-cost trials belong to M3. PresentMon trace access was unavailable without elevation. The optional overlapped writer, alternative queue and compiler comparisons remain open.

## When something goes wrong

- **Capture ends for a reason Vesper does not know**, such as a driver reset: it starts again up to three times if it had been working. After that a sound and a note on screen say that capture has stopped, if those are switched on. Before, it stopped without a word. `lab/failure_check.py` tests this with a stand-in for the capture program.
- **A file is held by another program** when a clip gets its final name: Vesper keeps trying for six seconds.
- **The clip folder is gone**, for example on an unplugged drive: clips go to `Videos\Vesper`, and a note says so.
- **One part of a recording cannot be saved**: the recording goes on, and a note says that a part is missing. It ends after three in a row, or when the disk is full.
- **A program that fills a sound track is not open yet**: every part of a recording still gets that track, silent, so the parts can be joined.
- **No game is open**: capture stays on the desktop with one source. Until 25 December 2026 it opened a new one about six times a second (62 times in 10 seconds), and each took up to 104 ms.
- **The microphone records pure silence** for a clip of ten seconds or more, for example because it is switched off at the cable: a note says so, once per session. A quiet room is far louder than that.

## HDR screens

On a screen in HDR mode, capture takes the linear HDR frames and turns them into ordinary colours itself (`lab/tone.h`). Without that, Windows does it, which is right for ordinary windows but turns real HDR content white: in the test, grey at half of white and a bright orange both came out as white.

While nothing is brighter than white, nothing changes. When something is, light above 85% of white is pressed into the rest by its strongest colour, so it keeps its hue. How bright the picture gets is measured every 24 frames, followed quickly upwards and slowly down. Clips stay SDR.

`lab/tone_test.cpp` checks the maths with made up frames. `lab/hdr_check.py --hdr` switches the main screen to HDR for about half a minute, captures known colours and switches it back. On 25 December 2026 ordinary colours came back within 2 levels of 255, as on an SDR screen. This was the desktop of one screen. HDR games and capturing a single window on an HDR screen are not tested, and the extra cost is not measured.
