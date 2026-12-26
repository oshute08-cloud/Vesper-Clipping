# Vesper 1.0: audit and release list

Started on 26 December 2026 on branch `release/1.0`, from 0.9.3 and the Smart Titles work. Reference PC: Ryzen 7 5800X3D, RTX 4070 SUPER, 32 GB, Windows 11 build 26300.

**Priority:** P0 blocks the release and cannot be deferred. P1 should be fixed. P2 is polish.
**Status:** open, fixed (with the check that shows it), deferred (with the reason), or manual (needs a real game, card, screen or person: see [Manual tests](#manual-tests)).

## Baselines

`python lab/baseline.py <name> [compare with]` measures all of this in two minutes, with made-up clips and a test window at 240 fps. The user's own Vesper kept a replay running meanwhile, so whole-card numbers are a little high. Each row counts only the measured processes.

| Measure | 0.9.3 | Now |
| --- | ---: | ---: |
| Start to first picture | 0.34 s | 0.34 s |
| Open window, memory | 161 MB | 160 MB |
| Open window while a replay runs, CPU | 6% of one core | 0–0.2%, 2.5% on Capture while sound moves the meters |
| Start replay until it can save | 1.31–1.47 s | 1.31 s |
| Recording 1080p120 at 40 Mbps, CPU | 3–11% of one core, which is up to 0.7% of the whole CPU | same |
| Recording, private memory (60 s of history) | 245 MB | 243 MB |
| Recording, 3D load / encoder load | 4–14% / up to 52% | same |
| Repeated, recovered or starved frames in 3,814 | 0 | 0 |
| Save a clip | 0.30 s | 0.31 s |
| Add a Vesper clip to a timeline | 1.66 s (30 s) | 0.07–0.17 s (60 s) |
| Add a clip from another recorder | 12.3 s (30 s) | 0.46 s, then 20 s in the background (60 s) |
| Exact cut of 10 s | 1.39 s | 1.45 s |
| Share 10 s with motion blur | 4.5 s | 4.6 s |
| Share 10 s in 4K with RTX upscaling | 13.5 s | 13.1 s |

## What there is

### Pages

| Page | What it does | Status | Known problems |
| --- | --- | --- | --- |
| Home | Latest clip in full resolution, instant replay, recent clips | works | — |
| Library | Grid, search, games, stars, titles, moments, player, volume, input overlay, drag out, highlight reel, join parts, recover saves | works | [L1](#open-items) |
| Capture | Game picker, preview, profile, replay, recording, sound tracks, mixer, framing, image layer | works | [S1–S6](#open-items) |
| Studio | Timeline, cuts, fades, speed, zoom, blend, songs, words, pictures, cutouts, webcam, colour, blur, upscaling, HDR, AV1, GIF, copy for TikTok, export queue | works | [T1–T4](#open-items), [H1–H4](#open-items), [V4](#open-items) |
| Live | Scene, camera, stream to Twitch, YouTube, Kick or a server, panic button, rehearsal | works against a local receiver | manual |
| Settings | Eight sections, below | works | [A1](#open-items) |
| Customise | Move, resize, tint and hide the sections of each page | works | — |
| Tour | Full, brief or skip, once and from Settings | works | — |
| Setup | Install, update, options, uninstall in the app's own look | works | [R1](#open-items) |

### Settings

| Section | Settings |
| --- | --- |
| General | Start with Windows, start replay by itself, Smart Titles, clip sounds, notes on screen, clips without overlap, keep what came before a recording, short clip length, tour |
| Recording | Frame rate, bitrate, replay length, encoder effort, picture quality, favour dark areas, pointer, priority, find games, record the desktop too and which screen |
| Extras | Input overlay, webcam, real light for HDR |
| Sound | Four tracks, clean up my voice, sound quality, microphone and levels |
| Shortcuts | Save clip, short clip, start or stop recording, bookmark, mute, screenshot, controller |
| Storage | Folder, limit, space per game |
| Appearance | Twelve backgrounds or a picture, brightness, glass, size |
| This PC | Updates, check, report, back up, restore, what Vesper uses now |

### Shortcuts

| Where | Keys |
| --- | --- |
| In every game | F8 save clip. Not set at first: short clip, record, bookmark, mute, screenshot. Off at first: controller |
| In the window | Ctrl+1–5 pages, Esc back, F11 fullscreen, Tab and Space |
| Player | Space, arrows 5 s, comma and full stop one frame, [ ] speed, F fullscreen, M mute, up and down volume |
| Studio | S split, Delete, I and O start and end, M marker, R replay, Ctrl+D again, Ctrl+Z and Ctrl+Y |

### Processes in the background

| Process | When | Cost |
| --- | --- | --- |
| `Vesper.exe` (tray) | Always while Vesper runs | 24 MB |
| `Vesper.exe --demo-view` | While the window is open or minimised | 161 MB, no drawing at rest |
| `Vesper.exe --work session` | While replay or recording runs | 44 MB |
| `wgc.exe` | Same | capture and encoder |
| `audio.exe` | Same, one for each source | 5 MB each |
| `Vesper.exe --watch-games` | Same, with **Record the desktop too** | 3 MB |
| `light.exe` | Same, with **Real light for HDR** in an HDR game | |
| `stream.exe` | While live | |
| `Vesper.exe --work …`, `ffmpeg.exe`, `enhance.exe`, `read_text.exe` | One job at a time: export, join, reel, titles, check | below normal priority |

## Open items

| ID | Priority | What | Status |
| --- | --- | --- | --- |
| T1 | P0 | Adding a clip joins everything into a new video of about 1 GB each time | fixed: a timeline is a list of the originals. `lab/test_timeline.py` checks every picture and click of an export, `lab/timeline_check.py` playback in Studio's own code |
| T2 | P0 | Projects from before the new timeline must still open | fixed: the edit format did not change. All 5 saved edits on the reference PC fit their clips, 3 of them made by joining |
| T3 | P1 | Clips from other recorders block the timeline while they are converted | fixed: they show after half a second with their first picture and are converted once in the background. HDR keeps its colours |
| T4 | P1 | A clip that was moved or deleted cannot be linked again | fixed: Studio names it and offers **Find it** and **Look in a folder**. Another video is not accepted |
| T5 | P1 | Old `Studio-…` videos stay in the Library after they were replaced | fixed: no new ones are made. Earlier ones are ordinary clips, because edits may still use them |
| S1 | P0 | Trace the switch between desktop and game both ways, and log how long it takes | fixed: every change is logged with its time (`switches.txt` in the session folder, smallest, middle and largest in its report). About 180 ms each way, 150 ms of which wait for a real change of focus. 16 ms when the game ends |
| S2 | P0 | No black, frozen, stretched or wrong frames when a game starts, exits, is minimised or changes its size | fixed: the old view stays until the new one has a picture that is not empty. `lab/source_check.py` changes 32 times in 22 s, crashes, minimises and resizes a test game: no black, late or missing pictures |
| S3 | P0 | Launchers and overlays must not count as games, and quick changes must not flap | fixed: 45 more clients, overlays and tools are known, and focus that is gone within 150 ms changes nothing. A new game is seen after 0.1 s instead of 0.4 s |
| S4 | P1 | Refresh rate, HDR and monitor changes during a session | fixed in code, manual M4–M6: a change of size, HDR or a lost monitor opens the source again while the last picture stays. Only sizes could be tested here |
| S5 | P1 | Fall back to the desktop when a game cannot be captured | fixed: a game that gives no picture for 1.5 s, or refuses three times, is replaced by the desktop, and tried again after 10 s. Tested with a window that Windows hides from capture |
| S6 | P1 | The active source must be visible | fixed: the top of the window names it on every page, and Capture says when a game gives no picture |
| H1 | P0 | SDR to HDR must work well without NVIDIA: maths, banding, hue, blacks, flicker, HUD text | fixed: text and maps that stand still over the game no longer glow (894 to 253 nits in the test, lamps stay at 901), surroundings are judged smoothly, skies are evened out, and it is a third faster. `lab/test_tall.py` checks light, hue, black, grey, steps, flicker and letters. The file is HLG in BT.2020 with ten bits, which needs no metadata and also plays on SDR screens; PQ is only read |
| H2 | P1 | Peak brightness, strength and a comparison with the original | fixed: strength, peak of 400, 600 or 1000 nits, RTX or Vesper, and **Compare** with a line that follows the pointer |
| H3 | P1 | The preview must match the export | fixed: **Compare** shows two real exports of the moment under the playhead |
| H4 | P1 | HDR input must never be converted again, and cards without 10-bit encoding need a clear fallback | fixed: the light of an HDR clip is kept when it is added and restored in an HDR export (40, 203, 500 and 850 nits come back within 8%). Cards without a ten bit HEVC encoder are told so and keep SDR |
| A1 | P1 | Hardware detection with suggested settings, once after setup and on request | fixed: looks at processor, card, memory, screen, encoders and free space in 1.1 s, once after the tour or this update, and with **Re-detect hardware** in Settings, This PC. Every suggestion says why, single ones can be left out, and nothing changes before **Apply** (`lab/setup_check.py`). Nine kinds of PC are tested, also one without an encoder |
| L1 | P2 | Smart Titles knows two games. Aces, clutches and overtime goals were never seen | deferred: needs clips with an ace, a clutch and an overtime goal, and of more games, to check titles against. Nothing is titled wrongly meanwhile, 47 of 47 were right |
| K1 | P1 | Shortcuts refuse keys without saying why, and do not take Insert, Pause, F13–F24 or punctuation with Ctrl or Alt | fixed: F13–F24, Insert, Pause and Scroll Lock alone, every sign and Page Up, End, Home and Delete with Ctrl or Alt. A key that cannot be used says why |
| C1 | P1 | Accuracy of the colour tools was never measured | fixed (measured): the table for grading is off by 0.02 on average and 1.3 at most in CIEDE2000, 16 colours come through recording and export within 0.5, and the preview differs from the export by 0.02 (`lab/colour_check.py`) |
| C2 | P1 | Motion blur was compared with other methods only once, on few clips | fixed: compared on five real clips against real blur (`lab/blur_check.py`). Vesper 36.6 dB, average of light 35.6, average of pictures 35.4, FFmpeg minterpolate 35 to 41 at 0.4 pictures a second. Found and removed on the way: speckles beside bright letters over a moving background |
| U1 | P1 | Look at every screen at 100, 125 and 150%, in narrow and wide windows | fixed: all 49 screens rendered in five windows (1000×860, 1280×720, 1600×900, 1920×1080 at 125%, 2560×1300 at 150%). Fixed there: the page menu of Colour was covered, a slider had no room, and Home showed an empty field without a game |
| F1 | P0 | Full disk, encoder failure, device changes and a crash must not lose the replay or a recording | fixed: a refused clip was only reported with the next one, now at once. `lab/trouble_check.py`: a full disk keeps the replay, and a crash costs only the part that was being written, ten seconds at most. `lab/failure_check.py`: capture that fails is started again three times, then says so. A lost sound device comes back by itself, manual M12 |
| F2 | P0 | Install, update, settings from older versions and uninstall | fixed: `lab/install_check.py` installs, updates 0.9.3 to 1.0.0, reads and backs up the settings of a real profile without changing any, and uninstalls. Settings and foreign files stay |
| P1 | P1 | Profile capture to export and fix the largest costs | fixed: the open window drew in bursts of about 16 pictures at every timer, on every page, for as long as a replay ran. It now draws only when something changed (`lab/window_cost.py`). Sound levels are no longer written to disk when nobody looks. The recorder itself needs 0.2 ms for each captured picture |
| V1 | P1 | Text in the fullscreen player was blurry with an interface size other than 100% | fixed: it was drawn for the size of the page and then enlarged. Now it is drawn for its own size. Seen in renders at 70% and 100%, manual M16 |
| V2 | P1 | An upright window left most of its height empty | fixed: every page has an arrangement of its own there. All 49 screens rendered at 1080×1920, and unit tests check that nothing overlaps or leaves the page |
| V3 | P1 | An upright window or screen was stretched to 16:9 in recordings | fixed: recorded at 1080×1920, lines of one pixel stay whole (`lab/upright_check.py`). `lab/test_upright.py` edits, crops, joins, converts and exports them, `lab/turn_check.py` changes between both shapes during a session. Manual M18 |
| V4 | P1 | HDR exports came out dull when another program used RTX Video HDR | fixed: the driver serves one program and says nothing to the others. Exports look for it before and during the work, wait 12 s, then use Vesper's own way for the whole video (`lab/test_tall.py`). One alone looks as before |
| V5 | P1 | The question before quitting from the tray could end up behind other windows | fixed: it is part of the tray's menu, and only there when something would be lost. Unit test of the menu, manual M17 |
| V6 | P2 | A copy for TikTok that keeps 60 or 120 fps | done: `lab/test_export.py` checks that all pictures and the sound are the same. Whether TikTok keeps the frames is manual M15 |
| V7 | P2 | A worker that was being started while Vesper closed stayed behind for good and kept `Vesper.exe` in use | fixed: closing waits for it. Seen once in a render run, so there is no check that makes it happen |
| R1 | P2 | The program is not signed, so Windows may warn | deferred: needs a certificate that only the owner can buy |
| R2 | P2 | Vesper's own code has no licence | deferred: the owner's decision |

## Manual tests

Nothing here is claimed to work until someone has done it.

| ID | Needs | Steps | Expected |
| --- | --- | --- | --- |
| M1 | Ears | Studio, add three clips of your own with **+ Clip**, play across both joins | No gap, click or drift. Lips and shots stay with their sound |
| M2 | A real game | Start replay on the desktop, open the game from its launcher, play a minute, Alt+Tab five times, close the game, save a clip of each part | The top of the window follows within a quarter of a second. Launcher and splash screen are recorded as desktop. No black or frozen part |
| M3 | A game in exclusive fullscreen | The same, with fullscreen instead of borderless | As M2. While the game is minimised the desktop is recorded |
| M4 | A screen that can change its rate | While replay runs in a game, change the refresh rate in Windows, then the resolution in the game | Replay goes on, the clip plays through both changes |
| M5 | An HDR screen | While replay runs, press Win+Alt+B twice, in a game and on the desktop | Colours in the clip stay right before, between and after |
| M6 | Two screens | Move the game to the other screen, then unplug or switch off a screen while the desktop is recorded | Replay goes on with the screen that is left |
| M7 | An AMD card (RX 6000 or newer) | Studio, Format, HDR, **Compare**, then export 10 seconds at 1080p and 4K. Play the file in Windows and on a phone with HDR | Both exports finish, lamps and flashes are brighter than white, text and maps are not, no bands in the sky |
| M8 | A screen or phone in HDR | Play the same export next to the SDR one | White and faces look alike in both. Only lights are brighter |
| M9 | A PC with AMD or Intel graphics, or a laptop | Install, finish the tour, read the card with the suggestions, press **Apply**, record a minute of a game | The parts are named right, the game stays smooth, the clip plays |
| M10 | Your own PC | Open Vesper 1.0 for the first time | The window looks as before. The screens were off while this was made, so only its own pictures were looked at |
| M11 | A game | Set `Ctrl+]` as the clip shortcut in Settings, Shortcuts, and save a clip in a game | The clip is saved. `]` alone is refused with the reason |
| M12 | A headset or USB microphone | While replay runs, unplug it, wait five seconds, plug it in again, save a clip | The clip plays. The voice is missing only while it was unplugged |
| M13 | A published 1.0.0 | In 0.9.3 choose Settings, This PC, Check for updates | It finds 1.0.0, updates itself, and everything is as before |
| M14 | A receiver of your own, or a private broadcast | Go live for a minute with camera and sound | Picture and sound arrive together, the panic button hides both |
| M15 | A TikTok account | Studio, Format, 120 fps, **TikTok copy that keeps 120 fps**, Export, **Open folder**. In a PC browser, upload that file with TikTok Studio, visible only to you. Wait half an hour, then watch it on a phone | It plays at normal speed, in step with its sound, and as smooth as the clip. If it is slow or silent, post the normal video instead |
| M16 | The portrait screen | Maximise Vesper there, open every page, play a clip in fullscreen with interface size 70% | Pages use the whole height, text is sharp, nothing overlaps |
| M17 | A running recording | Right-click the tray icon, point at **Quit Vesper** | The warning opens beside it. **Keep Vesper running** and a click elsewhere change nothing, **Stop and quit** saves the recording and ends Vesper |
| M18 | The portrait screen | Settings, Recording, **Record the desktop too**, choose the portrait screen. Start replay with no game open, save a clip after ten seconds, open it in Studio and export it as **Vertical** | The clip is 1080 × 1920 and as sharp as the screen. The replay goes on when a game comes to the front, with one short restart |
| M19 | A game on a 1440p or 4K screen | Settings, Recording, **Resolution**, 1440p. Play for ten minutes, save a clip, open its details in Windows | The clip is 2560 × 1440 and sharper than before, the game runs as it did in 1080p |
| M20 | A TikTok account | Export the same ten seconds twice with the presets **TikTok, 120 fps** and **TikTok, Reels, Shorts**. Post both in a PC browser, visible only to you, and compare them on a phone after an hour | It is known which one keeps more detail once TikTok has made its own version |
| M21 | An AMD card | Update to 1.2.1. Settings, This PC, **Check** shows who records. Start replay in a game, play for a minute, save a clip, stop capture. Then try **Picture quality** Higher and 1440p, and make the report | Recording says AMD's own encoder with a version. The clip plays, colours are right, the game stays smooth, and stopping shows no error |

## Progress

- **26 December.** Audit written, baselines recorded (`runs/baseline-start.json`).
- **26 December.** Instant timeline built (`ui/src/strip.rs`, `joined.h`, `studio/line.rs`, `work/line.rs`). Memory with five real clips is that of one (about 116 MB in the check). Found and fixed on the way: exporting the same piece twice failed, the storage limit could recycle a clip that a timeline uses, and Library never found the waveforms that Studio had kept.
- **26 December.** Profiled recording, the window and exports. The window was the largest cost by far, and is now at rest. The numbers for recording vary with the card's clock speed from run to run, so ranges are given.
- **26 December.** Switching between desktop and game: timed, tested in quick succession, with a fallback and the source on every page.
- **26 December.** SDR to HDR reworked on real frames of two games and a scene with known light. 68 pictures a second in 1080p here, 51 before.
- **26 December.** Hardware setup built. While the screens are off, Windows shows nothing of a new OpenGL window, in 0.9.3 as well, so the look of pages was checked in the pictures that Vesper makes of itself.
- **26 December.** Failures and setup checked. Rehearsed an AMD card with a stand-in for its encoder: all exports work, and one without ten bits says that it cannot make HDR.
- **26 December.** Upright windows got their own arrangement on every page, and text in the fullscreen player is sharp at every interface size (it was drawn for the page's size and then enlarged). Upright windows and screens are recorded in their own shape instead of stretched, still inside a 1920 × 1080 picture. A copy for TikTok keeps 120 fps. The tray asks before quitting inside its menu.
- **26 December.** Upright windows and screens are recorded at 1080 × 1920, which the player, Studio, timelines, reels and exports understand. The desktop can be that of a chosen screen. The picture of a session turns when a game of the other shape has been in front for three seconds, or the desktop for as long as the replay is, and never during a recording to disk.
- **26 December.** Found by running tests side by side: NVIDIA lifts HDR for one program at a time and silently gives every other one a dull picture. Exports now notice, wait, and fall back to Vesper's own way.
- **26 December.** `lab/turn_check.py` passed on the final build: an upright game has its picture after 5 s, a look at the desktop keeps the replay, the desktop is wide again after 17 s, and a recording to disk goes on. `source_check.py` and `follow_check.py` passed again as well.
- **26 December.** Everything was measured and checked again on the final build. Start, memory, processor, saving and exports are as before the work on upright recordings, and `window_cost`, `trouble_check`, `setup_check`, `timeline_check`, `colour_check` and `install_check` passed. During one test in the morning, with five copies of the render tool side by side, the NVIDIA driver logged errors, and the PC had a blue screen (0xEF) six minutes later. A connection is possible and not proven. One copy at a time gave one driver message in ten hours and none in the final checks.
- Version 1.2: clips in 720p, 1080p, 1440p or 4K, presets in Studio, numbers that can be typed, and clips that can be watched while choosing. Studio, timelines, reels and exports work with every size (`lab/test_upright.py`). Watching a clip from Studio first left the open clip black afterwards, because both used the same textures. They have their own now.
- Version 1.2.1: AMD cards record with AMD's own library, tested against a stand-in only. Fixed: sessions through Windows' encoder crashed at their end, and replays above 504 MB ended with an error since 1.2.0.
