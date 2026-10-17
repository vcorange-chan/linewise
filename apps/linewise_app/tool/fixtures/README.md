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

`video-clock-h264.mp4` is an additional baseline H.264 encoding of the same
one-second color source, with its AAC stream copied unchanged. It is a codec
comparison for the API 36.1 emulator, not a replacement for the MPEG-4 case.
The tool preserves both screen captures and separate native track diagnostics.

```text
ffmpeg -n -i video-clock.mp4 -c:v libx264 -profile:v baseline -pix_fmt yuv420p -crf 18 -c:a copy -movflags +faststart video-clock-h264.mp4
```

H.264 comparison SHA-256:
`bffb80ba13b86a8b727787d2a8146975bb53e99ad22f25098f77c0d2a49ae2be`.
