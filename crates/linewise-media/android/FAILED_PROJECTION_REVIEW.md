# Android 坏句段原件保全：窄范围只读评审

日期：2026-10-18。初版评审方案及主机验证记录在下文保留。
后续已按固定源 `2cf8eb6` 在独立目录构建两 ABI JNI，六源身份、导出接口及 16 KiB
检查通过，见 `validation/jni-failed-projection-build-20261018-01.json`。
新 APK 正在单独构建，尚未安装或再次推理；这不证明坏窗口已在真实 App 保存成功，
也不证明 Android 四小时制课已完成。历史段落的“尚未”仅表示各自记录时点。

## 已确认的事实与本次范围

`validation/release-window-component-20261018-01.json` 记录唯一一次独立
fresh-context 窗 94 复现：模型与原 App 的 480000 帧 PCM payload 均已匹配；
engine status=0，但句段 1 的原始 `t0=t1=700`（10ms 刻度），正文非空 10 字节、
UTF-8 合法。原适配器抛出 `invalid_segment_evidence`，没有生成响应。
它证明相同输入存在此拒收条件，不能证明原长任务现场的全部原因。

目标仅为：推理已经完整返回时，坏句段的原文字节及原始时间刻度不能在字幕校验前
丢失；坏句段仍不构成合法字幕，任务仍应 NeedsManual。原 Task7 不 Resume，
已有 94 个 accepted 块不重写、不重新解释为新配方的块。

不保存模型/解码器状态，不保存全 token 列表、浮点位、推理内部张量；不删非空零宽句段，
不拉长/钳制时间，不通过返回空 `segments` 冒充静音，不增加自动重试或新查询接口。

## 最小建议：只在坏投影路径生成独立原件

1. 保留 `native_session.hpp` 的正常投影及成功响应序列化。合法响应不增加字段、
   不变字段顺序/字节表达，不改变现有 words 降级规则。已存在的正常 runtime 数值仍
   按原逻辑产生；跨两次真实推理的 RSS 本来可能不同，不能称实时结果天然逐字节相同。
2. 将当前明确的句段投影错误改为专有的内部异常类型，仍保持原消息；仅 session
   的 `next()` 捕获此类型。不能捕获任意 `std::exception` 后一律认作完成。
   `whisper_full` 非零返回、abort 实际被观察、读取/内存/序列化错误仍走原失败边界。
3. 在原 context 尚未进行下次调用时，仅重读本次引擎返回的全部句段：原序号、
   原 `t0/t1` 有符号整数（10ms ticks）、原正文全部字节。正文统一 base64，避免坏
   UTF-8 让 JSON 本身无法先落盘；不先执行 `min(duration)`、偏移或其他修复。
   这些是坏投影的返回证据，不是“完整引擎状态快照”。无需采集 tokens 或 probability。
4. 此分支返回一种单独版本化的、JSON 可封装的 `failed_projection` 原件，例：

   ```json
   {"language":"en","runtime":{"complete":true},"failed_projection":{"version":1,"code":"invalid_segment_evidence","engine_segments":[{"index":1,"t0_10ms":700,"t1_10ms":700,"text_bytes_base64":"..."}]}}
   ```

   示例只展示一个条目；实际必须保存该次返回的全部句段。没有顶层 `segments`。
   `runtime.complete=true` 仅表示本窗口引擎完整返回且未实际 abort，不代表字幕有效。
   JSON 内不塞异常原文、路径或服务凭据。base64 保存字节，不是替换正文。
5. 使用现有 ByteArray → Kotlin onRaw → v2 单文件 envelope → no-replace/fsync
   → Rust raw journal 路径；不能另建一个先后发布的 sidecar 依赖。`response_sha256`
   继续绑定内嵌响应的确切 UTF-8 JSON 字节，外层版本 2/执行 key/window 不需变。
   原件过消费限额的规则不变：文件先保全，不能提前丢弃。不能承诺分配失败时也一定
   能生成完整原件；此时如实失败，绝不能签不存在的 artifact。
6. 保持该 session 的坏调用不可继续；即使 next 返回了诊断原件，也不是 cursor ACK。
   Kotlin 的 published 仅表示文件发布，随后 Rust 校验失败应关闭 session，不能自动
   推下一窗。旧 legacy whole-task 入口原失败语义保持；本建议不顺带改造它的失败原件格式。

