# 原生范围路径功能复核

2026-10-18；只读基于 `8b81321`。未修改播放器、运行测试/构建或模型。现行门为 functional_v3：不截尾词、不串句、状态一致，及至少五段不同素材的真机人工试听；不恢复已撤回的毫秒/环回门。

## 当前可复用

- `platform.dart:394` 的 `nativeRanges` 默认 false；`createLocalWorkspace:291` 未覆盖。因此产品默认没有执行 `end=` / `keep-open`，仅显式诊断启用。
- `platform.dart:566–582` 已经在暂停后、play 前写 `keep-open=yes` 和 Rust 下发的 `play_until_ms`。换源、范围变化会重写范围。
- `native_commands.dart:44–74` 的 epoch 检查、串行命令和旧命令完成后的补偿暂停可继续使用。现有 native_commands/playback_events 测试覆盖旧 play、换轨和旧 EOF 观察被新代次隔离。
- Rust `playback.rs:379–394` 核验 generation 和原范围；AB 的 seek=A、精听暂停、连续播放保留间隙均已有共享实现及 `bootstrap/tests/playback_ranges.rs` 回归。平台没有配置另一套 mpv AB 循环，保持 Rust 为决策者。

## 默认启用前的两个 P1

### 1. Clock 与 EOF 抢同一个 AB 边界，可能丢 seek

位置：`platform.dart:635–657`、`controller.dart:676–695`、Rust `playback.rs:371–394`、`platform.dart:595–603`。

受控时序：

1. 原范围代次 G，AB=[A,B]；Clock(B) 已进入 Rust，返回 seek=A/G+1，但回复延迟。
2. 同 G 的 Ended 到达；Controller 为它推进自己的 epoch，因此延迟的 Clock 回复被丢弃。
3. Rust 把旧 G 的 Ended 视为重复，只返回当前 G+1、position=A、seek=None（现有 Rust 回归明确断言重复 EOF 的 seek=None）。
4. 设备收到 G+1 会暂停/rearm，但 source/audio 未变且 seek=None，`platform.dart:596` 不执行 seek；之后可能从原生 B/EOF 状态 play，丢掉这一次回到 A 的动作。

最小修复：nativeRanges 启用时，已发范围的末边界只交 EOF 处理；Clock 不向共享状态提交 `position >= play_until_ms` 的边界动作。连续播放在最终范围之前仍正常报告时钟、更新当前句。不要同时增设 mpv 自循环或第二个 Dart AB 状态机。

### 2. EOF 回交失败会永久消费唯一通知

位置：`platform.dart:695–704`。

`_armed=null` 先于 `await onEvent(Ended)`。若 FFI/查询失败，catch 仅通知错误；Controller 的 playing 可能仍为 true，而后续 `_tick` 因 `_armed==null` 不再报告时钟或 EOF。原生已停、界面却仍播放，直至另一次显式操作。

最小修复：把“已观察 EOF”和“共享状态确认完成”分开。保留同 binding 的待确认完成，确认后才消费；失败可先明确暂停/失效并阻止继续，重新同步后再播放。不能仅无限重试旧 Ended：若 Rust 已执行 AB 但回复丢失，重复 Ended 只返回 seek=None，需实际同步最新 position 后才允许重开范围。新代次/换课须清掉旧 pending，不能清掉新范围。

## 最小实施/测试顺序

1. 先修上述末边界单一来源与 EOF 待确认/失败收口；复用现有命令 broker。给实际范围事件处理提取小的可注入读写边界，测试生产处理路径，不只复写命令序列。
2. 受控测试：Clock(B) 先提交、EOF 回复先返回；仅一次 AB 决策、实际 seek(A) 先于 play。再测 EOF 重复/stream+poll 同时到达、回交失败、已提交但丢回复后重新同步。
3. 受控测试：暂停/Select/换课/换轨分别发生在 end 写入、seek、play 尚未完成时；旧代不得继续 seek/play 或消费新代 EOF；已有暂停补偿测试保留。
4. 原生短流程：精听逐句暂停/重播、AB 至少两次、取消 AB 后完整范围恢复、连续模式句间空隙、句末落实换轨、最后一句 EOF、启动即结束的短片。核对实际 pause/end/seek 顺序与共享状态，无需毫秒统计。
5. 完成后在产品装配明确启用默认范围（或修改构造器默认）；同步诊断报告中的“nativeRanges remains off”，避免开关已变、证据口径仍旧。按 functional_v3 完成 Windows/Android 真机不少于五段素材人工试听；当前 ASR/HTTP 短链通过不能代替此项。

复核更正：首次搜索误判产品没有 AB 控件。`lib/src/pages/study_page.dart:140` 起已有“循环本句”和“取消循环”，分别发送当前句 start/end 的 `loop` intent 与 null 边界；不列为缺失项。上述两个范围事件 P1 仍成立，后续验证应覆盖这两个现有按钮。
