# 真实服务适配器

`ProviderConfig` 只保存配置引用，密钥由 `SecretResolver` 在业务调用时取得。`MemorySecrets` 供原生壳从安全存储读出后注入；`EnvSecrets` 供 headless 显式读取环境变量。初始化不读取凭据、不连接服务器、不预检余额或密钥。

`http` 为可选 feature，默认 trait 依赖闭包不含 HTTP/runtime。组合根启用后构造 `HttpRegistry`，注册 OpenAI-compatible JSON chat endpoint。四类操作按配置集中选择模型；清理与语义核对不得使用同一端点的同一模型充当独立核对。当前未实现 Azure 独有鉴权、Anthropic/Gemini 原生协议；兼容网关可以直接配置，未硬编码模型名单。

```json
{
  "profiles": [
    {"id":"work","endpoint":"https://provider.example/v1/chat/completions","model":"configured-model","credential_ref":"OMP_WORK_KEY","timeout_ms":120000},
    {"id":"verify","endpoint":"https://provider.example/v1/chat/completions","model":"independent-model","credential_ref":"OMP_VERIFY_KEY","timeout_ms":120000}
  ],
  "routes":{"group_fragments":"work","rewrite_sentence":"work","verify_equivalence":"verify","translate":"work"}
}
```

输入 JSON 须包含 `operation`：`group_fragments`、`rewrite_sentence`、`verify_equivalence`、`translate`。其他输入字段作为隔离的数据载荷交给相应提示词。返回分别是分组 `{groups: number[][]}`、core `EditScript` v2、core `EquivalenceVerdict`、`{translation: string}`。

TXT 沿用 `group_fragments` 路由，显式 `mode:"untimed_text"` 请求精确保留全部原文的 `{sentences:string[]}` 语义切片；拼接必须逐字相同，app 校验后才能交本地强制对齐。原有定时字幕仍返回索引 `groups`，两种协议由模式区分，不给无时间证据的 TXT 伪造时间。

分块后接缝沿用同一路由，`mode:"grouping_seam"` 只读两侧各 1–2 个完整句子，严格返回单字段 `{decision:"merge"|"keep"|"insufficient"}`。只决定是否删除分块边界，不返回正文/索引/时间，不修改块内其他边界；上下文不足必须明确报告，不能猜测合并。接缝原始 HTTP 响应仍交给 app 先持久化再解包解析。

长输入由共用 app 分块：每块最多 64 cues / 4096 字符 / 32KiB RawProvider 输入，含稳定父摘要与准确偏移；TXT 的前后参考上下文不得进入输出。HTTP 分组实际 messages JSON 另限 128KiB，超限发送前 NotSent，不读取密钥或发起连接。旧 version=1 请求及原件恢复门见 [GROUPING.md](../linewise-app/GROUPING.md)，不通过新分块绕过旧未知发送。

`RawProvider::send` 返回完整 wire response，app 先保存原件与摘要，然后调用 `decode_response_for(request, raw)`（默认兼容 `decode_response`）解出 message.content，再解析领域 DTO。格式损坏、拒绝、截断均在保存后拒绝；不猜测修复，不因为解包失败重新派发。当前使用非流式接口，尚未实现逐包录制。HTTP 错误仅返回脱敏六态错误，当前不提供错误响应正文存档。

每个 registry 最多四个在途请求，各请求独立 worker 和超时；不在 Flutter/Tokio 线程建立阻塞运行时。只允许 HTTPS，回环地址可 HTTP 测试；禁 URL 内凭据/查询参数及自动重定向。无自动重试：连接失败能证明未发送时 `NotSent`；429 尊重秒数及 HTTP 日期型 Retry-After；明确 4xx 为 `RejectedPermanent`；408/未知 5xx/收到响应前中断为 `Ambiguous`，禁止猜测重发。

验证：`cargo test -p linewise-providers --features http`；回环网络测试在 Windows 受限沙箱需允许本地网络。覆盖四操作路由、原件保存边界、UTF-8、无启动探测、凭据脱敏、独立模型、连接/超时/429/4xx/5xx/重定向、拒绝与截断、并发许可释放。通过本地 HTTP 契约回归不等于通过真实付费服务认证。

派发执行器另外把每次 Intent 与类型化处置追加到 SQLite migration 0004 的审计表。只有持久化的 NotSent/RateLimited 处置允许下一次用户命令重试，限流期限前不发出新请求；这不是自动重试循环。外部服务取消、未保存的内存错误、未证实未执行的 Unavailable、发送后中断均不能解锁。原始成功响应另存且校验摘要，失败解析只重读原件。旧不支持审计的外部 CheckpointRepo 包装仍可首发和读取原件，恢复时保守禁止重发。永久拒绝后的凭据更新/显式新配置版本恢复流程仍须在入口中处理，不能把永久拒绝悄悄变成自动重发。

协议依据：[Chat Completions 创建](https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create)、[JSON mode](https://developers.openai.com/api/docs/guides/structured-outputs?api-mode=chat)；2026-10-17 核对。使用 OpenAI Docs 技能核对官方协议。

取消：共享 app token 不等待长任务锁。HTTP完整响应仍先保存，取消只阻止后续工序；发送后未知结果不能重发。`RawProvider::capability` 默认 `External`，仅可信组合根的本地只读推理adapter声明 `LocalReadOnly`，UI不能通过配置声称此权限。Whisper取消在子进程wait及输出reader收束成功后，记录独立 `LocalCancelled` 证明，允许下一次明确用户命令重新运行；不复用失败job目录，不自动继续。接收完整Whisper JSON后的输入hash复核放在保存之后的 `decode_response_for`，验证失败保留原件。