## 与当前 Kotlin / Rust 路径的兼容核对

| 真实入口 | 当前代码行为 | 对建议的影响 |
| --- | --- | --- |
| `NativeChunkCoordinator.kt:123` | onRaw 先 publish，再检查 16MiB | 原件先到文件；不需 Kotlin 理解 failed_projection |
| `NativeChunkEnvelope.kt:10` | 仅拼 v2 传输信封及 response SHA，响应不 parse/重排 | 新坏响应只需是合法 JSON；不改平台业务边界 |
| `asr_chunks.rs:180` / `parse_wire:418` | read_final 只核结构、执行身份与 checksum | 无顶层 segments 的 response 仍可进入原件保全 |
| `asr_chunks.rs:254` | preserve_raw 后才 accept_saved | 坏响应先保存在 DB；不是仅靠日志留下失败 |
| `asr_chunks.rs:464` | validate_wire 缺 segments 明确拒绝 | 不绕过既有严格字幕校验，accepted/cursor 不推进 |
| `asr_chunk_stage.rs:277` | 当前窗 preserve_and_accept 成功后才循环 next | 坏响应不派下一块；已有 close/退出证明仍独立执行 |

目前 core/存储不需为该坏响应放宽字幕规则。可单独增加更精确的展示 code，但不是
本修复的依赖；既有 generic NeedsManual 仍是诚实结果。close、watcher join、晚取消保全
及 Rust stop authority 都不由 failed_projection/runtime/异常消息推断。

## 真实 recipe / 身份绑定，不能只称“纯诊断不变”

`linewise-ffi/src/android_audio_platform.rs:66` 将以下六个文件的**实际字节 SHA**按固定
数组顺序纳入 recipe：

1. `local_whisper.cpp`
2. `native_session.hpp`
3. `native_response.hpp`
4. `native_publish.hpp`
5. Android `CMakeLists.txt`
6. Android `build_whisper.py`

外层还绑定完整 upstream pin
`d1be6fde11ac6e0407606b4e42fe72d34add8037`、`independent-original-pcm30s-v1`
标签及显式无 overlay。JNI 发布工具 `release_support.py:30` 独立按相对路径 map 校验
同六输入，并绑定 pin、overlay 与实际 SO hash；map 顺序不等于上述 recipe 数组顺序，
不能用 map 的序列化替代现有 recipe 算法。

- 修改此坏投影分支会改 `native_session.hpp` 或 `local_whisper.cpp` 字节，所以现算法
  **必然产生新 recipe**，即使合法输出完全没变。必须真实重建两个 ABI、生成新 proof，
  通过 APK source/SO 守门；不补写旧 SO 证明，不冻结旧 recipe 去容纳新实现。
- 新坏响应有自己的 `failed_projection.version=1`。它不是 cue 语义升级，不需修改
  `AsrChunkPlan.version=1` 或 v2 传输信封，也不能利用“不改版本”隐瞒新源码身份。
- 单纯外部日志/离线探针、文档和未修改投影的验证程序不改变字幕、LLM 请求语义。
  **但若把日志或注释加进这六个文件，当前按字节绑定仍会改变 recipe。** 没有自动
  豁免“纯诊断”的机制。本建议也不往合法响应增添诊断字段，否则其旧响应字节会变化。
- Kotlin 传输/日志当前不在这六输入内；这不代表其改协议可无版本。若改变信封、取消
  或停止语义，仍需独立契约/验收。本建议复用已有路径，不改这些字段。

`native_audio.rs:376` 将 model_path 与 recipe hash 组合为 ASR provider identity；
`audio_import.rs:73` 又将它纳入导入 fingerprint。新 recipe 因而确实会影响 ASR/
导入身份，不能宣称所有请求身份都不变。

LLM 分组身份是另一层：`App::group_and_store` 只将经过验证、线性化后的 Subtitle
交给 `grouping::group_cues`；其旧请求固定 operation/version/language/cues 字节，
task ID 是 LLM provider identity 与该请求 SHA 的组合。合法 Subtitle 与 LLM provider
均不变时，LLM 请求/任务 ID 应完全不变；新坏响应不能进入此步骤。需要固定合法 fixture
作精确字节回归，不能仅凭“字段没改”宣布通过。

