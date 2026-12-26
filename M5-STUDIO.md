# M5 Studio

Studio shortens a Vesper recording and exports the result as a new MP4. The recording is only read. An edit is a small JSON file of decisions under `%LOCALAPPDATA%\Vesper\studio`, saved after every change and matched to the clip by name, size and modification time.

**Finished videos can be changed again.** Each export remembers its clip and its edit in the same folder (`ui/src/studio/origin.rs`). Opening the finished video in Studio opens that clip with that edit. Changes are kept apart from newer edits of the clip, undo goes back to what the video shows, and an export becomes another video. The clip has to be there still, in its old folder or beside the video. For videos made before this, Vesper tries the saved edits in every format, because the name of a video tells which edit made it. If none fits, it says so.

## Edit

Open a clip in **Library** and select **Edit in Studio**. The timeline shows the kept pieces with one waveform for each separate sound track.

| Action | Control |
| --- | --- |
| Play or pause | Space, or select the picture |
| Move | Drag the ruler or a sound track. The playhead is always under the pointer. The tag on top of it shows the number of the frame, with buttons for one frame back and forward, which repeat while they are held. Comma and full stop step one frame, arrow keys five seconds |
| Split | S |
| Remove the piece under the playhead and close the gap | Delete |
| Drop everything before or after the playhead | I and O, or **Start here** and **End here** |
| Show a piece twice | Ctrl+D puts a copy right after it |
| Change the order | Drag a piece in the Clip row. The others slide aside. Ctrl+Left and Ctrl+Right move the piece under the playhead |
| Trim one piece | Drag either end of it in the Clip row |
| Fade a track in or out | Drag the dot at either end of a piece in that track's row. Shift fades every track |
| Undo, redo | Ctrl+Z, Ctrl+Y. A whole drag is one step |
| Zoom, move sideways | Wheel, Shift+wheel |

Set Game, Mic and Discord from 0 to 200% or mute them. You hear levels, mutes and fades while the clip plays, including during a drag. **Hear** switches between the Mix and each separate track.

A fade belongs to one piece and one track. It is a straight line to or from silence. Splitting a piece leaves each fade at its outer edge, and trimming a piece shorter than its fade shortens the fade until the piece grows again. Edits saved before fades existed still open.

Each piece can also have its own volume per track (0 to 200%). With more than one piece, **This piece** on the Edit page switches the sliders from the whole track to the piece under the playhead. Where the recording runs on from the piece before, the volume glides for 0.15 seconds. After a cut it changes at once. The Mix follows.

A moved piece keeps its fades, volumes, speed, zoom and entrance. It can be trimmed until it meets another piece in the recording. Bookmarks and layers stay with the recorded moment they were put on. A layer over several pieces covers everything between the first and the last of them.

The player can only play one recorded track, so it runs muted while `listen.cpp` mixes the separate tracks in time with the picture. Playback always makes the Mix again, at the levels measured from the recorded one. Until those are measured, shortly after a clip opens, it assumes the usual ones. If the tracks cannot be read, playback returns to the recorded sound and the page says so.

Leaving the page or minimising closes the decoder and drops the waveforms. The edit, its undo history and the playhead return with the page.

## Finish: format, motion and colour

Choosing a frame shape under **Format** moves the player to that shape. The timeline and tools follow in one spring motion, which respects the Windows animation setting.

