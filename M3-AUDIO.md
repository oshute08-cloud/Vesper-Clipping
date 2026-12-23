# Audio and playback

Use `target/release/Vesper.exe`. Build the helpers with `.\lab\build-counter.ps1` and keep `audio.exe` alongside `wgc.exe`. The checkout, Python and pinned FFmpeg tools are still required.

## Recording

1. Open **Capture → Select game window**. Choose a window and check Game, Mic and Discord before pressing Start. Stop capture to change sources. The selections follow the running session into the tray. A fresh launch enables only Game.
2. Game includes the selected process and its descendants. Mic uses the Windows default recording endpoint. Discord needs a running Discord.exe with one identifiable root. The two application routes use process loopback. There is no desktop fallback. Capturing a non-game application can include all of its process-tree audio, even outside the selected window.
3. Check the live level indicators. Unavailable sources that never opened are omitted. Gaps on an opened route are padded with silence. Restart capture after a disconnect, default device change or Discord restart. Stop capture before leaving a session if you enabled a microphone. Closing to tray keeps capture active.
4. Save with the configured shortcut or Save replay. A single available source is the default AAC track. Multiple available sources produce a default Mix for playback plus independent named Game, Mic and/or Discord tracks for editing. When Game and Discord are both present, the new default mix reduces Discord by about 6 dB. Isolated tracks keep their original levels. Muting the player does not mute recording. Previously silent MP4s remain silent.

## Library

Vesper explicitly starts multitrack Vesper clips on Mix. Windows Media Foundation may enumerate video after the audio streams. Vesper uses the video position to detect reversed Windows MP4 stream order, maps the audio buttons back to file order and checks that video stays selected on each change. Use the Audio button beside Fullscreen to cycle through the isolated tracks and return to Mix. This works with existing Vesper recordings without rewriting them. The pinned ffprobe executable must be available to identify the track layout.

Scroll through one continuous grid. Search and favourites stay above it. Open a clip and choose Fullscreen or press F or F11. The controls hide after two seconds during playback. Move the pointer to reveal them. Esc exits clip fullscreen first and returns to the grid on a second press. Space pauses and the left and right arrows skip five seconds.

## Implementation and evidence

Each active source has a WASAPI helper tied to both the capture worker and Python bridge. Windows supplies 48 kHz signed stereo PCM and QPC timestamps in 100 ns units. The bridge keeps up to 100 seconds, 20,000 packets and 19.2 MB of PCM per source, separate from the compressed video arena. A snapshot uses the actual first and last video slots, including the preceding keyframe. Each slot covers 400 samples. Untrusted timestamps are rejected. Short gaps are padded and overlaps trimmed. Named pipes feed FFmpeg on save without writing raw audio files. Video stays stream copied. The writer checks track order, codec, sample rate, channel count, start, duration and the 120 Hz video grid before publishing.

- Run the regular verify command for synthetic tone isolation, clock alignment, wrap, the video grid and scrolling. A separate 60 s fixture produced 7,200 video frames with zero grid errors and all four AAC streams in about 1.38 s of writer time. This is a synthetic measurement.
- `py -3.12 -B lab/audio_probe.py` plays a quiet three-second synthetic tone and captures only its own player tree. The 600 Hz component measured 40.61 against 0.04 at 900 Hz. The sampled second needed zero padding.
- Run `py -3.12 -B lab/playback_probe.py <vesper-ui-test-exe>` with the executable from `cargo test -p vesper-ui --no-run`. The probe uses the production audio muxer and process-only loopback to check each isolated tone and both initial and reselected Mix for Game/Mic, Game/Mic/Discord and Game/Discord.
- The desktop counter test saved 185 video frames and 74,000 Game samples in session 1798036495993432700. The counter has no intended sound. The separate desktop playback test exercises seek, pause, fullscreen sizing and Esc on a silent Siege recording.
- Live mic and Discord conversations were not recorded for testing. Long-run drift, endpoint recovery, real simultaneous route isolation, FilmCraft edits and gameplay cost still need validation. This implementation encodes AAC at save time. Continuous AAC encoding, gradual clock correction and per-track playback controls remain open.
