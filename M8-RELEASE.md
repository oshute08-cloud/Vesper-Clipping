# M8 · Release

~~~powershell
.\lab\package.ps1
~~~

This makes `dist\Vesper` (497 MB) and a zip (195 MB). FFmpeg is most of it. The folder has its own Python and needs no compiler, Rust or Visual C++ runtime. Run `Vesper.exe` in place, or **Install.cmd** to install for one account without administrator rights. It adds Start menu entries and a normal entry in Windows' list of apps. Installing again updates. Removing keeps clips and settings.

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

`Licences` holds Python's licence, FFmpeg's licence and build details, and those of the Rust libraries. The FFmpeg build is GPL. Before giving this package to other people, include the source offer that the GPL requires.

## Tested on 25 December 2026

- The installed copy ran from its own folder with its own Python: health check and report. Install, update and removal worked in a test folder.
- `lab/stall_check.py` froze the recorder for 1.4 s and the game for 4 s. No replay was lost.

## Not tested or built

- Another PC, a clean Windows installation, Windows 10, or any other graphics card. Vesper needs an NVIDIA card.
- The Start menu entries and the entry in Windows' app list.
- HDR, AMD and Intel, which need hardware that was not available. HEVC and AV1 recording were measured and [did not earn a place](CAPTURE-PERFORMANCE.md). Studio can export AV1.
- A capture from the installed copy during a real game.
