# 云端文件识别独立生产（2026-10-26）

用户确认的变化点沿用既有共用边界：ASR和文字服务商继续增加，Windows/Android/headless共用同一Rust制课流程；账号、计费、新任务队列与通用并发引擎不在本轮实现。

## 问题与边界

旧cloud pipeline只有一个由文字消费者启动的ASR预取。文字/核对/对齐变慢后，后续ASR停在已准备的少量分片，尚未识别的原稿也必须等待文字。原生Whisper的RecordedSource已经独立生产，不重复实现。

新受理的sealed cloud任务冻结独立字段`cloud_asr_scheduling_recipe=independent_sealed_deliveries_v1`。历史缺省`None`和同UUID恢复保留原值；不把调度版本塞进文本算法。业务配方、provider身份、ASR logical request、传输片路径、原件journal及既有Unknown重发规则保持原协议。

## 同一owned job中的生产与消费

生产者按现有CloudDeliverySchedule顺序切片、调用同一个AudioBatchTranscriber，并在原件持久化和原始范围校验后报告ASR进度。识别全部完成即100%，无需等待文字。不增加第二个job或SQLite表。

通道只按实际生产速度增长，最多冻结delivery_count条轻量receipt；不提前按count分配大数组。receipt只有索引、范围、LocalAsrRequest和原件hash，没有Subtitle、全文或音频。24只是4小时16k mono的例子；高采样率受既有24MB输入预算切成更多片时仍支持新调度。

消费者接receipt后必须走`replay_saved`，对照同一task/request/response证据，不获得新ASR派发权限，不再累计received或写ASR/upload阶段。字幕只在当前业务范围中重读。空传输原件保留，整空业务窗沿既有规则跳过文字模型。

## 收尾

普通成功、取消、消费失败与消费future panic都先等待生产者退出信号，再join已退出线程。当前任务的owned执行返回前不会留下发送者或允许下一任务越过。并行文字分支失败时同时发出既有取消token，再等待两分支与生产者收尾。整个owned future被外部直接丢弃才使用同步cancel/join最后兜底；这不是常规错误路径。远程已发送请求的退出仍受既有取消/超时契约限制，不承诺即时撤回。

## 验证口径

定向测试使用真实SQLite与受控离线provider：文字首批闸门关闭时ASR全部原件已落盘且100%；消费零额外ASR；取消/消费失败/panic须等真实退出；空窗/恢复/Unknown保持原件规则；新任务冻结与历史序列化不变；合法高采样率坐标支持超过24片。它们验证共享源码与离线协议，不等同新安装包或真实API验收。
