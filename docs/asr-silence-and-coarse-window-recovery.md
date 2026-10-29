# ASR静音回执与局部时间异常恢复（2026-10-29）

## 本次真实故障

本机实际运行 C:/Users/1/AppData/Local/Programs/linewise/linewise_app.exe，FileVersion/ProductVersion均为1.0.2+12。

1. 豆包录音文件极速版：0915.mp4总119:58，11/12个文件块完成到110:00；最后一块返回HTTP200、X-Api-Status-Code=20000003、`[Normal silence audio] no valid speech in audio`。旧适配器把这一正常无语音终态判成PermanentRejected，未进入已有共享空块逻辑。此前ebb709c覆盖的是正文明确为空的成功响应，不代表响应头静音码已接通。
2. 同课Whisper：09151.mp4完成29个30秒块到14:30。第29号块（从0计数，14:30–15:00）原始引擎记录含Okay?的700→700（10ms单位），以及2000→3200的末片段。原生首先因零时长输出failed_projection；Rust恢复又因末端超出30秒窗口拒绝。已存失败原件1647字节，SHA256=b41aef47005b9b33cc49a8542cdbbafb15a1c45a97a7723e77dab4dfb54c21ea。文字未丢失。异常值是引擎原始输出，不是课程偏移/毫秒换算产生；具体音频/模型/解码因素未另行重推作因果对照。

## 共用边界与修正

更多服务商、Windows/Android及Flutter/headless入口继续复用Rust执行和批次协调。服务商专有状态仅由adapter归一化，core与UI不识别豆包状态码。本次不新增队列、产品模式或收费逻辑。

- 有明确无语音终态的块是已完成且0句，游标按可信音频窗口前进。静音位于首、中、尾均适用。已有课程保留并正常关闭末批；整份输入没有任何文字时返回no_transcript，不伪造空课程。
- 豆包HTTP2xx+20000003保存一个版本化回执，包含公共状态、Logid和原始响应体base64。普通成功响应仍原字节保存。缺少结果、超时、权限/格式错误不被猜成静音。
- 旧版已保存的精确PermanentRejected公共回执可由相同adapter显式恢复。executor核对原task/request hash/attempt，先持久化恢复收条，再解码；不新增Intent、不改旧错误审计、不联网。历史body未保存时body_base64明确为null，绝不伪装成保存过原始body。默认provider不启用该能力，取消guard显式转发。未知/取消请求仍不通过该分支恢复。
- 完成的Whisper输出若原文UTF-8完整、片段顺序/身份合法，仅模型时间越出可信PCM窗口，则保留该块全文，按实际窗口保存一个end_estimated粗块，words为空，并记录asr.segment_timing_coarse_window。不是把错误的32秒时间钳成一个“精确整句”，不声称逐词/声音清洗已通过。其他块继续；后续声学对齐、粗块试听与手动调整沿用现有机制。
- 错误身份、hash不匹配、未完成结果、坏UTF-8/hex、负/逆序/重叠时间仍明确拒绝，不能凭静音或粗块恢复掩盖损坏证据。原件不覆盖，恢复不重新推理已落盘块。

## 验证边界

本轮优先覆盖真实HTTP状态→适配器回执→无凭据离线解码，以及旧回执→实际adapter→executor→持久收条→重复重开。共享批次验证包含最后一个ASR块为空，及整个末业务窗为空；Whisper验证接受粗块后游标、原件及重开一致。另以本次已保存原件和冻结计划直接重放投影，不运行模型、不写用户库。

源码检查、原件重放和安装包实际运行分别记录；未构建/安装的新修复不得说当前打开的+12已经修好。用户已经取消的豆包旧父任务不自动复活。

参考官方状态表：https://docs.volcengine.com/docs/doubao-voice/large-model-recording-file-lite-recognition-api?lang=zh
