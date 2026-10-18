# 句末暂停与播放状态验收交接

日期：2026-10-18。口径：ADR-CODEX-05 / functional_v3。此检查点仍未完成；新原生探针通过、客户端回归待主代理执行、最终两端包及人工试听待验。

## 已有证据与本轮新增

| 证据 | 已证明 | 未证明 |
| --- | --- | --- |
| `validation/windows-short-03-summary.json` | 旧 Windows 诊断入口、真实 libmpv/Rust/SQLite；3 个真实 EOF 回跳；已提交 Ended 丢一次回复后同代恢复；共享暂停且原生 pause=yes 保持整个范围；取消 AB、连续模式、1.25x | 当前默认包；5 段人工听感；实际处理差异的双轨 |
| `crates/linewise-media/android/validation/android-native-ranges-20261017-07.json` | 旧 ARM64 真机 Profile、同一范围诊断序列；3 个真实回跳、一次丢回复恢复、暂停保持、取消 AB/变速 | 当前默认 Release；新包的上述操作；5 段人工听感 |
| 本轮 `target/mpv-range-proof/20261018T100551Z-3735bfab217b/probe.json`，实际退出码 0 | 现有探针无 GUI 加载 a1 包 libmpv，H264 + 外接自然 WAV；3 个有界范围均原生 EOF=yes、pause=yes，300ms 后仍保持；真实 WASAPI 输出，源文件未变 | 当前 Dart/Rust 整条接线、句子切点、用户耳朵是否听全尾词/是否串句、Android 新执行 |

本轮探针没有修改 buffer、没有毫秒通过门。终态 audio-pts 为 null，原样保留；time-pos 只作软件诊断，既不补成 audio-pts，也不把缺值记为零。不重复旧 80/30ms、冷热/P95/环回专项。

正式汇总：`validation/playback-functional-v3-20261018-01.json`。旧两端归档保持原字节和原口径，不能升级为最终包验收。

## 已完成的源码小修

Wave6 `gpt-wave6-review-ds.md` 的 M1 属实：当前暂停 broker 已允许新代次显式暂停成功后恢复，页面仍要求立即重启。现在两处错误入口共用同一提示：“播放器暂停状态暂未确认，已阻止继续播放。请稍后重试播放，仍失败时再重启应用。”

仅改提示，不放宽暂停确认门。`invalidate()` 仍不能清除失败；未返回的原生 IO 仍须等实际返回；下一次原生 pause=yes 才恢复。GLM 固定旧源报告的永久锁存问题已被此前批次修复，本轮不重复申报。

新增两个组合控制：

- controller：旧 AB 的 Ended 已派发，随后用户暂停，旧“继续播放”回复晚到，不能覆盖暂停投影或再次作用于设备。
- broker + range gate：旧 AB 回复在途时暂停、解除旧范围、换课、再恢复；旧回复被原代次拒绝，新范围只消费一次结束。业务 AB 决策仍在共享 Rust，测试没有新增 Dart 播放算法。

既有暂停确认恢复、音轨命令在途失效、旧 open 补偿后再换源、重复 EOF、丢回复重试等控制复用已有测试，不展开笛卡尔组合。

## 主代理统一验证

不与主 SDK 窗口并行启动。建议在 `apps/linewise_app` 执行：

```text
flutter test --concurrency=1 test/native_commands_test.dart test/native_range_events_test.dart test/playback_events_test.dart
flutter analyze lib/src/workspace/native_commands.dart lib/src/workspace/controller.dart test/native_commands_test.dart test/native_range_events_test.dart test/playback_events_test.dart
```

本轮子代理仅执行 Dart format（实际 0）及既有无界面原生探针（实际 0），未执行上述 Flutter 命令。主代理记录真实退出码及输入身份后再将回归状态改为通过；完整回归已包含这些文件时不需机械重复。

## 最终两端包的最短补验

1. 明确本次安装/运行包身份，正常产品入口打开已有带音频课程。阅读稿无时间轴不能用作播放验收。
2. 逐句播放到结束、重播本句；做一次 AB 循环→边界附近暂停→稍后恢复→取消循环，核 UI 与原生暂停/EOF/当前范围相符。软件时钟不能代替人工听感。
3. 播放中切连续/逐句模式，确认换轨落实于共享边界；切句/换课时旧回复不能重新启动旧音频。raw/clean 若字节相同，只能证明路由，不能证明处理轨差异。
4. 有可播放课程后，在真实任务实际 active 时执行播放/暂停及停止任务，观察任务停止受理、底层真正退出与播放会话独立收尾；原始识别结果保留。这一项不能由本轮 broker fake 或旧 idle PSS 基线代替，由设备集成 lane 安排。
5. 按独立人工清单完成至少 5 段不同素材。以用户反馈作为听感证据，不由代理代签。

本轮未操作 Android、重装/清数据、改服务设置、启动可见 Windows GUI、运行模型或修改全局进度。Windows 可见 GUI 曾被自动审批拒绝的记录保留，本轮无界面探针是另一个已明确授权范围，不能当成绕过后已验 GUI。

## 主代理实际复验结果

原80302已经退出0：上述三份测试文件30 passed/0 failed，随后直接Dart analyze为No issues found/0。日志和验证后源码SHA已写入同名JSON。该结果仅为传输/状态组合回归；最终两端包和至少5段人工试听仍待验，不勾选整个检查点。
