# Vesper

Windows x64 clipping software, M0 in progress. This is a Rust state library and test harness. There is no recorder or UI executable yet.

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

1. Verify local installation and run the Rust tests. Record display refresh, HDR, game settings and control variance. Build a standalone moving ID and flash counter with QPC trace output. Keep the capture probe separate.
2. Build the M1 native demo with Home and Capture first, then Library, Studio, Live, settings and independent overlay drafts. Test two early F8 saves through Library and Studio. Keep all simulated actions labelled. Do not broadcast.
3. Test D3D11 capture and NVENC with a moving source. Review the UI with the owner before integrating M2 replay. Follow Focus should share one encoder and timeline across source changes, with explicit desktop privacy settings.