- **Motion blur** uses real shutter maths. `enhance.exe` estimates motion between neighbouring frames and averages many positions along it for the time the shutter is open. Light, Natural and Full are shutter lengths. This is a different method from tools that blend whole frames, which leave separate ghost images on fast motion. In `test_export` the result had less than 4 levels of RMS error against a mathematically exact open shutter, and was closer than frame blending.
- **Numbers** beside every slider can be typed. Click one, type, press Enter. Values outside the slider's range become its lowest or highest one.
- **Presets** at the top of every page sets a look in one click, as one step to undo: TikTok at 120 fps with its copy, TikTok in HDR, YouTube, TikTok, Reels and Shorts at 60 fps, and Discord under 10 MB. **Save this look…** keeps shape, size, speed, colours and effects under a name of yours, in `%LOCALAPPDATA%\Vesper\studio\presets.json`. Words, songs, pictures, the webcam and the part of the picture in view stay with their clip.
- **Upscaling** to 1440p or 4K uses NVIDIA RTX Video super resolution when the driver offers it, AMD's video upscaler on AMD cards (not tried on one yet), and a sharp EWA (jinc) scaler otherwise. The result does not depend on Video2X or a model download.
- **Colour** has exposure, contrast, temperature and other sliders, wheels for shadows, midtones and highlights, eight styles and `.cube` LUT files with a strength. The preview and the export use the same 33-point 3D LUT.
- **Size** presets keep the file under 10, 20, 50 or 100 MB.
- **GIF** on the Format page makes a silent GIF of up to 20 seconds instead, at most 640 pixels on its longer side. It gets smaller and slower until it fits the chosen size, or 50 MB. It is saved in the `GIFs` folder beside the clips and put on the clipboard. Six seconds of a game became 14.8 MB at 25 frames a second. The preview still shows the video, with all its colours.
- **TikTok copy that keeps 120 fps** on the Format page appears with 60 or 120 fps. The export is the usual video. Beside it, a copy goes into the `TikTok` folder inside the clip folder, which Library does not list. TikTok normally brings videos down to 30 or 60 fps. In the copy, the clock in the movie header and in the header of the video track runs four times slower (twice for 60 fps), so TikTok reads 30 fps and has no reason to drop frames. At most sixteen bytes of the index change. Pictures and sound are the same bytes, which the exporter checks. Players on a PC may show the copy in slow motion, and its sound keeps a few milliseconds of padding at the end. This is a way that the community found (`ut0ku/120fps-method`, `realbay/tiktok-fps-patcher`), not a feature of TikTok, whose rules for apps that post allow 23 to 60 fps. It can stop working at any time. Nothing was uploaded for a test. HDR, AV1 and GIF have no such copy: a changed HDR file is said to lose its HDR in TikTok, and AV1 is not on TikTok's list.
- **Upright recordings** (1080 × 1920) are edited like all others. A crop to a wide video takes the full width, **Blurred** makes a wide video with soft edges at the sides, and **Vertical** keeps every pixel. A timeline has the shape of its first clip, and clips of the other shape are fitted into it. Videos that a phone stored on their side are turned first. A highlight reel is only upright when all of its clips are.
- **HDR** on the Format page makes an HDR video from an ordinary clip. NVIDIA's RTX Video HDR guesses how bright lights really were, which is the video version of RTX HDR in games. Detail that was lost to pure white does not come back. White becomes about 560 nits, middle grey about 80. RTX adds some saturation of its own. Without it in the driver, and on AMD cards, Vesper lifts bright parts itself: small lights to about 900 nits, large white areas to about 350, so a menu or the sky does not blind. The file is HEVC Main 10 with the `hvc1` tag in HLG and BT.2020, the kind that phones record, at 35 Mbps or less in 1080p. Words and pictures are part of what gets brighter. Ten seconds took 5.4 s. The preview stays SDR. With its indicator switched on, the driver writes "RTX HDR" into the picture, so `enhance.exe` gives it a strip above the picture and cuts that off again. The driver only does this for one program at a time, and tells every other one that it does so too. So `enhance.exe` looks at a grey test picture first, waits up to twelve seconds for its turn, and keeps an eye on a small patch in that strip. If a browser has RTX Video, or takes it during an export, Vesper's own way makes the whole video. Nothing was uploaded for a test, and TikTok publishes no rules for HDR that were found: whether it keeps a video in HDR is up to TikTok.
- **AV1** is an option for shared videos. On three 12-second excerpts of real clips at the same size, VMAF was 4.8, 9.4 and 12.9 points above H.264 at 2.5 Mbps, and 1.9, 2.9 and 4.5 points at 5 Mbps. Older phones and PCs cannot play it, and Windows may need its AV1 extension. H.264 stays the default.

A look always makes a new video. If `enhance.exe` cannot run, FFmpeg finishes the video instead. Colour and framing stay the same, blur averages whole frames and enlarging is ordinary. The export status says so while it runs.

The name at the top of the panel is the section in use: Edit, Format, Motion, Colour or Layers. Click it for the menu, or press 1 to 5.

Ctrl+C copies how the piece under the playhead looks and sounds: speed, zoom, start and volumes. Ctrl+V puts that on another piece, and Ctrl+Shift+V on all of them. Home and End go to the ends, J, K and L step back, pause and play, and + and − zoom the timeline.

## Layers, sounds and pieces

