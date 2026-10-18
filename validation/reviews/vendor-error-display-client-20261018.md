# 错误字段到客户端展示的接线复核

日期：2026-10-18。依据用户已确认的父目录 `vendor-errors-merged.md` §3，仅检查代码字段流转；未重新核厂商契约、联网或调用 API。主代理的固定 a21fe3e 构建与本轮主目录后补源码分开，以下修正尚未进入该包。

## 已接通的路径

| 路径 | 静态结论 |
| --- | --- |
| `ProviderFailureDetails` → `ProviderFailure` → `AppError::ProviderDetailed` → `processing_queue::app_failure` → `JobFailure.details` | 已保留 HTTP 状态、原业务码、公开原因和可选 request_id，重试类别与展示详情分开 |
| 队列存储 → `ProcessingJobSummary.failure` → `processing_api::view` | failure 原样投影，不在传输层解析厂商错误正文 |
| FFI `workspace_command` / headless `queue_snapshot`、`queue_get` → Flutter Map | 两入口都使用同一个共享投影，不需重建并行错误规则 |
| `ProgressPage` 服务返回卡 | 已展示 HTTP、vendor_code、SelectableText 原因及可选服务请求编号；无详情时不伪造供应商响应 |
| `RealtimeAsrEvent` → FFI `dictation_events` / headless 同名方法 | 都直接 serde 共享事件；本轮增加可选字段后无需改生成桥或复制第二套 DTO |

## 本轮已补的真实缺口（待统一运行回归）

实时听写此前 `Failed {code,message}` 无法携带独立状态或 request_id：HTTP 握手有业务码时 HTTP 状态被丢弃，WS 消息类型与业务码混在 fallback，Close 帧原因/关闭码也丢失。

本轮仅改 realtime 模块和答题展示：

- 保留 code/message；增加可选 `http_status`、`ws_message_type`、`ws_close_code`、`request_id`，`serde(default, skip_none)`。旧事件 JSON 可按原字节往返，没有事实的字段继续缺省，不造 0/101。
- HTTP 只传实际握手状态；WS 消息类型与 Close 码用不同名称；数字业务码转原字符串。请求编号从真实响应头/正文取，原因及编号沿用当前密钥脱敏。
- Flutter 只显示上述字段；旧 code/message 仍显示原格式。错误后保留已输入答案，沿原有停止/收尾路径，不自动重连或重放音频。
- 新/扩展受控回归：HTTP429 + 编号、WS 类型/原码、数字业务码、关闭码与原因、脱敏、旧 JSON 无新增字段；widget 核 HTTP/编号、WS 类型、Close、旧字段及输入不丢。仅格式与 diff 检查通过，未运行 Cargo/Flutter/SDK。

## 接线状态与明确限制

1. **文件 WS 状态标签（客户端源码已接，联合回归待执行）**：先前 `ProviderFailureDetails.http_status: u16` 只能表达 HTTP，WS 错误帧借用 101 会显示成“HTTP 101”。共享 DTO 的可选 HTTP 与独立 `ws_message_type` 由 adapter owner 按 root 授权负责；本轮客户端只按实际存在的字段显示“HTTP …”或“WS 消息：…”，不从业务码猜协议，不造 0/101。新增一项进度页 widget 控制同时核 HTTP/WS、原码原因、可选编号及不触发请求；尚未运行。
2. **旧同步入口返回值只有简化错误，保留现状**：`processing_api::result_bytes` 对失败只返回 `Ambiguous: task` 或 `processing requires attention: code`，FFI `queued` 和 headless `legacy` 都沿用；详情仍保存在队列。需要检查原任务时，已有公开查询为 `queue_get: {request_id: 原请求UUID}`，从 `failure.details` 读取。按 root 本轮范围不改 wire、不自动追加查询、不为拿详情重发任务。
3. **撤回最初对外层 to_string 的根因判断**：两个文件入口确实将最终 AppError 转字符串，但进一步沿 `app/text_import.rs::process_text_with_alignment_policy` 核对，外部语义分句失败通常已按既定策略保存为成功阅读稿 `SegmentationFailed`，不会以 ProviderDetailed 到达上述末尾。单改外层 typed 包装不能补回该原因，还可能改变本地 native failure 的分类，因此不实施。成功阅读稿目前没有结构化供应商 warning 详情，这是错误展示验收的明确范围限制；保留既有成功/失败终态，不为显示要求改成失败或重发任务。若以后要求该阅读降级也携带原供应商原因，另明确 warning 元数据边界。
4. **云错误旁的本地专属提示（源码已修，待回归）**：`ProcessingJobsPanel` 的 ASR 名称改为“语音识别”，失败提示改为“请检查音频、识别服务或本地引擎配置”。复用相同阶段标签，不新增页面服务商分支；上述 widget 控制同时覆盖。

Ambiguous 的共享分类与“继续原任务只核对已有结果”提示保持；本轮没有改重试许可、请求 UUID、恢复、上传提示或费用逻辑。未读取密钥、运行构建/设备/识别/真实请求、修改产品文档或全局进度。
