# M5 Studio

Studio shortens a Vesper recording and exports the result as a new MP4. The recording is only read. An edit is a small JSON file of decisions under `%LOCALAPPDATA%\Vesper\studio`, saved after every change and matched to the clip by name, size and modification time.

## Edit

Open a clip in **Library** and select **Edit in Studio**. The timeline shows the kept pieces with one waveform for each separate sound track.

| Action | Control |
| --- | --- |
| Play or pause | Space, or select the picture |
| Move | Drag the timeline, slowly for single frames. Comma and full stop step one frame, arrow keys five seconds |
| Split | S |
| Remove the piece under the playhead and close the gap | Delete |
| Drop everything before or after the playhead | I and O, or **Start here** and **End here** |
| Trim one piece | Drag either end of it in the Clip row |
| Fade a track in or out | Drag the dot at either end of a piece in that track's row. Shift fades every track |
| Undo, redo | Ctrl+Z, Ctrl+Y. A whole drag is one step |
| Zoom, move sideways | Wheel, Shift+wheel |

Set Game, Mic and Discord from 0 to 200% or mute them. You hear levels, mutes and fades while the clip plays, including during a drag. **Hear** switches between the Mix and each separate track.

A fade belongs to one piece and one track. It is a straight line to or from silence. Splitting a piece leaves each fade at its outer edge, and trimming a piece shorter than its fade shortens the fade until the piece grows again. Edits saved before fades existed still open.

The player can only play one recorded track, so it runs muted while `listen.cpp` mixes the separate tracks in time with the picture. Playback always makes the Mix again, at the levels measured from the recorded one. Until those are measured, shortly after a clip opens, it assumes the usual ones. If the tracks cannot be read, playback returns to the recorded sound and the page says so.

Leaving the page or minimising closes the decoder and drops the waveforms. The edit, its undo history and the playhead return with the page.

## Export

- **Exact cuts** encodes the picture again with NVENC, so each cut falls on its frame.
- **Fast copy** keeps the recorded picture packets. A cut can only start on a keyframe, so the page shows how much earlier the cuts will start.

Sound is cut on the sample grid and encoded once in both modes. A muted track is left out. If any level or fade changes, the Mix is made again from the remaining tracks. With Fast copy, a fade in starts at the earlier keyframe. The levels used while recording are not stored in the clip, so the exporter measures them from the recorded Mix first and keeps them.

Exports are saved to the Library folder as `Edit-<id>.mp4`. The ID comes from the clip and the edit, so repeating an export never makes a duplicate. The exporter checks the frame count, frame times, keyframes and tracks before the file gets its final name. One export runs at a time. The queue pauses while capture is on, survives closing to the tray and starts the interrupted export again from its beginning.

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

- Only 1080p H.264 recordings made by Vesper open.
- Playback follows Windows' clock and corrects itself once it is 30 ms out. Its limiter only approximates the exporter's when a track is raised above full level.
- Fades change sound only. The picture does not fade.
- Not built yet: markers, gain curves, solo, shifting a track in time, crop and picture controls, multi-clip edits, a vertical or 60 fps preset, motion blur, upscaling and comparison.
- Encoding only the frames around a cut and copying the rest is still an experiment in the plan (P53).
- An export during a real game session and very long joined recordings have not been tested.
