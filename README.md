# Vesper

**A game clipper, editor and streaming app for Windows, in one window of glass.** Vesper keeps the last minute of your game ready. Press F8 and it is a clip.

Everything stays on your PC. There is no account, no upload, no watermark and nothing is collected.

![Studio, with a clip on the timeline and a track each for game and microphone](docs/studio.png)

## What it does

**Capture**
- Instant replay in 720p, 1080p, 1440p or 4K, at up to 240 fps (120 in 4K), and normal recordings beside it
- Portrait screens and windows are recorded upright
- Separate tracks for game, microphone, Discord and media
- Finds your games and switches to them in about a fifth of a second, or records the desktop
- Optional input overlay, kept apart from the clip so you can move it or take it off later
- Optional webcam, saved beside the clip instead of burned in

**Library**
- Clips sorted by game, with search, favourites and a storage limit
- Suggested titles and moments, found on this PC
- Drag a clip straight into another app
- Upright clips have upright tiles, and every clip grows out of its tile when you open it

**Studio**
- Cuts, songs, text, pictures, fades and speed ramps
- Add as many clips as you like at once. They stay in their own files and are never changed
- Colour wheels, looks and LUTs, motion blur and upscaling
- Vertical and square shapes, exports sized for sharing, SDR to HDR on NVIDIA and AMD cards, and a copy for TikTok that keeps 120 fps
- Open a finished video again and all its edits can still be changed
- Presets for TikTok, YouTube, Discord and your own looks
- Save changes to the clip itself. The original is kept and can be brought back

**Live**
- Twitch, YouTube, Kick or your own server, with a camera and a panic button

| Colour | Library |
| --- | --- |
| ![Colour wheels in Studio](docs/colour.png) | ![A clip playing with the input overlay](docs/library.png) |

## Install

Download **VesperSetup.exe** from [Releases](../../releases) and open it. You choose the folder, a desktop icon, the Start menu and whether Vesper starts with Windows. It needs no administrator rights.

<img src="docs/setup.png" width="520" alt="The installer, 64% done">

Vesper is not signed yet, so Windows may show a warning the first time.

**Updates.** Choose **Settings → This PC → Check for updates**. Vesper asks GitHub only when you press it, checks the download and updates itself. Your clips and settings stay.

**You need** 64-bit Windows 11 and, for the best results, an NVIDIA card. On other cards Vesper records through Windows' own encoder. AMD cards also use their own encoder and upscaler for exports.

## First clip

Vesper offers a short tour when you open it for the first time, then looks at your PC and suggests settings that keep games smooth. Nothing changes until you agree. Or start right away:

1. Open **Capture** and choose your game.
2. Choose **Start replay**.
3. Press **F8** when something good happens.

Clips go to **Videos/Vesper**. You can change the key and the folder in Settings.

## What has not been tested yet

Vesper was built and measured on one PC, with an RTX 4070 SUPER. These still need a real try:

- Intel cards, and Windows 10. AMD cards have been tried by one person so far. If you have one, **Settings → This PC → Make report** shows what it can do.
- Posting the TikTok copy that keeps 60 or 120 fps. It follows a way the community found, which TikTok can change at any time.
- HDR exports on phones, and games whose screen changes its HDR mode or refresh rate while they are recorded
- A real broadcast. Streaming was tested against a receiver on the same PC.
- A real webcam and a real controller

## How it is built

The app, editor, recorder control and installer are written in Rust with [egui](https://github.com/emilk/egui). Capture, sound and encoding helpers are C++ on Windows' own interfaces. FFmpeg does the exports. Python is only used for tests.

See [Building](BUILDING.md) to build it yourself. More detail:
[replay](M2-REPLAY.md) ·
[sound](M3-AUDIO.md) ·
[framing](M4-COMPOSITION.md) ·
[Studio](M5-STUDIO.md) ·
[Live](M6-LIVE.md) ·
[Library](M7-LIBRARY.md) ·
[settings](SETTINGS.md) ·
[release](M8-RELEASE.md) ·
[the way to 1.0](docs/RELEASE_1.0.md) ·
[measurements](CAPTURE-PERFORMANCE.md)

## Credits

| | |
| --- | --- |
| **Idea, direction and testing** | [oshute08-cloud](https://github.com/oshute08-cloud) |
| **Main builder** | Claude Opus 5.6 |
| **Second builder** | GPT 6.3 Astra |

Vesper includes [FFmpeg](https://ffmpeg.org) under the GPL, in the full build from [gyan.dev](https://www.gyan.dev/ffmpeg/builds/) made from [this source](https://github.com/FFmpeg/FFmpeg/tree/2d91dece3c), and open source Rust libraries. Their licences are in the `Licences` folder of every install.
