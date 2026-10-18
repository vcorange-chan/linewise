# 火山方舟 / GLM 官方参考模型核对

核对日期：2026-10-18。仅阅读官方文档，未使用用户密钥、查询账号、试发推理或操作设备。

这些 ID 可作为共用模型目录的静态兜底，UI 必须标明 **“官方参考模型（未验证本账号权限）”**。它们不是服务返回的账号可用模型列表，也不证明余额、权限、配额或本应用分组质量已通过。

| 服务 | 精确 model ID | 官方 Chat 证据 |
| --- | --- | --- |
| 火山方舟 | `doubao-seed-2-1-pro-260915` | [上下文管理](https://docs.volcengine.com/docs/ark/context-management?lang=en)：Chat API 的 curl 请求及 `client.chat.completions.create` 示例均使用该 ID。 |
| 火山方舟 | `doubao-seed-2-0-lite-260215` | [上下文管理](https://docs.volcengine.com/docs/ark/context-management?lang=en)：“工具调用场景 / Chat API”示例向 `/api/v3/chat/completions` 提交该 ID。 |
| GLM 国内标准 API | `glm-5.3` | [API 快速开始](https://docs.bigmodel.cn/cn/api/introduction)：curl 向 `/api/paas/v4/chat/completions` 提交该 ID。 |
| GLM 国内标准 API | `glm-5.2` | [OpenAI API 兼容](https://docs.bigmodel.cn/cn/guide/develop/openai/introduction)：“推理（thinking）”示例使用标准 base URL 与 `client.chat.completions.create`。 |

## 端点、认证与方舟 EP

- 方舟聊天端点：`POST https://ark.cn-beijing.volces.com/api/v3/chat/completions`，`Authorization: Bearer <ARK_API_KEY>`；见[官方鉴权说明](https://docs.volcengine.com/docs/ark/base-url-and-authentication?lang=en)。
- 方舟上述 ID 是基础模型 ID，可以走预置推理接入点直接调用；自建接入点则填写用户自己的 Endpoint ID（`ep-*`），不能把任意 EP 当作公共参考值。保留手填 EP；见[官方在线推理说明](https://docs.volcengine.com/docs/ark/online-inference-standard?lang=en)。
- GLM 标准聊天端点：`POST https://open.bigmodel.cn/api/paas/v4/chat/completions`，`Authorization: Bearer <API_KEY>`。个人 Coding、团队 Coding、标准 API 的新 Key 分开管理且互不通用；这份目录不把 Coding Key 或海外 Z.ai Key 当作国内标准 API Key。见[官方 API 指引](https://docs.bigmodel.cn/cn/api/introduction)。

## 在线列表的实现边界

本轮没有查到足以确认“使用同一推理 Key 获取模型列表”的两家官方公开契约。因此这两家的在线目录能力暂标记不支持，**不拼接或请求未经确认的 `/models`**；这不等于断言服务永远没有此接口。后续取得官方契约可由共用 Rust 目录实现补齐，Flutter 不复制服务商判断。

方舟管控面 `ListEndpoints` / 基础模型管理采用 AK/SK 签名，不属于本次推理 Bearer Key 列表功能，不能用它冒充账号在线模型列表；见[官方数据面与管控面鉴权区分](https://docs.volcengine.com/docs/ark/base-url-and-authentication?lang=en)。GLM [完整文档索引](https://docs.bigmodel.cn/llms.txt)与[OpenAI 兼容说明](https://docs.bigmodel.cn/cn/guide/develop/openai/introduction)也不能单独证明支持所有 OpenAI 端点。

验收口径：官方参考项与实际服务返回项应保留不同来源；用户选择参考项只填写 model ID，不生成“已验证账号可用”的成功状态。本文没有实际网络目录或推理成功证据。