## 旧 94 块：可读不等于可以在新配方下继续

- `AsrChunkPlan` 将 source PCM/model/recipe/language/帧格式/chunk/context policy
  和请求身份一起生成 plan ID；`ChunkedAsrProvider::run:166` 精确拒绝 `saved.plan != plan`。
  新 recipe 不能接着旧 plan 的第 94 窗推理，不能自动复制已接受 prefix 至新 plan。
- 旧 journal/checksum/已接受块可以用其保存的旧 plan 原样只读核验；正常旧 response
  仍按现有 parser 解包，不给历史原件补字段。
- `LazyNativeAsr::continue_local_chunks` 的完整旧 manifest 有独立的 saved-only 解包
  分支，且仍要求原 stage 全部 Stopped。但 Task7 没有 manifest，不能套用这条完成重放。
  上游 fingerprint/provider 身份门也必须正常通过，不能承诺升级后同 UUID 一定继续。
- 本方案不提供旧 Task7 迁移或修复；它保留 NeedsManual 与原 94 块。新推理只能在身份
  明确、用户/共享流程允许的新任务中验证，不能借此方案偷派旧窗或删除原记录。

## 后续最小验证清单（尚未执行）

受控 fake engine 覆盖：合法响应字节不变；同合法 Subtitle 的 LLM 请求/ID 不变；
非空零宽/负 tick/越界/坏 UTF-8 的全部句段字节和 tick 被保存；Rust raw 已落 DB 但
accepted=false/cursor 不动/没有下一窗；晚取消不丢原件；真实 close/unknown cleanup
边界不变；旧 recipe 恢复被拒且历史原件不改。无需再跑模型来验证这批保存顺序。

## 本批窄实现与实际验证

仅修改已被身份绑定的 `native_response.hpp`、`native_session.hpp`，没有新增生产头，
无需漏项式扩成第七个 source 输入。专有 `SegmentProjectionFailure` 仍继承
`std::runtime_error` 并保持旧消息；仅 session 捕获它。实际原文编码选用 **hex**
`text_bytes_hex`，不使用前述示例中的 base64。坏分支保存全部原返回句段的序号/有符号
原 ticks/正文全部字节，无 tokens/概率/模型状态；顶层无 segments，调用后 session
仍 failed_call，不改 expected_start，只能 close。

`verify_failed_projection.py` 在主机用相同受控 engine/Wave/RSS 分别编译 Git
`94b39f5` 的旧 header 和本批 header，直接比较真实代码生成的 JSON 字节。
session 首/末合法块、legacy 合法整课及既有 partial 四份响应均逐字节相同。
legacy transcribe、quote、UTF8 函数从未改动的真实 TU 原样提取，未手写响应替代旧实现。
9 项受控 case 覆盖 codec NUL/ff 字节、非空零宽、坏 UTF8、失败之后的负 tick/越界尾段
全部保留、晚取消原件、后续 next 拒绝、引擎非零/实际 abort 仍失败及正常 close。
这不是模型识别验证；另外只编译了实际完整适配器的 aarch64 目标文件，不是新 SO。

Kotlin 只增加测试：实际 coordinator 的 onRaw 发布回调和 v2 encoder 保留坏响应字节，
受控主机文件 fsync/readback 相同、response SHA 相同、重复调用不再执行。该文件 sink
不是 Android renameat2/设备 fixture。真实 SQLite 单独测试证明 raw 先保存，现有
`missing ASR segments` 严格拒收，accepted=0、cursor 不动；重开仍拒收，替换 raw
失败且原件不变、不能生成 manifest。bootstrap 全 features/all targets 严格 Clippy 通过。

本批未重新执行 LLM 请求；其身份不变只由成功字节保持和未修改的共享 Subtitle/分组路径
推出，不能写成新增的端到端付费派发实证。未改生产 Rust/recipe 常量、传输信封、取消
及停止证明。新 header 字节自然改变下一 Android 构建的 recipe；旧 94 块的限制完全保留。
e503 独立候选 tree/旧 JNI 没被改动，新源码不冒充已安装包修复。受控证据见
`validation/failed-projection-20261018-01.json`。
