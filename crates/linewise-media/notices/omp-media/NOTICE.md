# OMP media notices and source pointers

This bundle records immutable upstream notice texts and source pointers for the
identified playback binaries. It is not a complete corresponding-source delivery,
license choice, legal conclusion, reproducibility claim, or release approval.
`media-sources.json` binds the exact runtime bytes and lists every bundled file.

## Windows

The bound `libmpv-2.dll` is the media-kit 2023-09-24 x64 archive's library, with
mpv version commit `652a1dd90711839acdccc08004056d25514ef2d8` and an observed
FFmpeg `n6.0` label. The Windows mpv notices are separately sourced from that
fixed upstream commit. FFmpeg's n6.0 upstream license texts apply as declared
baseline pointers for both platforms; they do not prove an unpatched checkout.

The exact Windows producer recipe, run-specific configuration, static dependency
checkout/patch list, and corresponding-source/relinking materials remain unknown.
The historical f5a6f879 GPL/nonfree recipe candidate was excluded from provenance:
its defaults conflict with the actual binary and it is not the authenticated
producer recipe. It is not presented here as a build/source correspondence.
ANGLE and other Windows transitive component notice/source mapping is unresolved;
this bundle does not claim to cover those files.

## Android

The bound arm64-v8a and x86_64 libraries come from media-kit v1.1.7 default jars.
The declared producer baseline is
`media-kit/libmpv-android-video-build@fe8c3ac1a91c09aa6fb1deccbc833f1bafa54768`.
It declares mpv, FFmpeg n6.0, mbedtls, dav1d, libxml2, FreeType, FriBidi,
HarfBuzz and libass. Each version/commit and a GitHub source archive URL is in
`components`. These are source pointers, not source archives delivered in this
bundle and not a producer-authenticated actual checkout manifest.

Three original declared patches are included: mpv JavaVM registration, FFmpeg
DASH BaseURL escaping and HLS MP4 seeking. Their presence does not establish that
they exhaust the actual dirty tree or that every declared patch is proven in
machine code. The producer repository LICENSE is separate from the licenses of
its resulting binaries and statically linked components.

The Android actual checkout, complete dirty diff, compiler/toolchain identity,
configuration, static object/link map and corresponding-source package remain
unresolved. Published recipe/toolchain path observations are not substituted for
an actual compiler provenance record.

## Reading the license files

The files are original bytes. Windows and Android mpv license texts may have the
same content hash, but their fixed commits and origins are recorded separately.
Alternative GPL/LGPL or FreeType license texts are supplied as upstream notices;
OMP does not select or infer a licensing route merely by including them. Internal
exceptions and per-file/transitive notices may require additional materials once
the real build manifests are obtained. `source_correspondence_confirmed` remains
false and all unresolved evidence is listed in the index.

- ffmpeg-declared-baseline: `n6.0` / `ea3d24bbe3c58b171e55fe2151fc7ffaca3ab3d2` — https://github.com/FFmpeg/FFmpeg/archive/ea3d24bbe3c58b171e55fe2151fc7ffaca3ab3d2.tar.gz

- mbedtls-declared-baseline: `v3.4.0` / `1873d3bfc2da771672bd8e7e8f41f57e0af77f33` — https://github.com/Mbed-TLS/mbedtls/archive/1873d3bfc2da771672bd8e7e8f41f57e0af77f33.tar.gz

- dav1d-declared-baseline: `1.2.0` / `676a864a11af2c0522e1f992e770589543894686` — https://github.com/videolan/dav1d/archive/676a864a11af2c0522e1f992e770589543894686.tar.gz

- libxml2-declared-baseline: `v2.10.3` / `f507d167f1755b7eaea09fb1a44d29aab828b6d1` — https://github.com/GNOME/libxml2/archive/f507d167f1755b7eaea09fb1a44d29aab828b6d1.tar.gz

- freetype-declared-baseline: `VER-2-13-0` / `de8b92dd7ec634e9e2b25ef534c54a3537555c11` — https://github.com/freetype/freetype/archive/de8b92dd7ec634e9e2b25ef534c54a3537555c11.tar.gz

- fribidi-declared-baseline: `v1.0.12` / `6428d8469e536bcbb6e12c7b79ba6659371c435a` — https://github.com/fribidi/fribidi/archive/6428d8469e536bcbb6e12c7b79ba6659371c435a.tar.gz

- harfbuzz-declared-baseline: `7.2.0` / `a321c4fee56b15247c10f9aa3db7e7ccb3b8173b` — https://github.com/harfbuzz/harfbuzz/archive/a321c4fee56b15247c10f9aa3db7e7ccb3b8173b.tar.gz

- libass-declared-baseline: `0.17.1` / `e8ad72accd3a84268275a9385beb701c9284e5b3` — https://github.com/libass/libass/archive/e8ad72accd3a84268275a9385beb701c9284e5b3.tar.gz

- mpv-declared-baseline: `78d43740f52db817d98bcf24fb30a76ab6fa13ff` / `78d43740f52db817d98bcf24fb30a76ab6fa13ff` — https://github.com/mpv-player/mpv/archive/78d43740f52db817d98bcf24fb30a76ab6fa13ff.tar.gz

- mpv-windows-declared-baseline: `652a1dd` / `652a1dd90711839acdccc08004056d25514ef2d8` — https://github.com/mpv-player/mpv/archive/652a1dd90711839acdccc08004056d25514ef2d8.tar.gz

- android-producer-declared-baseline: `v1.1.7 build source evidence` / `fe8c3ac1a91c09aa6fb1deccbc833f1bafa54768` — https://github.com/media-kit/libmpv-android-video-build/archive/fe8c3ac1a91c09aa6fb1deccbc833f1bafa54768.tar.gz
