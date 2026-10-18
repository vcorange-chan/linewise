# Kimi、Mistral、Solar 模型发现官方资料核对

核对日期：2026-10-18。范围为官方公开文档的只读联网核对；没有使用用户密钥，没有实际请求模型列表或聊天服务，也没有运行 SDK、模型或设备操作。本文不是三家真实账号/API 可用性验收。

## Kimi / Moonshot

| 平台 | 聊天端点 | 模型列表端点 |
| --- | --- | --- |
| 中国站 | `POST https://api.moonshot.cn/v1/chat/completions` | `GET https://api.moonshot.cn/v1/models` |
| 国际站 | `POST https://api.moonshot.ai/v1/chat/completions` | `GET https://api.moonshot.ai/v1/models` |

认证为 `Authorization: Bearer <MOONSHOT_API_KEY>`。中国站 `platform.kimi.com` 与国际站 `platform.kimi.ai` 的 Key **不可混用**；列表认证失败不能通过自动换地区端点解决。Kimi Code 会员的专用 Key／端点也不能直接当开放平台凭据使用。

列表响应为对象：`object: "list"`、`data: [...]`。每项包含 `id`、`object`、`created`、`owned_by`，并声明 `context_length`、`supports_image_in`、`supports_video_in`、`supports_reasoning`。界面提交业务请求应使用返回的实际 `id`，不能用显示名称替代。

模型列表和能力会随平台更新；聊天请求的 404 也可能表示当前账号无权限，列表可读不能代替实际业务成功。401 应检查 Key 与地区平台是否一致，不输出凭据。

官方来源：

- [中国站：列出模型](https://platform.kimi.com/docs/api/list-models)（中国站 URL、认证、字段及跨平台 Key 限制）。
- [国际站：List Models](https://platform.kimi.ai/docs/api/list-models)（国际站 URL、完整响应字段）。
- [国际站：Chat Completions API](https://platform.kimi.ai/docs/api/chat)（`/v1/chat/completions`、Bearer 认证及聊天响应）。
- [Kimi 官方支持说明](https://forum.moonshot.ai/t/how-to-configure-kimi-k2-5-in-zed-editor/199)（开放平台与 Kimi Code 专用 Key／端点的区别）。

## Mistral

- 聊天：`POST https://api.mistral.ai/v1/chat/completions`。
- 模型发现：`GET https://api.mistral.ai/v1/models`。
- 认证：`Authorization: Bearer <MISTRAL_API_KEY>`。

正式列表 schema 为 `object: "list"` 与 `data: BaseModelCard | FTModelCard[]`；模型卡包含 `id`、`capabilities` 等信息。模型记录可包含 `max_context_length`、`aliases`、`archived`。列表是当前用户可见的模型，不是所有模型都适用于聊天。

本轮聊天模型选择须排除 `capabilities.completion_chat == false` 的记录，以及 `archived == true` 的记录；不能把 FIM、分类等专用模型全部当聊天模型。能力字段缺失不等于已经证明支持聊天。使用模型 `id`，不要把别名列表或描述字段当成唯一模型 ID。

官方页面存在一个展示不一致：List Models 的正式响应字段为 `object/data`，同页示例却展示裸模型数组。本次没有实际账号请求来补证这一点；不得把页面示例视为已实测响应。模型列表、认证可用和实际整理／翻译成功仍是不同的证据。

官方来源：

- [Models API](https://docs.mistral.ai/api/endpoint/models)（GET URL、Bearer、正式响应 schema、能力及归档字段）。
- [Chat API](https://docs.mistral.ai/api)（聊天 URL、认证及 `model` 参数）。

## Upstage Solar

- 当前聊天端点：`POST https://api.upstage.ai/v1/chat/completions`。
- 认证：`Authorization: Bearer <UPSTAGE_API_KEY>`。
- 当前官方 API reference 和完整文档索引中**未找到公开的 GET 模型列表接口**。这表示本次没有确认其正式支持，不能据“OpenAI 兼容”自行断言 `GET /v1/models` 的存在或响应 shape。

本轮仅使用以下两项官方参考预设：

| 模型 ID | 来源性质 |
| --- | --- |
| `solar-pro4` | 官方文档中的聊天模型别名，非账号实时模型列表 |
| `solar-mini4` | 官方文档中的聊天模型别名，非账号实时模型列表 |

这些选项应明确标为**官方参考预设，不是实时获取**。它们不证明用户账号权限、余额或该次请求能够成功；别名指向的固定版本也可能更新。保留手工填写实际模型 ID 的能力，不把预设刷新伪装成服务返回。

旧官方 2024 示例仍可见 `/v1/solar/chat/completions`，但当前文档使用 `/v1` 基址；新接入应依据当前 reference，不能把旧路径自动套入新默认，也不能无提示改写用户已保存的端点。

官方来源：

- [Chat Completions API](https://console.upstage.ai/api/chat)（当前 URL、Bearer 及模型参数）。
- [API Quickstart](https://console.upstage.ai/docs/capabilities/generate/chat)（`solar-pro4`、`solar-mini4` 别名、固定版本及更新边界）。
- [完整官方文档索引](https://console.upstage.ai/llms.txt)与[模型目录](https://console.upstage.ai/docs/models)（本次未找到公开列表 API 的检查范围）。
- [2024 Solar Pro Preview 官方文章](https://www.upstage.ai/products/solar-pro-preview)（旧 `/v1/solar` 示例的历史出处，不作为当前默认端点依据）。

## 证据边界

Kimi 与 Mistral 可以依据已公开的模型列表协议实现账号请求；Solar 当前只确认官方参考预设。三家均未在本次使用真实账号发请求，未采集用户文稿、服务配置或密钥。列表获取不应被表述为整理、翻译、独立核对或整课流程已验收。
