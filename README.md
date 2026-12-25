# Vesper

Vesper records your games on this PC, keeps the last minute ready to save, and has an editor, a library and a streaming page. Nothing is uploaded and nothing is collected. The only network connection is a live stream that you start yourself.

| Page | What it does | More |
| --- | --- | --- |
| Capture | 1080p replay up to 240 fps, recordings, separate game, mic, Discord and media tracks, automatic game detection | [Replay](M2-REPLAY.md), [audio](M3-AUDIO.md), [framing](M4-COMPOSITION.md) |
| Library | Search, favourites, games, suggested titles, moments, storage limit, highlight reels | [Library](M7-LIBRARY.md) |
| Studio | Cuts, songs, text, pictures, fades, frame shapes, motion blur, upscaling, colour, exports sized for sharing | [Studio](M5-STUDIO.md) |
| Live | Twitch, YouTube, Kick or your own server, with a camera and a panic button | [Live](M6-LIVE.md) |
| Settings | Seven sections, from encoder options to backgrounds | [Settings](SETTINGS.md), [release](M8-RELEASE.md) |

In Capture, open a game and choose **Start replay**. Press F8 to save the last minute. Clips go to **Videos/Vesper** unless you choose another folder in Library. Run `.\lab\package.ps1` to make a folder and zip that run on another PC with an NVIDIA card.

Windows x64 clipping software. Start with [M1 acceptance](M1-ACCEPTANCE.md) for the approved UI, Siege timing control, synthetic capture and quality results, and limitations. The [M1 review](M1-REVIEW.md) covers the demo walkthrough and earlier NVENC trials. See [the checkpoint](CHECKPOINT.md) for setup.

## Customise Vesper

Open **Customise** beside Settings on Home, Library, Capture, Studio or Live. Drag a widget in the layout preview to move it, or drag one of its corners to resize it smoothly from 55% to 150%. The opposite corner stays in place. The size buttons move in steps of 5%. You can also cycle the tint and glass finish. Click the widget name to select hidden sections. Reset widget affects the selected section. Reset tab restores the whole page. Separate overlapping sections and choose **Save layout** to keep the changes. Cancel or Esc discards the draft.

Each tab has its own widget layout, saved in `%LOCALAPPDATA%\Vesper\workspace.json`. The background and its dimming level are shared by every tab. Set them under **Settings → Appearance**, with a built-in background or a local PNG or JPEG. Changes apply at once and are saved in `background.json`. Keep the original picture at its selected location. A background from an earlier per-tab layout carries over, using the first tab that had one. If a new window shape makes widgets overlap, Vesper temporarily uses their original positions. The Capture picker, mixer and framing editor also use the standard layout while open.

For a Library clip or an enabled Capture preview, use **Fullscreen**, double-click the picture or press **F**. Esc restores the previous view. Motion follows the Windows animation preference at launch. Glass samples the app background, or the clip itself in fullscreen. It does not read the desktop or change the recording layout.

`ui/src/glass.frag` bends the background with Snell refraction through a convex rim and leaves the centre flat for text. Body colour, widget tint and highlights are applied in the same pass. Tune each surface in `optical()` in `ui/src/glass.rs`. Review renders use Full glass because a hidden window never has focus. Set `VESPER_REVIEW_GLASS=Light` to check the simplified path, and `VESPER_REVIEW_PAPER` to the name of a background or a picture path. `VESPER_REVIEW_FINISHES=1` shows Clear on Capture, Smoked on Studio and Jade on Live.

## Resume locally

Open C:\Vesper Project as the workspace. The GitHub Desktop clone is Vesper\Vesper-Clipping. Sync main before editing. Keep the downloaded installers and Vesper-Build-Kit outside Git. Read START-HERE.md, Vesper.md and Performance/Experiments.csv in that kit.

From the clone in Windows PowerShell or PowerShell 7, run the following commands.

```powershell
.\vesper.ps1 doctor
.\vesper.ps1 setup
.\vesper.ps1 bench
```

Setup uses the December 2026 downloads. It may request Windows approval and internet access for Git, Visual Studio Community with Desktop C++, Rust stable MSVC with Clippy and rustfmt, Python 3.12 and the ADK Performance Toolkit. FFmpeg, ffprobe and PresentMon stay in .tools. The wrapper scopes PATH changes to the command. The pinned archive and rustup hashes detect changes against the local downloads. They do not independently establish provenance.

Use **test** for Cargo tests, lint and release build, **verify** to include the kit tests and **report** for JSON tool discovery. Doctor reports discovery only. Check Windows SDK availability by linking a test executable. GitHub Desktop sign-in is separate from gh authentication.

## Evidence from 22 December 2026

Windows 11 26H2 build 26300.10251, RTX 4070 SUPER driver 610.88. FFmpeg git 2d91dece3c, bundled Python 3.12.14 and PresentMon 2.6.1 were located. FilmCraft 0.9.0, Video2X 6.4.0 and 120FPS method were found. Editor compatibility, blur tool and installed presets remain unverified.

- Six kit tests passed. P04 decoded 720 frames at 1080p120 with no grid errors and three 48 kHz AAC tracks.
- P05 generated 7,200 frames. Plain and delayed hybrid remuxes matched the source. Standard hybrid changed timing on 7,199 frames. Keep delayed hybrid as a candidate pending further tests.
- P06 recovered six complete fragments and 720 frames from a 32 MB prefix. No reported issues.
- Single six-second fixture runs to a null sink at 40 Mbps, GOP 120, no B frames or lookahead took 1.248 s on P3, 0.912 s on P1 and 2.562 s on P5. These include decoding and do not measure capture latency, quality or gameplay impact.

## Next steps

Use the [M2 desktop setup and validation steps](M2-REPLAY.md#desktop-preview). Launch **target/release/Vesper.exe**. Keep the checkout and native tools together. Build the audio helper with the rest of the native tools. [Audio and playback](M3-AUDIO.md) covers source controls, privacy, fullscreen and current test coverage.
