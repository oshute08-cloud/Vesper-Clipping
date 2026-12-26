# M7 · Library and smart titles

## Smart Titles

Off until you turn it on in Settings. While no capture runs, Vesper reads text on a few frames with the text recognition in Windows, on this PC, and suggests a title such as a goal or a round result. A suggestion waits for **Accept**. A name you typed is never replaced. Each suggestion lists what was seen and when, so you can jump there.

Rocket League and Rainbow Six Siege have their own rules. Other games get moments from sound only. Vesper studies its own recordings, and replays named by OBS (`Replay 2026-12-04 17-14-16.mp4`) in the same folder.

- **Rocket League.** A goal brings several lines: GOAL, then its kind, then a hat trick. They wait in a row, so the last ones show during the replay. They are one goal, at the moment when the game says who scored. The same goes for a save and SAVIOR. A clip that ends with the goal still counts it.
- **Siege.** Kills are counted at the crosshair, where they add up (120, 220, 340), and in the list beside it. Points for a won round are no kill. Headshots, assists and WON ROUND 4 or LOST ROUND 3 are read too. A room is named when three quarters of the kills happened there.

On 26 December 2026, 47 clips of one player were watched second by second and compared:

| | Right clips | Events found | Invented |
| --- | ---: | ---: | ---: |
| Before | 22 of 47 | 30 of 54 | 16 |
| After | 47 of 47 | 54 of 54 | 0 |
| After, 39 of them read again a quarter second later | 37 of 39 | 51 of 53 | 0 |

The rules were made with these clips, so others will show new misses. The second reading had not been used at first, but five small faults it showed were fixed as well. All clips have an English HUD in 1080p. Overtime, bicycle and turtle goals, aces and clutches did not occur. To judge a change, keep the output of `read_text.exe` for some clips and run the ignored test `titles_of_read_clips`.

## Pictures

Home shows the latest clip with a picture of up to 1920 × 1080. It is made once the small one is there, and goes when another page opens. Windows makes no pictures of large vertical videos, so FFmpeg makes those.

## Playback volume

The slider beside the mute button, or the up and down arrow keys, set how loud the Library plays. It stays for the next clip. Clips, Studio and exports keep their own levels.

## Input overlay

A clip that was recorded with **Settings → Extras → Input overlay** has an **Inputs** button in the player's bar. It shows or hides the keys and buttons that were pressed. `I` does the same, also in fullscreen. The choice stays for the next clip. The overlay lies where Studio has it for this clip, or where it was put last. Only Studio can move it, and the file itself stays clean.

## Moments and bookmarks

The player marks loud moments, evidence from Smart Titles and your own bookmarks. Set a **Bookmark this moment** shortcut in Settings to mark a play while you play. The marks open in Studio with the clip.

## Playback

While a clip plays, the window is drawn once for each frame of the clip, and at least 60 times a second. On this PC that took a 60 fps clip from 240 draws a second to 71, with no frame missed in 20 seconds before or after. At times the graphics driver did not wait for the display. Then it went from about 2,100 draws a second to 70, and both missed 14 of 1,190 frames. If the display is less than three times as fast as the clip, every refresh is drawn as before, because that keeps the frames even.

## Highlight reel

**Select** puts a circle on every tile. The circle and the words below a clip select it, and its picture still plays, with **Select this clip** beside it.

**Library → Highlight reel** joins the best six seconds of up to eight clips from the current page into one video at 60 fps with short blends. Filter by game, search or show Favourites first to choose the clips. Each part uses a bookmark, else what Smart Titles saw, else the loudest moment. A reel is as fine as the coarsest clip in it. Clips are only read. On this PC a 46-second reel from eight clips took 14 seconds.

## Stepping aside for games

Smart Titles and exports wait while capture is on. They also wait while a game is the window in front, even without capture, and go on by themselves afterwards. The same rules find games here as in automatic capture.

## Screenshots

Set a **Screenshot** shortcut in Settings. While replay or a recording runs, it saves a PNG at the full size of the game window to **Screenshots** in the clip folder. The picture is what Vesper captures, so it shows the desktop if the capture does. `lab/extras_check.py` takes one during a real capture.

## Storage limit

Off by default. When a limit is set, the oldest replays go to the Recycle Bin. Starred, renamed, exported and other files are kept, and so are the three newest. A limit that would move clips at once asks first.

## Checks

`test_titles`, `test_reel` and the `details`, `moments` and `library` tests in `cargo test`.

## Several clips at once

**Select** (or Ctrl and a click) starts choosing. The chosen clips can be opened together on one Studio timeline, in the order they were clicked, starred, copied as files, made into a reel or moved to the Recycle Bin. Delete asks once more and leaves out starred clips. Moving to the Recycle Bin happens in the background.

Drag a clip out of **Library** or **Home** to copy it into another program, such as Discord, an editor or File Explorer. If it is one of the chosen clips, all of them go along. Vesper only offers a copy, so the clip itself always stays. A clip that is dropped back on Vesper changes nothing.

## For Discord

**For Discord** in a clip's details makes a copy of at most 20 MB, the free limit since August 2026, and puts it on the clipboard. A 60-second clip of 304 MB became 18.4 MB at 720p and 60 frames a second in 25 seconds. A clip that is small enough is copied as it is. Like every export it waits while a game is being captured.

## Tiles

Every tile has the shape of its clip, and every row is as wide as the page. A row with an upright clip in it is higher, so that clip is not too narrow to see (`ui/src/shelf.rs`). The shape comes from the index of the file, which is read once. On Home, where places are fixed, a clip of another shape is shown whole over a dim copy of itself. A clip grows out of its tile when it is opened and shrinks back into it when it is closed. An upright one has an upright frame in the player.
