# M6 · Live

**No real service has been used yet.** Everything below was tested against a receiver on the same PC. Try a private or unlisted stream first.

## Go live

1. Start replay in Capture. The stream uses the same captured game.
2. Open **Live → Scene**, choose **Use captured game**, place the camera if you want one and press **Apply**.
3. Open **Live → Stream**, choose a service and paste its stream key. Kick and Custom also need the server from your account.
4. **Rehearse to a file** makes a 20-second video in the Library without a connection. Check picture and sound there.
5. **Go live** counts down five seconds, and Cancel stops it.

While on air, the page shows the picture that viewers get, the time, the bitrate and dropped frames. The top bar shows **ON AIR** on every page. Closing the window to the tray keeps the stream on. Quitting Vesper or stopping capture ends it.

- **Hide picture and sound** shows a “Be right back” card and silences everything at once. Clips keep recording normally.
- **Apply** under Scene puts changes on air. Until then, viewers see the old scene.
- The desktop is never sent. If the game closes or you switch to the desktop, viewers see the card.
- Discord is off by default, because friends in a call have not agreed to be on a stream. Only tracks that Capture records can go live.

## Where things live

`selected.py` owns the stream, so the picture survives reconnections of the capture worker. `stream.exe` draws the scene on the GPU at 1080p60 and FFmpeg encodes it with a second NVENC session. `rtmp.py` sends it.

The stream key is kept in Windows Credential Manager. It is never in a settings file, a session file, a log or a command line, and the page cannot show it again. **Forget** removes it. Twitch and YouTube use encrypted connections, and the server's certificate must be valid.

When the network is slow, a queue holds up to four seconds and then drops to the next complete picture group. After a lost connection it tries again after 1, 2, 4, 8 and then every 15 seconds. Saving clips does not wait for the network.

## Checks

~~~powershell
cd lab
py -3.12 -B -m unittest test_live
py -3.12 -B live_check.py
py -3.12 -B cost_check.py
~~~

`live_check.py` captures a test window, streams it to this PC, saves a clip, kills the receiver, saves another, reconnects, hides the picture and saves a third. It also looks for the key in every command line and session file. It passed on 25 December 2026. `test_live` checks that clicks played at exact seconds land within 12 ms of their place in a rehearsal.

## Not tested or built

- Twitch, YouTube and Kick themselves, and encrypted connections against a real server.
- A physical camera on the stream, and streams longer than half a minute.
- Chat, titles, categories, alerts, automatic bitrate, several services at once, 1440p and HEVC or AV1 streams.

FFmpeg reads pictures in bursts, in step with the sound. Up to twelve can wait in the stream program, so it keeps drawing on time. Before that it was up to 33 ms behind with NVENC in the live check, and 190 ms with Windows' own encoder, where it had to repeat most pictures. Now it is within a few milliseconds with both.
