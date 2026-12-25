# Audio and playback

Use `target/release/Vesper.exe`. Build the helpers with `.\lab\build-counter.ps1` and keep `audio.exe` alongside `wgc.exe`. The checkout and the pinned FFmpeg tools are still required.

## Recording

1. Open **Capture → Select game window**. Choose a window and check Game, Mic and Discord before pressing Start. Stop capture to change sources. The selections follow the running session into the tray. A fresh launch enables only Game.
2. Game includes the selected process and its descendants. Open **Audio mixer** to cycle through recording inputs. Windows default resolves once when replay starts. The selected endpoint and mix preferences persist locally. Choosing a microphone does not enable it. Discord needs a running Discord.exe with one identifiable root. The two application routes use process loopback. There is no desktop fallback. Capturing a non-game application can include all of its process-tree audio, even outside the selected window.
3. Check the live level indicators. Unavailable sources that never opened are omitted. Gaps on an opened route are padded with silence. A failed route retries with backoff up to eight seconds between attempts. Mic stays on the same endpoint through retries and game buffer restarts. Restart capture to follow a new Windows default. Discord requires the same executable path after a reconnect within the same helper. A save warning identifies unavailable tracks or at least 100 ms of padding. Stop capture before leaving a session if you enabled a microphone. Closing to tray keeps capture active.
4. Save with the configured shortcut or Save replay. A single available source is the default AAC track. Multiple available sources produce a default Mix for playback plus independent named Game, Mic and/or Discord tracks for editing. Set each contribution to Mix from 0–200% before starting. Auto reduces Discord by about 6 dB when Game is present. A single available source is saved at its original level. Isolated tracks keep their original levels. Muting the player does not mute recording. Previously silent MP4s remain silent.

## Library

Vesper explicitly starts multitrack Vesper clips on Mix. Windows Media Foundation may enumerate video after the audio streams. Vesper uses the video position to detect reversed Windows MP4 stream order, maps the audio buttons back to file order and checks that video stays selected on each change. Use the Audio button beside Fullscreen to cycle through the isolated tracks and return to Mix. This works with existing Vesper recordings without rewriting them. The pinned ffprobe executable must be available to identify the track layout.

Scroll through one continuous grid. Search and favourites stay above it. Open a clip and choose Fullscreen or press F or F11. The clip covers the screen, and a glass control bar floats over it. Clips with another shape keep their proportions. The controls hide after two seconds during playback. Move the pointer to reveal them. Esc exits clip fullscreen first and returns to the grid on a second press. One symbol switches between play and pause. Space does the same, and the left and right arrows skip five seconds. Run `.\lab\review-ui.ps1 -Clip <path>` to render the player states and the widget editor from a hidden window.

## Implementation and evidence

Each active source has a WASAPI helper tied to both the capture worker and session process (`Vesper.exe --work session`). Windows supplies 48 kHz signed stereo PCM and QPC timestamps in 100 ns units. The bridge keeps the requested history plus 40 seconds, bounded at 200 packets and 192,000 PCM bytes per retained second per source, separate from the compressed video arena. A snapshot uses the actual first and last video slots, including the preceding keyframe. Each slot covers 400 samples. Untrusted timestamps are rejected. Short gaps are padded and overlaps trimmed. Named pipes feed FFmpeg on save without writing raw audio files. Video stays stream copied. The writer checks track order, codec, sample rate, channel count, start, duration and the 120 Hz video grid before publishing.

- Run the regular verify command for synthetic tone isolation, clock alignment, wrap, the video grid and scrolling. A separate 60 s fixture produced 7,200 video frames with zero grid errors and all four AAC streams in about 1.38 s of writer time. This is a synthetic measurement.
- `py -3.12 -B lab/audio_probe.py` plays a quiet three-second synthetic tone and captures only its own player tree. The 600 Hz component measured 40.61 against 0.04 at 900 Hz. The sampled second needed zero padding.
- Run `py -3.12 -B lab/playback_probe.py <vesper-ui-test-exe>` with the executable from `cargo test -p vesper-ui --no-run`. The probe uses the production audio muxer and process-only loopback to check each isolated tone and both initial and reselected Mix for Game/Mic, Game/Mic/Discord and Game/Discord.
- The desktop counter test saved 185 video frames and 74,000 Game samples in session 1798036495993432700. The counter has no intended sound. The separate desktop playback test exercises seek, pause, fullscreen sizing and Esc on a silent Siege recording.
- Live mic and Discord conversations were not recorded for testing. Long-run drift, endpoint recovery, real simultaneous route isolation, FilmCraft edits and gameplay cost still need validation. This implementation encodes AAC at save time. The new PCM3 helper fits device positions against QPC over up to 32 observations per route, falls back to timestamp error for zero-position loopback, limits correction to ±250 ppm and ramps in for 5 ms after a reset. The report includes correction counts, fitted ppm and reconnects. These settings are provisional. Verify injected drift, unplug, process restarts, saved mix levels, the FilmCraft workflow and 30-minute sync before accepting M3. Continuous AAC encoding remains open.

## Media, and sound without a game · 25 December 2026

There are four sources: **Game**, **Mic**, **Discord** and **Media**. A new installation starts with the first three on and Media off. The choice is kept in `%LOCALAPPDATA%/Vesper/sounds.json`.

- **Media** holds music players, video players and browsers, all of those that are open at once. `lab/crowd.h` has the list. It is mixed at half level beside a game, like Discord, until you set a level.
- **Game** holds the selected game. With no game open it holds every other program, but never Discord or anything on the Media list. A switch that is off keeps its sound out of the clip.
- Discord in a browser counts as Media.
- A program is found by its Windows sound session, checked twice a second. A program that opens a session and plays at once can lose its first half second. Windows' own notification sounds and Explorer are left out.
- Windows can only capture a program together with everything it started. A program that started Discord or a player is therefore left out of the Game source.
- Media is a separate track in the clip and is off for streams.

`lab/crowd_check.py` plays four tones from programs named Spotify, chrome, Discord and SomeTool. On 25 December 2026 each source heard only its own, with the others at least 70 dB lower.
