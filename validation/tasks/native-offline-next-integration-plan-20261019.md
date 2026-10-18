# 首版后 native-offline-next 接入清单（只读）

核对时间：2026-10-18T18:38:56.651913+00:00。

- 公共基线：`8509ec3bb01e669d6f806b65b9ddf2541cd71882`；主线：`569626bb2dd5f917e6757a3fd3525f9c73d864c0`；隔离分支已提交 tip：`a51742a087fd5ea344cd54b8caf4ff9ec7dd9807`。
- 当前已交付包仍是 `2c5e7a2e2107ba0d66e9e7f900e141bc794c1b46`。主线后继为测试/证据/交接；本文不是分支功能主线验收。
- 仅 Git log/show/diff/worktree/status 与源码读取；没有 merge/cherry-pick、merge-tree、索引写入、SDK、Cargo、模型、设备或缓存操作。
- 隔离分支工作树尚有未提交改动：` M crates/linewise-media/src/ctc_onnx.rs`; ` M crates/linewise-media/tests/ctc_onnx_contract.rs`; ` M scripts/verify-native-offline-short.ps1`。这些仍由原 owner 验证，本文 committed diff 结论不覆盖该 WIP；真正接入前必须待其固定提交后重新核一次清单。

## 交叉不等于冲突

共有 7 个交叉路径：五个生产文件、一个测试文件与 DEVELOPMENT。逐段读取同一 baseline 的零 context diff 后，五个生产文件修改的原始行段互不重叠；**未发现已提交生产改动直接写同一段代码的确证**。没有执行合并，因此不称 Git 三方合并已成功。

| 生产路径 | 主线改动 | 分支改动 | 判断 |
|---|---|---|---|
| `apps/linewise_app/lib/src/workspace/controller.dart` | attachMedia 改取已解析 runtimePaths | 可选 acoustic 模型路径及 NativeTextFile 外层配置 | 两处不同函数/位置，应同时保留；不得退回要求手填工具路径 |
| `crates/linewise-app/src/playback.rs` | 缺媒体返回稳定 media.not_prepared | bookmark/state bounds 读取独立 acoustic 播放范围 | 不同行段；保留公开错误及模式/书签既有规则，不以声学范围改写字幕词戳 |
| `crates/linewise-bootstrap/src/media.rs` | 新 complete_audio_media / complete_prepared_media | attach_pcm 新 MediaAssets 字段初始化 None | 文本不冲突，但下述重渲染语义必须处理 |
| `crates/linewise-bootstrap/src/native_audio.rs` | 将 media_root/保留源传给共享音频完成尾段 | NativeAudioPlatform 可选 supports_acoustic_boundaries | 不同行段；保留完成尾段，不能以旧函数覆盖导致 ASR 后再次无媒体 |
| `crates/linewise-core/src/lib.rs` | pub mod basic_cleanup | pub mod acoustic_boundary | 相邻但不同插入点，两模块都保留 |

测试交叉 `processing_queue_test.dart`：主线新增媒体失败提示与 runtimePaths attach 控制；分支在现有请求期望加入可选 acoustic，原始行段不重叠。`DEVELOPMENT.md` 为双方当前状态说明，不能直接用分支顶部覆盖已交付主线状态。

零 context baseline hunk 定位（负号为 baseline 行，不表示执行过合并）：
- `apps/linewise_app/lib/src/workspace/controller.dart`：main `-718,2`；branch `-134,0,-608,0`。
- `crates/linewise-app/src/playback.rs`：main `-363`；branch `-151,0,-287,3,-522,0`。
- `crates/linewise-bootstrap/src/media.rs`：main `-15,0`；branch `-154,0`。
- `crates/linewise-bootstrap/src/native_audio.rs`：main `-420,0,-457,0`；branch `-43,0`。
- `crates/linewise-core/src/lib.rs`：main `-20,0`；branch `-19,0`。

## 接线前唯一已确认的语义丢失点

主线 `preparation.rs::prepare_course_with_completion` → queue Prepare → `bootstrap/media.rs::complete_prepared_media` → `complete_audio_media` → `alignment.rs::attach_text_media`。这保证合法清洗后的 clean 音频先持久，媒体失败仅补媒体而不重发 ASR/chat。

分支 `native_alignment.rs` 在 NativeTextFile 完成时先 `attach_text_media`，再 `attach_acoustic_ranges` 将已保存 Align 原件的 acoustic_boundaries 放进 MediaAssets。可是分支 `media.rs::attach_pcm` 新造 MediaAssets 时固定 `acoustic_boundaries: None`；`alignment.rs::attach_text_media` 发现 mute plan 改变就走这个重建分支。合在一起后，**一次合法清洗/Prepare 重渲染会清掉先前有效声学播放范围**；Prepare 不会再次走 NativeTextFile 的 attach_acoustic_ranges。这是直接可沿函数验证的接线缺口，不是文本合并冲突，也不是当前主线已出现的线上故障。

人工裁定/最小修复边界：

