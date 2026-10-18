# 当前播放功能验收入口

日期：2026-10-19。本轮云制课主链优先；本机模型/离线留下一版，不作为以下播放验收前提。复用 ADR-CODEX-05 功能口径及 ADR-CODEX-10 同流模式裁定，不新增算法、毫秒门槛或模型试验。

## 已实际执行的当前客户端控制

`validation/native-runtime-full-client-20261019-01.json`（已提交 00eb050）对应完整测试 229 通过、0 失败、32 环境跳过。按该轮机器事件的 suite/testID 逐项核对，其中：

| 文件 | 实际通过 | 跳过 | 作用 |
| --- | ---: | ---: | --- |
| `apps/linewise_app/test/media_kit_projection_test.dart` | 9 | 0 | 同 clean 流、模式保位置/播放态、仅更新 end；EOF 后恢复；晚 Clock 不重播；暂停续播保持位置 |
| `apps/linewise_app/test/native_commands_test.dart` | 14 | 0 | 原生命令串行；晚 Play 补偿；旧 audio-add/seek/换课结果隔离；实际暂停确认 |
| `apps/linewise_app/test/native_range_events_test.dart` | 7 | 0 | EOF/AB 一次性交付、旧回复不能清新代或重启新任务 |
| `apps/linewise_app/test/media_kit_native_mode_test.dart` | 0 | 4 | 真实 media_kit/libmpv 需显式环境，不能将本轮 skip 算通过 |

30 项是上述 229 项里的子集，不能再加进总数。没有为准备本任务重跑 Flutter/Cargo/播放器。

## 最窄可复用命令

仅在 root 分配验证窗口后运行。确定性 Flutter 控制的工作目录为 `apps/linewise_app`：

```powershell
& 'C:/Users/1/flutter-sdk/bin/flutter.bat' test --no-pub --concurrency=1 --reporter expanded test/media_kit_projection_test.dart test/native_commands_test.dart test/native_range_events_test.dart
```

共享 Rust 规则的工作目录为仓库根，按需要单独选择，不为播放重复全 workspace 或启动模型：

```powershell
cargo test -p linewise-core --test playback_modes --offline
cargo test -p linewise-app --lib playback::tests --offline
```

Core 的三个现有控制：`mode_is_immediate_and_keeps_position_play_state_and_explicit_ab`、`continuous_follows_the_current_sentence_then_intensive_stops_at_its_end`、`old_pending_bookmark_restores_latest_intent_without_a_deferred_switch`。

App 的三个现有控制：`playing_mode_changes_only_the_end_on_one_clean_stream_and_text`、`continuous_play_after_intensive_eof_keeps_b_and_the_gap_instead_of_replaying_a`、`neither_mode_falls_back_to_raw_when_clean_audio_is_not_ready`。它们验证真实共享规则和投影；Flutter 替身控制不替代这层。

## 真实播放器同 clean 流控制

现有入口是 `apps/linewise_app/test/media_kit_native_mode_test.dart` 中名称含 `(same_clean_stream)` 的一项。它使用真实 media_kit/libmpv，`NativePlayer.test=true` 设置空音视频输出，无可见窗口；投影输入为明确 fixture，不能称为整套 Rust-live 或 Android 实机通过。

只在专用验证进程中设置以下环境，避免污染随后普通全量测试：

```powershell
$env:LINEWISE_PLAYBACK_MPV = '<本轮解包产物中的 libmpv-2.dll 绝对路径>'
$env:LINEWISE_PLAYBACK_WAV = 'C:/Users/1/Documents/OMP/zhuju-step/target/android-real-api-short-media-20261018-01/OMP-course-short.wav'
$env:LINEWISE_PLAYBACK_PROOF = '<新的独立证据目录>'
Set-Location 'C:/Users/1/Documents/OMP/zhuju-step/apps/linewise_app'
& 'C:/Users/1/flutter-sdk/bin/flutter.bat' test --no-pub --concurrency=1 --reporter expanded test/media_kit_native_mode_test.dart --plain-name '(same_clean_stream)'
```

该 WAV 已只读确认仍存在（645198 字节，历史 SHA256 `27aca47d1f694901c26a350ad7239bec2aeffa80bda77e73df30e542d78b03d1`）；执行前与实际包 DLL 一起重新记录摘要。本任务未重新读取/哈希其音频载荷，也未运行播放。上轮可用库在 `target/geek-client-source-01/apps/linewise_app/build/windows/x64/runner/Release/libmpv-2.dll`，不能用这个旧路径自动声称新包验证。

现有同流夹具已经包含：

1. `source_path=null`，两模式始终同一个 clean 文件；先句 1 自然 EOF/keep-open，再显式选句 2。
2. 句 2 暂停→连续→Play→暂停→逐句→Play，不额外 Select；保留共享绝对位置。
3. 播放中两次 Mode 变化只改变 end，没有额外 open、audio-track、seek、pause 或 play。
4. 逐句到 B 后切连续，按 Rust 明确的 seek=B 继续；不回 A/课程 0；随后再切逐句仍能自然结束。
5. 核对真实选中音轨的文件归属、time-pos、pause/EOF、open/track 调用及产生的 `probe.json`。位置区间仅证明在相应句/课程范围，不作为扬声器静音精度测量。

如需旧轨选择的对照，原文件另外三项 `external_wav`、`source_equals_raw`、`video_source` 原样保留；视频项另需 `LINEWISE_PLAYBACK_VIDEO`。本轮主裁定优先同 clean 流，不必重复所有旧换轨矩阵。

## 证据边界及新包实际播放

- 历史真实 host 四变体已验收在 `validation/playback-same-stream-regression-20261019-01.json`；共享规则历史红绿在 `validation/playback-single-stream-policy-20261019-01.json`。它们不自动升级为当前新包/Android通过。
- 新包需由 root 安排普通界面操作：显式选句 2；暂停续播；paused Mode 往返后 Play；playing Mode 往返及逐句句末停止。Rust 决定位置/句末，Dart 只传输和显示。
- 听感仍由用户确认“不截词、不串句、无自行重播”；没有代签人工试听，现有五段人工清单继续保留。
- 不运行旧 `engine_boundary_v2` 毫秒门、环回门、raw-logit 数值比较或任何本地识别/对齐模型来决定这次播放功能是否通过。
