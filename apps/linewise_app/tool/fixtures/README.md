# Native playback fixture

`video-clock.mp4` is a synthetic one-second 160×90 MPEG-4 test pattern at 12 fps,
with a mono 48 kHz AAC 880 Hz tone. It is used only by `native_validation.dart`;
it is not registered as a production Flutter asset. The original black media
decoder fixture remains unchanged in `crates/linewise-media/android`.

Generated locally with FFmpeg:

```text
ffmpeg -f lavfi -i testsrc2=size=160x90:rate=12 -f lavfi -i sine=frequency=880:sample_rate=48000:duration=1 -t 1 -c:v mpeg4 -q:v 3 -c:a aac -ac 1 -b:a 64k -movflags +faststart video-clock.mp4
```

For Android, copy this fixture to a readable app-private test path and pass that
absolute path with `--dart-define=LINEWISE_SMOKE_MEDIA=...`. The test runner uses
a loopback HTTP grouping fixture, explicitly records that fact, and exercises
the real Rust subtitle import, database and platform media bridge. It does not
prove an external provider or automatic speech recognition.