- 只有同一材料、原始 PCM 的内容身份相同、sample_rate/source_pcm_samples 相同、全长静音渲染不改变帧时间轴且句子证据版本未变，才能从旧 assets/不可变原始 Align 原件复用声学证据。
- 原始 acoustic/CTC 证据永久保留；当前播放范围必须重新校验其所属证据版本、素材时轴及句子映射，不能无条件复制一个可能已过时的播放范围。来源/时间轴/句子版本不同则明确失效当前投影，不能重解释旧 UUID 或自动重跑模型。
- 继续保留主线 same-UUID 媒体失败恢复、结果先持久、纯字幕不造 assets 及 media.not_prepared 公开提示。不要只为避免文本冲突跳过 completion 回调。

仅需一条整合回归：真实 SQLite 中已有合法 Align raw + acoustic ranges + assets，合法有据 um 清洗经 verify 后改变 mute plan；Prepare 重建 clean（raw/source hash、帧数、句子证据不变），冷重开后原始声学证据、当前有效播放范围和书签均保留，clean 确实更新。强制一次媒体尾段失败再同 UUID 续作，ASR/Align/rewrite/verify/translate 调用总数不得增加；范围/证据版本不匹配则不得套用旧范围。复用现有 audio_media_completion 与分支 cold-reopen 夹具即可，不另造恢复协议。

## 数据版本与跨语言装配

- 主线支持最高 schema19；分支 `storage/sqlite.rs` 升到20，`0020.sql` 只有注释，版本号用于新增 deny_unknown_fields JSON 可读性保护。当前主线没有另一个0020，不存在迁移号碰撞或SQL行内容的文本冲突。
- **仍需明确发布/回退决策**：分支打开19库会升级20，即使本次不启用声学模型；19客户端随后会按现有 future-version 门拒绝该库。不能让可选模型入口暗示旧 App 可随时直接回退，也不能改 user_version 来绕过保护。首版旧包和库保全；升级、回退边界跟下一版一起声明。
- `NativeStageOperation::Align`、NativeAlignmentBinding、TextAlignmentResponse、MediaAssets 的 acoustic 均 optional/default/None skip，分支有旧 JSON 字节保持的测试；新模型/策略应进入新请求/recipe身份，旧任务不得自动重绑。不能因为 additive DTO 而省略 schema/identity 守门。
- FFI/Kotlin 路径在主线基线后没有生产交叉：`native_ctc.rs`、`android_audio_platform.rs`、LocalCtc/NativeStageRunner/Wire/Coordinator 组成一批。JNI nativeAlign 追加 acoustic/evidence 字符串，须同包更新 Rust SO 与 Kotlin 参数；不能把新 Kotlin 配旧 JNI 库。
- 分支 Android recipe 标识升级为 optional-silero-v2，并绑定 VAD/core/Kotlin 源哈希；Windows CTC 路径亦改。旧绑定只按持久身份读旧 raw，不能拿当前新 recipe 为旧未完成作业追认。重新固定 JNI 输入/源码包是下一版打包责任，不能复用本轮2c5接口验收作新分支原生证明。

## 可以分别继承，不能拆错依赖

- **主线需带回分支的完整功能批**：`a62fc15` 音频/Prepare媒体完成及恢复，再带 `2c5e7a2` 受限清洗与可选失败回原句（含 ResponseFormat/strict raw破坏边界）。这两批不应丢；a62 的新回调/签名需要按整批一起接，并先处理上述声学范围保存，不能只取几个看起来无冲突的文件。
- `07377eb` 是测试/证据批，可独立继承其 Windows Align-only port 拒绝 Decode 的准确 fixture；不需因此重建2c5成品。主线后续 GUI/包/EOF 收条是历史证据，可引用，不转记为 native 分支已通过。
- **分支可单独评估的叶子批**：`cfa549f` 纯 core acoustic_boundary 模块及导出，无 IO/装配副作用；单拿它不等于功能接通。`7d15801` 旧 Python alignment fresh-send 改为 NotSent、保留旧身份/raw解码，是相对独立的遗留入口退役批，仍须保其既有 replay 回归与用户零Python边界。
- `c6cda82` 是 schema20+MediaAssets+播放范围+native装配的完整接入依赖，不可只拿播放.rs而遗漏storage书签范围/JSON兼容；`557c549`（模型导入）依赖相关共享inspect/type；`8521076`（raw-tail共享）、`cfc9d59`（late-cancel保原件）依赖已有VAD链；`881cfc5` 是Android同包JNI协议批，应整体继承。
- `045343f`、`ac28c90`、`a51742a` 是相应新字段/冷恢复/UI的回归加强，依赖上述生产类型，不能当独立可运行生产功能摘取。`d648f11` 私有短课driver可保留工具，但只有配合新共享接口/固定二进制才有运行意义，准备脚本不算模型通过。

**停止点：** 等隔离owner的现有真实验证和三处WIP固定，再在首版之后按上述一个媒体证据整合点接线；当前没有实施/测试/合并/部署分支，不改主线进度。

root归档说明：上文为采集时点的只读报告，原件与SHA记录在`target/native-offline-next-integration-review-20261019-01/`。其后三处CTC/driver窄修已在独立分支提交`8a40f99`，真实模型另在执行；该后续提交不使本报告自动成为最新整合验证。实际接线前按新固定提交核对，不在当前主线合并，也不改已交付2c5包。
