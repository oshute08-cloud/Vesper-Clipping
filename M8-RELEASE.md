# M8 · Release

~~~powershell
.\lab\package.ps1
~~~

This makes `dist\Vesper` (237 MB) and a zip (94 MB). FFmpeg is most of it. The folder needs no compiler, Rust, Python or Visual C++ runtime. Run `Vesper.exe` in place, or **Install.cmd** to install for one account without administrator rights. It adds Start menu entries and a normal entry in Windows' list of apps. Installing again updates. Removing keeps clips and settings.

The installer checks every program file against `package.json` before it copies, and keeps the old version until the new copy is complete. It does not go near a folder with other files in it.

**The package is not signed.** Windows SmartScreen will warn on another PC. Signing needs a certificate. Vesper never checks for updates by itself.

## Safe mode

**Vesper (safe mode)** in the Start menu, or `Vesper.exe --safe-mode`, starts without most saved settings and with light graphics. Use it if a setting causes trouble.

## Settings → This PC

- **Check** looks for missing files, tries each video encoder, and tests the clip folder and its speed.
- **Report** writes a text file to `Vesper backups` in the clip folder. Names, folders, window titles, addresses and keys are left out. Read it before you share it. Nothing sends it.
- **Back up** saves every setting and edit to a zip. Stream keys are not in it.
- **Restore** puts the newest backup back, after saving the current settings.

## Licences

`Licences` holds FFmpeg's licence and build details, and those of the Rust libraries. The FFmpeg build is GPL. Before giving this package to other people, include the source offer that the GPL requires.

## Tested on 25 December 2026

- The installed copy ran from its own folder: health check and report. Install, update and removal worked in a test folder.
- `lab/stall_check.py` froze the recorder for 1.4 s and the game for 4 s. No replay was lost.

## Not tested or built

- Another PC, a clean Windows installation, Windows 10, or any other graphics card. Vesper needs an NVIDIA card.
- The Start menu entries and the entry in Windows' app list.
- AMD and Intel, which need hardware that was not available. [HDR screens](M2-REPLAY.md#hdr-screens) are converted to ordinary colours, and clips stay SDR. HEVC and AV1 recording were measured and [did not earn a place](CAPTURE-PERFORMANCE.md). Studio can export AV1.
- A capture from the installed copy during a real game.

## One language for the work outside the window

Capture and rendering stay in C++. Everything else that ran in Python is now part of `Vesper.exe`, in `ui/src/work/`. The window starts itself again with `--work <job>` for a capture session, an export, a joined recording, a reel, a title or a health check. A job that fails or hangs cannot hold up the window. Python is only used by the check scripts in `lab`.

| Measured on this PC | Python | Rust |
|---|---|---|
| Session process, private memory | 17 MB | 4 MB |
| Package | 497 MB | 237 MB |
| Zip | 195 MB | 94 MB |

Helpers pass raw pictures to each other through a plain pipe (`work::link`). The pipes of Rust's standard library would copy every picture through Vesper, which cost 40% of a core during a stream before it was found.

## The installer and updates

`lab\package.ps1` also makes `dist\VesperSetup.exe`, one file of about 105 MB. It is Vesper itself with everything else packed behind it (`ui/src/setup`), so it has the same glass and needs nothing else. It installs for one Windows account without administrator rights. The options are the folder, a desktop icon, the Start menu, starting with Windows and opening Vesper at the end. It unpacks a complete copy first and checks every file, so a failure leaves the old version in place. Windows lists it under installed apps, and removing it asks whether the settings should go too. Clips always stay.

`VesperSetup.exe --quiet [--folder FOLDER] [--no-shortcuts]` installs without a window. The program is not signed, so Windows may warn about it the first time on another PC.

**Settings → This PC → Check for updates** asks GitHub for the newest release, only when it is pressed. A release needs a tag such as `v0.9.1` and `VesperSetup.exe` as a file. The download has to match the size and SHA-256 that GitHub lists. The setup then replaces the program and opens it again. This works once the repository, or its releases, are public.