- **Input overlay** shows the left half of a keyboard and a mouse, or a controller, over the clip. Turn on **Settings → Extras → Input overlay** before you play. Vesper then keeps what was pressed in `%LOCALAPPDATA%\Vesper\inputs`, one small file for each clip, and the video itself stays clean. In Studio, **Layers → Inputs** puts the overlay on or takes it off at any time. Drag it, pull its corner, or use the size and opacity sliders. Only an export makes it part of the picture. It follows cuts, speeds, freezes and added clips, and the next clip starts with it in the same place.
  - It shows the device that was used last, and changes after the other one has rested for 0.3 seconds. Letters follow the keyboard layout. Controllers have to speak XInput, as Xbox ones do. A PlayStation controller needs Steam Input or a similar tool. Mouse movement and the wheel's turning are not shown.
  - Only the 26 keys, five mouse buttons and the controller are read, about 60 to 120 times a second, and only while the game is in front. Nothing typed on the desktop or in another program is read or kept. A chat inside the game is part of the game, so its left-hand keys are. Windows does not tell Vesper about keys while a game that runs as administrator is in front.
  - Files of clips that have been gone for a month are removed. `ui/src/inputs.rs` draws the preview and the export, `ui/src/work/pressed.rs` records. `py -3.12 -B lab\input_check.py` presses real keys in a test window and compares the times.
- **Webcam** works like the input overlay. Choose a camera in **Settings → Extras → Webcam** before you play. It is on only while capture runs, and Vesper keeps its picture (up to 720p, 30 pictures a second) as a small video in `%LOCALAPPDATA%\Vesper\webcam` for each clip. **Layers → Webcam** puts it on or takes it off. It can be a circle, mirrored, dragged and resized. It follows cuts, speeds, freezes and added clips, and hides where the camera was off.
  - `ui/src/work/webcam.rs` runs FFmpeg on the camera and keeps the compressed pictures of the replay's length in memory. `ui/src/webcam.rs` holds small JPEG copies while Studio is open. No sound is taken from the camera, since the microphone has a track of its own.
  - `py -3.12 -B lab\webcam_check.py` lets a stand-in film the recorded window and compares both. The camera's pictures were 6 to 23 ms late. A real camera adds its own delay, which was not measured: this PC has none.
- **Real light for HDR.** An ordinary clip keeps the colours and detail of a game in HDR, but not how bright its lights were. With **Settings → Extras → Real light for HDR**, `lab/light.cpp` records that beside the clip while a game is on a screen in HDR: a grey video of 960 × 540 at 60 pictures a second, in five doublings from just below white. **Format → HDR** then uses it instead of RTX Video's guess. It runs through the same cuts, zooms, speeds and blur as the picture, and `enhance.exe hdr real` puts both together. Text, webcam and inputs keep ordinary brightness.
  - On an HDR screen with white at 240 nits, patches of 120, 240, 360, 480, 720 and 960 nits came out as 120, 228, 354, 473, 698 and 926. The guess gave 226 for the first and 491 to 552 for the rest (`lab/hdr_check.py --hdr --light`). HLG ends at 1000 nits.
  - It takes about 5% of one core and 180 MB while it runs, and nothing otherwise. If the light is not known for all of a video, all of it is guessed.
