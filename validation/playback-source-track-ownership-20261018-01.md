# 源音轨切回的独立缺陷与无声原生验证

结论：确认并最小修复一条可达的选轨遗漏；尚不能将它认定为 Android B 课“选第二句却从第一句播放”的现场原因。初轮只读调查及直接原生验证后，主任务明确授权修改 Dart 执行分支并运行限定 Flutter 回归。没有构建、手机、模型或 API 操作。

## 确认的调用路径

`apps/linewise_app/lib/src/workspace/platform.dart:1106`：先前 `_audio=clean`，新投影 `audio=source=raw` 时，`trackChanged=true`，但 `source != audio` 为 false，实际 `setAudioTrack` 被跳过，仅把 `_audio` 记成 raw。

后续既有 `seek != null || changed || trackChanged || resumeAtEof` 条件仍会执行共享位置 seek。因此这条缺陷证明“选轨未执行、应用记账与 native 轨道不一致”，本身不证明 seek 被吞掉或位置回到零。模式切换没有显式 seek 也仍会因真实 `trackChanged` 执行位置恢复，不需在 Dart 新增模式位置规则。

## 实际原生证据

既有 Windows libmpv，单进程、`ao=null`、`vo=null`，实际 20.16 秒 WAV；source 与 raw 同路径，clean 为独立路径的字节相同副本。只核选轨归属，不做听感或毫秒指标验收。

目录：`target/playback-source-audio-probe-20261018-01/`。

| 动作 | 实际 aid | 实际归属 |
| --- | --- | --- |
| `audio-add clean select` | 2 | 外接 clean |
| 模拟现有分支：切回 raw/source 不发选轨命令，再 seek/Play | 2 | 仍是外接 clean，位置 4.947327 秒 |
| `aid=auto` | 2 | 仍是外接 clean |
| 从 `track-list` 取得真实非外接 audio ID，再显式 `aid=1` | 1 | 原生源轨，external=no |
| 备选：`audio-add source select` | 5 | 明确是 source URI 外轨 |
| 备选之后按现有顺序 seek 4.851 秒再 Play | 5 | source URI 外轨，位置 4.950791 秒，位于第二句 |

证据 `probe-03.json` / `run-03.log`，实际退出 **0**；`probe-02.json` / `run-02.log` 实际退出 **0**。原始 `probe.json` / `run.log` 保留实际退出 **1**：探针最初误把 loadfile 尚未完成时返回的 `aid=auto` 当原轨 ID，显式原轨候选未成立；第二轮改为读取真实 `track-list` ID 后成立。未覆盖该失败记录。

源文件 SHA256：`27aca47d1f694901c26a350ad7239bec2aeffa80bda77e73df30e542d78b03d1`；libmpv SHA256：`d5f0694b08c124e785d858d00082f3e3b158dd9138bfc48c0382bf1eb443a5fc`。

## 最小修复选择

1. 若要求回到内嵌源轨：在外接之前保存真实源 audio track ID，回源时使用 `AudioTrack(id, title, language)`，而非 `AudioTrack.auto()`。当前 media_kit 1.2.6 非 URI 分支实际设置 `aid=track.id`，本探针已验证真实 ID 可以切回。不能把尚未就绪时的 `auto`、硬编码 `1` 或任意语言的第一条轨道当作通用原轨身份；要处理源更换、原多音轨选择及无原音轨情形，因此改动范围较大。
2. 更小的现有执行路径修法：去掉内层 `source != audio` 跳过条件，对每次真实音频路径改变都执行既有 `AudioTrack.uri(audio)`，包括 audio 与 source 相同。native 实际可将源 URI 选为正确的音频，再执行已有共享位置 seek；无需新增原轨 ID 生命周期或 readiness 状态机。代价是源音频也成为一个外接轨道；它不等于“选回内嵌轨”，不能这样描述。

主任务已裁定并实际采用第二种最小执行修法：仅删除 `source != audio` 内层跳过条件，保留既有串行选择 URI、seek 共享位置与播放顺序。保留第一种作为确需内嵌音轨时的准确做法。不因该独立缺陷增加 clip 映射、双书签、自动位置钳制或固定延迟。

## 修复的旧红新绿与真实适配器对照

新增确定性回归：`test/media_kit_projection_test.dart` 中“returning from clean to source/raw selects the requested file before restoring shared position”。沿 source/raw→clean→raw 顺序，Mode 投影没有显式 seek；核实际选中 URI、pause→选轨→seek 1675→play 顺序和共享位置。

- 修复前单条实际退出 **1**：期望 `course.wav`，实际仍为 `clean.wav`。日志 `adapter-before.log`。
- 修复后四文件定向实际退出 **0**，**30 passed / 0 failed / 0 skipped**。包含 6 项 adapter、14 项 broker、7 项范围事件、3 项真实 media_kit 原生对照。日志 `adapter-after.log`。
- 真实原生测试先播完第一句至 completed/Ended，再选第二句，切连续，再切逐句显式选第二句。每个阶段同时核 `current-tracks/audio/external-filename` 精确等于请求文件 URI，且位置在 `[4.851,12.421)` 秒；这是内容范围归属检查，不是毫秒门槛。

| 对照 | 实际回执目录（上述 target 目录下） | 连续模式实际文件 | 连续模式 time-pos |
| --- | --- | --- | --- |
| WAV 源文件、独立 raw/clean | `media-kit/actual-694fb88a/` | 独立 raw.wav | 5.426239 秒 |
| WAV 源文件与 raw **同路径**，独立 clean | `media-kit/actual-1f6a7a38/` | 既有 source/raw URI | 5.393390 秒 |
| 已存 MP4 源文件、独立 raw/clean | `media-kit/actual-509d2506/` | 独立 raw.wav | 5.400000 秒 |

三组无 native error。三组 first Select/连续/再 Select 的 time-pos 分别是 `(5.156635,5.426239,5.109132)`、`(5.134439,5.393390,5.134843)`、`(5.133333,5.400000,5.133333)`，均位于第二句。WAV 类型本身不等于路径同一，前两组明确区分。

视频对照复用 `C:/Users/1/Downloads/0910[MATH2302_S2_2026_ST-s1-low.mp4`，SHA256 `a6edb5f9d89f11bf59e1d95140273d6405ba2c2bc21fa0564a7a2f152c2debae`；仓内已有短视频夹具仅 1 秒，不足第二句范围，所以没有为此重新生成视频。原生测试使用 null sinks/禁用视频输出，无可见窗口；这里验证原生轨道和课程时间位置，不宣称完整视频画面同步通过。

真实原生测试仍显式 opt-in：必须有 `LINEWISE_PLAYBACK_MPV/WAV/PROOF`；视频变体还需 `LINEWISE_PLAYBACK_VIDEO`，未配置时明确 skip。常规全套不自动加载本机原生媒体或操作硬件。

Android B 导入/准备可能生成与 source 不同的 raw/clean 文件；当前真实路径仍待下一诊断包确认。“audio-add 尚未 ready 导致 Android seek 丢失”也尚无本轮证据，不据此增加等待或宣布修复现场。
