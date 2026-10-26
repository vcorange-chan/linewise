# 文本相对思考强度（2026-10-26）

仅文字服务使用显式 `request_options` 契约；语音配置不增加字段。主处理与核对各有一个冻结 profile，分别默认 Low、Medium，用户可更改。已有任务和已保存请求不受设置调整影响；旧 None、Deepseek、PromptJson 的序列化、提示和身份保持原行为。打开设置不写入任何配置。旧 profile 未选择新版档位时，保存仍保留原选项；新建 profile 或明确选择服务预设使用新版默认。

```json
{"dialect":"relative_reasoning_v1","level":"low","mode":"prompt","json_mode":"json_object"}
```

共用 Rust `relative_reasoning` 模块只按显式冻结契约生成参数，不判断型号、不连接服务、不重试或回退。新选择的 DeepSeek、方舟预设分别默认 `deepseek`、`ark` 原生控制；OpenAI 及其余预设默认 `prompt`，Claude 默认 `prompt_only` JSON。未知型号或网关可使用相对提示；原生不适用时用户可显式切回，不会后台重发。兼容提示为两档各追加固定的简短任务约束，保留所需正文和所有输出字段，不要求返回推理过程。相对强度不保证固定 token、费用或时间，也不关闭模型思考。

| 显式 mode | Low / Medium 参数 |
| --- | --- |
| prompt | 无 thinking、reasoning_effort；只有相对任务提示 |
| openai | reasoning_effort low / medium；用户须确认模型支持 |
| deepseek | thinking enabled，reasoning_effort low / high（相对中档） |
| ark | thinking enabled，reasoning_effort low / medium；用户须确认模型支持 |

`json_mode=prompt_only` 不发 response_format，仍使用同一响应解码和严格业务校验；json_object 则保持接口 JSON 参数。不会因额度不足、参数不支持或请求失败暗换供应商/选项后再发。设置保存时的服务检查与业务使用同一 payload builder，不追加探测。联合划句、清洗、翻译仍为一个请求。

新版配置字节与相对提示/参数映射契约摘要共同绑定 provider/request identity；旧 variant 无新增摘要。Kimi、GLM、Mistral、Solar、未知型号或网关默认不发未经确认的原生参数。原生选项是用户显式选择的契约，不表示已验证账号或型号能力。

官方约束核对：[OpenAI reasoning](https://developers.openai.com/api/docs/guides/reasoning)、[DeepSeek thinking](https://api-docs.deepseek.com/guides/thinking_mode/)、[方舟深度思考](https://docs.volcengine.com/docs/ark/deep-thinking)、[Claude OpenAI 兼容表](https://platform.claude.com/docs/en/cli-sdks-libraries/libraries/openai-sdk)。Claude 兼容表明确 reasoning_effort 与 response_format 被忽略，因此不把 Messages API 的专用 thinking 配置塞入当前兼容通道。核对日期不等于真实服务验证。

DeepSeek 原生模式仅在冻结 ThirtyMinuteJointV1 或 TwentyMinuteJointStreamV1 大批次时保留 max_tokens=131072 输出额度；其它模式和普通批次不额外增加该参数。该常量也明确纳入新版契约摘要。旧 Deepseek variant 保持原额度和字节。

初始定向离线验证：providers 相对强度/预设/旧字节与身份 7/7、providers http library 严格 clippy（-D warnings）、设置页相关 widget 9/9、两个改动 Dart 文件 analyze --fatal-infos 无问题。共享 target 在运行前仅 cargo clean -p linewise-core，日志确认本独立树 core 与 providers 重新编译；不复用其它工作树的旧 core。本批不发模型请求、不重跑真实课程、不构建SDK/安装包。

预设默认与额度摘要后续：relative_reasoning 10/10 通过，含两个原生预设、ThirtyMinute 额度及非原生/普通批次负面对照；providers http library clippy -- -D warnings 通过。只失效共享 target 的 core 包后日志确认本树 core/providers 重编，无新完整缓存或外部请求。