- **Part of the game** (**Layers → + Picture**) shows a part of the recording once more somewhere else: the map, the kill feed or the score, which a tall video would lose. Drag a frame over it, then place it like the webcam. There can be four, and each can be round. They keep their place while the picture around them zooms or shakes, and get the same speeds, colours and HDR. Each one makes the export take about as long again as the picture alone.
- **Text and pictures** (up to 24) lie over a finished video. They can just appear, fade, rise or pop, which springs a little past their size. They are drawn by `ui/src/layers.rs` for both the preview and the export, so both match. Each one covers a range of source frames, so it stays with its moment when something before it is cut.
- **Songs and other sounds** (up to 8) can be any audio FFmpeg reads. Add them with **+ Audio** or drop them on Studio. The first plays from the start, later ones from the playhead. Drag a bar to move it and its ends to trim it. Each has its own level, start in the file and fade out. **Clip %** is how loud the clip is while it plays, with a change of 0.15 seconds on both sides. The lowest counts when several play. Bars and their ends hold on to cuts, markers, beats, the playhead and other bars. Hold Alt to place them freely. Under **+ Audio** are also five effects made by `sfx.rs`: Whoosh, Boom, Hit, Riser and Pop. They have been checked by measurement only, not by ear. Studio decodes each file once to raw samples in `edits/songs` (the newest twelve are kept) and `listen.cpp` reads them from there while playing. The export mixes from the original files. Beats are estimated in `tune.rs`; *Cut on beats* moves the end of each piece to the nearest one.
- **Each piece** can have its own speed (10 to 400%, pitch kept), zoom and way in (cut, black, flash or blend). It can also begin with a **Punch**, a quick zoom in that settles again, and a **Shake**. The preview and `enhance.exe` use the same formula, and `test_a_kick_moves_like_the_preview` finds a dot in the exported frames within 1.6 pixels of where it should be. Without `enhance.exe` there is no such movement. **Replay** (R) shows the last second and a half before the playhead again at 40% speed, after a flash, and then the video goes on. It is a piece like any other, so its speed, zoom and ends can be changed. **Velocity** makes seven pieces around the playhead that go fast, slow and fast again: 250% down to 30% for 0.4 seconds of the recording and back. Each can be changed afterwards. It needs about half a second on both sides. Where speeds meet, the sound fades for 5 ms, since stretched pieces do not fit together exactly and would click. **Freeze** splits at the playhead and holds that frame for 1, 2, 3 or 0.5 seconds. The clip is silent then and songs play on. A blend into a held piece becomes a plain cut. A blend lets the piece before run on for half a second under the new one while it fades. The length of the video stays the same. A zoom glides where nothing was cut out. `enhance.exe pieces` makes in-between frames for slow parts.
- While playing, a second muted player waits on the first frame of the next piece from 2.5 seconds before a cut. The change takes about 12 ms, where one player needed up to 94 ms. It closes when playback stops. Very short pieces can still use the slower way.
- Leaving Studio releases the decoder, textures, song, waveforms and audio thread (`lab/switch_check.py`).
- **One decoder for all clips.** NVIDIA's OpenGL driver (610.88) keeps 64 KB for every thread that starts in a process after its window was first drawn. Windows starts two for each clip it decodes, so opening clips used to leave about 0.3 MB each behind. `ui/src/decoder.h` keeps the H.264 decoder and hands it to the next clip, and frees it after 30 seconds without one. In `switch_check.py`, 800 switches now grow by 8.4 MB between the middle and last third, where they grew by 30.7 MB before. Some growth is left, from other threads that Windows starts. AV1 clips still use a new decoder each time.

## Several clips on one timeline

**+ Clip** on the timeline or on the Layers page opens a chooser with the clips in your Library. Press a picture to watch the clip, and the circles in the order the clips should play, or pick files from a folder. All of them are added in one go after the last piece, up to 64 pieces and one hour in total. Videos can also be dropped on Studio from another window. Without a clip open, the first one starts the timeline. An MP4 or MOV from elsewhere is converted to 1080p at 60 or 120 frames a second first. A timeline has the size of its first clip, so a 1080p clip on a 1440p timeline is converted too.

Vesper writes one longer recording, `Studio-….mp4`, and moves the whole edit over to it: pieces, fades, layers and sounds. The originals stay as they are. Undo starts again from there.

Vesper recordings with the same frame rate are copied without any loss, also when their other settings differ. A video from elsewhere, or with another frame rate, is fitted to 1080p at the open clip's frame rate and encoded once, with the graphics card reading and writing it. What is on the timeline already is never encoded again. Adding a 52-second clip from another recorder to a two-minute timeline took 16 s (67 s before), and two Vesper clips 4 s. Sound tracks keep their names. Where one video lacks a track, it is silent.

`lab/append_check.py first.mp4 second.mp4` tests both ways. Pictures from both sides of the seam matched their originals (SSIM 1.0 copied, 0.996 encoded).

## Export

- **Exact cuts** encodes only the frames around a cut again and copies the rest. If a recording does not allow that, all of it is encoded with NVENC.
- **Fast copy** keeps the recorded picture packets. A cut can only start on a keyframe, so the page shows how much earlier the cuts will start.

Sound is cut on the sample grid and encoded once in both modes. A muted track is left out. If any level or fade changes, the Mix is made again from the remaining tracks. With Fast copy, a fade in starts at the earlier keyframe. The levels used while recording are not stored in the clip, so the exporter measures them from the recorded Mix first and keeps them.

