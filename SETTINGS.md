# Settings

Choose **Settings** in the header. The page grows out of the cog and folds back into it. Every change applies and is saved at once. Options that would interrupt a capture are locked until you stop it.

| Section | What is there |
| --- | --- |
| General | Start with Windows, start replay by itself, Smart Titles, sounds, notes on screen, clips without overlap, keep what came before a recording, frame number on the timeline, length of the short clip, the tour |
| Recording | Frame rate, resolution, bitrate, replay length, encoder effort, picture quality, adaptive quantisation, pointer, priority, game detection |
| Sound | Four tracks, voice clean-up, bitrate, the mixer |
| Shortcuts | Six keys, and those that work inside the window |
| Storage | Folder, limit, space used by each game |
| Appearance | Twelve backgrounds or your own picture, brightness, glass, size |
| This PC | Updates, settings that fit this PC, check, report, backup, restore, and what Vesper uses right now |

Everything new here is off, or set to what Vesper did before, until you change it.

## Starting with Windows

Vesper adds one line for your account under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, which Task Manager also lists. Turning the switch off removes it. It then waits beside the clock without a window. Together with **Start replay by itself**, clips are ready without opening anything. Replay records the desktop until a game comes to the front, so that switch also turns on **Record the desktop too**.

Opening Vesper while it runs brings up the one that is there.

`lab/start_check.py` measured 6 MB for Vesper with no window. The replay itself took 246 MB.

## Encoder options

**Resolution** is 720p, 1080p, 1440p or 4K, and 1080p unless you change it. A clip never has more lines than the game's screen, because enlarging it would only cost space: with 4K chosen, a 1440p screen gives 1440p clips. Each size brings the bitrate that suits it (25, 40, 60 and 120 Mbps), which can be changed after. The page says how much memory the replay may take, and a replay that would need more than 900 MB is made shorter. 4K goes up to 120 fps. `lab/size_check.py` records a test window at every size. NVIDIA's encoder on the RTX 4070 SUPER here was busy for 5% of the time in 720p, 13% in 1080p, 20% in 1440p and 44% in 4K, all at 120 fps, and lost no frame. AMD and Intel cards were not tried above 1080p.

`lab/effort_check.py` ran each option for 8 seconds in a real replay of a 240 fps test window at 1080p120, 40 Mbps. No option lost or repeated a frame.

| Option | Encoder chip busy |
| --- | ---: |
| Fastest (standard) | 11% |
| Balanced | 17% |
| Quality | 42% |
| Quality, favour dark areas | 42% |
| Constant bitrate | 12% |

The gain is small. Ten seconds of one Rocket League clip were encoded again at 15 Mbps with FFmpeg's settings for the same presets. Similarity to the original (SSIM, 1 is identical) was 0.9596, 0.9608 and 0.9613. **Favour dark areas** lowered it by about 0.0005, which is expected: it spends bits where the eye looks, not where this measure does. Fastest stays the standard.

## Voice clean-up

Removes rumble, steady noise and quiet room sound from the microphone in clips and in streams. In a synthetic test the noise between words fell from −46 dB to −76 dB (Light) or −87 dB (Strong), and the voice changed by 0.4 dB. The filter's delay of 25 ms is taken out again, so the voice stays in step. Long recordings keep the original sound.

It has not been tried with a real voice and a real room. Turn it off if your voice sounds thin.

## Notes on screen

A small note in the corner says that a clip was saved, a recording started or the microphone was muted. Clicks go through it and Windows leaves it out of every capture. It cannot appear over a game in exclusive fullscreen. While it is visible, a borderless game may lose a little latency because Windows has to draw both. That was not measured, so it is off until you choose it.

## Clips without overlap

If you save twice within the replay length, the second clip begins where the first one ended. A clip has at least 5 seconds. `lab/overlap_check.py` saved four times in a row and got 12, 9, 5 and 8 seconds.

## Backgrounds

`ui/src/paper.rs` draws all twelve, so they take no space in the package. Each has fine bright lines, which is what the glass bends most visibly. Drawing one took between 6 and 45 ms. The last two stay in memory.

## Saving a clip with a controller

**Settings → Shortcuts → Save clip with a controller** is off at first. It can use both sticks pressed together, View and down, or View and RB. The game gets the buttons too. Vesper only looks at controllers while capture runs and this is on, 33 times a second. It uses XInput, so Xbox controllers work, and others only if they appear as one. Tested without a real controller so far.

## Customise Vesper

Open **Customise** beside Settings on Home, Library, Capture, Studio or Live. Drag a widget in the layout preview to move it, or drag one of its corners to resize it smoothly from 55% to 150%. The opposite corner stays in place. The size buttons move in steps of 5%. You can also cycle the tint and glass finish. Click the widget name to select hidden sections. Reset widget affects the selected section. Reset tab restores the whole page. Separate overlapping sections and choose **Save layout** to keep the changes. Cancel or Esc discards the draft.

Each tab has its own widget layout, saved in `%LOCALAPPDATA%\Vesper\workspace.json`. The background and its dimming level are shared by every tab. Set them under **Settings → Appearance**, with a built-in background or a local PNG or JPEG. Changes apply at once and are saved in `background.json`. Keep the original picture at its selected location. A background from an earlier per-tab layout carries over, using the first tab that had one. If a new window shape makes widgets overlap, Vesper temporarily uses their original positions. The Capture picker, mixer and framing editor also use the standard layout while open.

For a Library clip or an enabled Capture preview, use **Fullscreen**, double-click the picture or press **F**. Esc restores the previous view. Motion follows the Windows animation preference at launch. Glass samples the app background, or the clip itself in fullscreen. It does not read the desktop or change the recording layout.

`ui/src/glass.frag` bends the background with Snell refraction through a convex rim and leaves the centre flat for text. Body colour, widget tint and highlights are applied in the same pass. Tune each surface in `optical()` in `ui/src/glass.rs`. Review renders use Full glass because a hidden window never has focus. Set `VESPER_REVIEW_GLASS=Light` to check the simplified path, and `VESPER_REVIEW_PAPER` to the name of a background or a picture path. `VESPER_REVIEW_FINISHES=1` shows Clear on Capture, Smoked on Studio and Jade on Live.

## The tour

Vesper offers a tour the first time its window opens: **Full**, **Brief** or **Skip**. It goes through the pages, points at what it explains and shows Studio edits as small moving sketches. **Settings → General → Tour** starts it again. It exists only while it runs (`ui/src/tour.rs`). Afterwards the window keeps nothing of it, and `tour.txt` beside the settings says that it was seen.