Exports are saved to the Library folder as `Edit-<id>.mp4`. The ID comes from the clip and the edit, so repeating an export never makes a duplicate. The exporter checks the frame count, frame times, keyframes and tracks before the file gets its final name. One export runs at a time. The queue survives closing to the tray and starts an interrupted export again from its beginning. Exports also run while a replay does. When a game is open, Studio asks first: **Export now**, or **After the game**, which waits until the game is closed. One that runs is never interrupted.

**Save to clip** gives the changes to the clip itself. The new video takes its place, name, title and star in Library. The recording moves to an `Originals` folder beside the clips, which Library does not list, so every later change still starts from it and no quality is lost by saving often. **Restore original** brings it back. When the clip is deleted in Library or by the storage limit, its recording goes to the Recycle Bin too. The space for originals does not count towards the limit. A finished video that was opened again can be saved the same way; its earlier version goes to the Recycle Bin. Timelines of several clips and GIFs only become new files. `lab/save_check.py` saves a clip three times and takes it all back, and compares the bytes.

## Checks

~~~powershell
cd lab
py -3.12 -B -m unittest test_export
cd ..
.\lab\review-ui.ps1 -Clip <recording.mp4>
py -3.12 -B lab\switch_check.py
py -3.12 -B lab\listen_probe.py <vesper-ui-test-exe>
~~~

`test_export` makes a clip with numbered frames, tones and timed clicks. It reads back every exported frame number, compares copied packets, checks click positions to within 24 samples and measures levels and fades. `review-ui.ps1 -Clip` renders the page, drags a fade and a trim handle, plays over a cut and exports through the queue. `switch_check.py` opens a clip in Studio on every round.

`listen_probe.py` takes the executable from `cargo test -p vesper-ui --no-run`. Its `render` part compares playback's sound with an export of the same edit. Its `speakers` part plays quiet tones and clicks and records only that player. Run nothing heavy beside it. On 24 December 2026 playback differed from the export by 24 dB or more below each track's level. Clicks were heard 16.5 ms after the correct time, and 5.6 ms after a cut. Windows' own playback is 21 ms late, because it plays the AAC lead-in that the file says to skip.

On 24 December 2026 a 60-second 1080p120 recording cut to 49.9 seconds took 2.2 s with Fast copy and 21.7 s with Exact cuts on this PC. That run used a slightly higher quality setting than the current one.

## Limits and remaining work

- Only H.264 recordings of 1920 × 1080 or 1080 × 1920 made by Vesper open as they are. Others are converted once.
- Playback follows Windows' clock and corrects itself once it is 30 ms out. Its limiter only approximates the exporter's when a track is raised above full level.
- Playback shows about one frame too many at a cut before it jumps. The exported file does not.
- A blend changes the picture only. Use the fade dots for the sound. While playing, the preview fades a still of the piece before. The export keeps it moving. A blend is not shown while the timeline is paused or dragged.
- Fades change sound only. The picture does not fade.
- A moment can be there more than once. A layer over it then lies over everything from its first showing to its last, and markers show at the first.
- Not built yet: gain curves and shifting a track in time. **Hear** plays one track alone. Library makes [highlight reels](M7-LIBRARY.md) from several clips.
- An export during a real game session and very long joined recordings have not been tested.

## Several clips on one timeline (1.0)

Adding a clip no longer makes a new video. A timeline is a small list, `studio/timelines/<number>.strip`, that names the originals, their length and their tracks. They are only read.

- **Pictures.** `ui/src/strip.rs` makes the index of one MP4 in memory whose packets lie in the originals. Windows' player reads it through a byte stream (`joined.h`), FFmpeg through its `concatf:` protocol. Clips with other headers get their own before each keyframe.
- **Sound.** Each clip's tracks are read from its own file and begin with its first picture, in the mixer (`listen.cpp`) and in the exporter (`work/line.rs`). So no error adds up from clip to clip.
- **Clips from elsewhere**, or with another rate, are converted once into `studio/converted`. Until then their first picture stands in. HDR ones become SDR and keep their light beside them for an HDR export.
- **Moved clips.** Studio names them and offers **Find it**. Only a file with the same size, length and tracks is accepted.
- Edits did not change, so earlier projects open as before, also those with a joined `Studio-…` video.

Adding a recording of 60 seconds takes 0.07 to 0.17 s, one from another recorder 0.5 s until it can be used. Checks: `lab/test_timeline.py`, `lab/timeline_check.py`.
