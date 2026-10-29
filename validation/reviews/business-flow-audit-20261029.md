# 业务流程风险核查（2026-10-29）

核查源码：`5ba71f3ca2ea8a13b941db5ad893154424e32226`，分支`codex/local-source-recovery-20261026`。已安装Windows为1.0.2+16（业务源码09cee19）；这几个业务路径在两者间相同。本轮检查分批保存/播放、手动范围、局部声音增强错误，以及取消、恢复、删除接线；不是全项目无缺陷证明。

本轮只读检查业务代码，用私有内存SQLite与模拟provider运行3个定向缺陷复现。3项均确认缺陷仍存在，不代表修复后的通过测试。无真实API请求/模型推理，不改用户资料，不操作运行中的窗口；临时Cargo入口移回私有验证目录。生产代码和安装包未修改。

## P1-1 已发布新批次，活动播放缓存拒绝合法接缝调整

- 触发：用户正在使用同一课程；后批追加时，core合法收回前批末句100ms可选余量。
- 源头：`crates/linewise-core/src/batch_audio_seam.rs:65`改变派生末句结束；`crates/linewise-app/src/playback.rs:24`的`prepared_course_compatible`仍要求旧bounds及起止完全相同，`:211`静默跳过缓存更新；未准备音轨路径`:220`的`extend_course_prefix`及`course_batch_publication.rs:112`也严格比较旧前缀。
- 复现：有/无prepared_media两种情况都已测试。SQLite保存2个单元、旧末句结束900ms，当前PlaybackReader仍保留1个单元、结束1000ms；选择已保存的新单元报错。Dart可以读到新课程，但随后Snapshot/Select仍访问旧Rust缓存，界面和实际播放不一致。可能要重启才能消除缓存。
- 修复方向：从真实旧/新材料证明这是唯一获准的接缝余量调整，原子刷新活动播放缓存；保留用户位置/暂停状态和稳定句子身份，并隔离旧EOF/定位回执。不能只放宽成任意前缀修改。覆盖prepared与original两条路径。
- 测试：`storage::audit_confirm_new_seam_is_not_adopted_by_live_playback_cache`。

## P2-2 自动余量修正使用户已保存的播放范围被忽略

- 触发：在制课期间，用户对已发布前缀末句保存±300ms手调；后批追加收回该句的自动余量。
- 源头：`crates/linewise-core/src/sentence_playback_bounds.rs:36`的`UserPlaybackBounds::matches`把派生句界当作证据绑定；接缝修正改变该句结束后，`crates/linewise-app/src/workspace.rs:279`过滤掉旧手调范围。
- 复现：用户保存0..1300ms播放范围，原始声音/正文/词证据不变；自动把派生结束1000改900后，选择仍在SQLite，但CourseView的playback_bounds变成None，用户手调不再生效。
- 修复方向：仅对于已经证明的可选余量调整，明确保护用户选择或在同事务内安全重绑定；不能把所有绑定校验删除。真正换源/换正文仍需拒绝旧手调。若手调主动跨邻句，继续按现有警告/用户确认语义处理。
- 测试：`storage::audit_confirm_margin_reclaim_invalidates_users_saved_boundary`。

## P1-3 局部声音校正几何错误仍会中断整批制课

- 触发：可选Silero结果的源hash与scope均正确，但播放范围非法，例如越界或跨邻句。
- 源头：`crates/linewise-app/src/text_batch_semantic.rs:2038`直接将`boundaries.validate`失败转换成AppError并向上传播；同处若有多个锚点，原件都已经保存，也不会自动保留原声粗块继续。`optional_local_audio_failure`只处理部分NotSent标记，范围校验不走降级分支。
- 复现：模拟provider先返回现有成功夹具的原结果，只把一个派生播放终点改到合法PCM窗口外；完整输入原文、可靠词锚点和身份保持。`prepare_transcript_batch_with_alignment`返回`Invalid("invalid acoustic playback ranges")`，没有生成可继续保存的批次。
- 修复方向：先独立校验身份/来源/退出及原件完整性；仅候选播放范围/局部校正错误时拒绝该增强、保留原始或已有可靠范围、记录诊断，继续整批。身份串台、源损坏、取消、未知执行状态仍按原规则处理，不能吞掉。
- 测试：`semantic::audit_confirm_optional_acoustic_bad_range_aborts_batch`。这是可控组件复现，不宣称本机Silero真模型本次实际产生了该坏结果。

## 已知P2-4 首次开课暂停确认失败，诊断不足

- 实际+16首次开0922时出现过`client.playback_pause_unconfirmed`，显式播放后恢复；已记录在上一交付收条。
- `NativePauseUnconfirmed`已有phase/elapsedMs，但`apps/linewise_app/lib/src/workspace/controller.dart:2443`日志只写错误码，丢失了命令/确认阶段与耗时，无法从现有日志判定是初始化慢、属性读失败还是确认超时。
- 根因仍未证实，不能写成已修复；下一步记录非敏感阶段/耗时/确认状态，再做定向首次打开复现。不能仅延长等待或去掉暂停确认。

## 修复顺序与证据

先修P1-3，防止可选增强再次阻断制课；然后修P1-1并同时处理P2-2，再定位P2-4。前两项属于本次接缝修复的下游兼容缺口：先前0922恢复是在关闭客户端后执行，冷重开无法覆盖“边制课边学习”和“边制课边手调”。

私有可重跑夹具/日志/摘要：`D:/Projects/Linewise-artifacts/validation/business-risk-audit-20261029/`。入口`audit-runner.rs`引用同目录两份合成夹具。临时放至`crates/linewise-app/tests/business_risk_audit_20261029.rs`后，只运行`cargo test -p linewise-app --test business_risk_audit_20261029 audit_confirm --offline -- --nocapture`；三项断言目前故意确认旧缺陷现象，修复时应转换成正确行为的正式回归，不能把它们直接计为发版验收。


## 定向修复进展

- b212923：可选声学范围越界/互相重叠时保留先前范围、原文、词时间与译文；不同源、不同锚点、非法策略仍拒绝。2项相关回归通过，无API/模型调用。
- 跨批接缝回收与缓存：仅在core重新证明为可选余量回收时，刷新现有播放会话；当前范围变化则更新代次，隔离旧EOF，保持当前位置/暂停偏好。普通前缀文本、身份和媒体改变仍拒绝。
- 同一短事务更新派生句界与手动范围的证据绑定；用户选择的实际首尾毫秒保持不变，不把手动重叠自动裁短。准备音轨和原声音轨两条追加路径均覆盖。
- 相关验证：App播放状态23项、跨批集成2项（含两条路径、历史收条重放、旧EOF、手动范围保存与重读）通过。保存原件诊断仍在继续；不将其算作重新制课或人工试听通过。


## 0922首个单元为20分钟粗块的根因（保存原件只读排查）

首批请求逻辑摘要4462c836…与数据库checkpoint一致，源绑定51584432…与原件一致。主处理6f0fa497…为Claude流式原件，finish_reason=stop，正文JSON完整，有152条句子，但额外携带translation_target=zh。V8顶层deny_unknown_fields拒绝了这个元数据，整批回退原文粗块。随后DeepSeek原件e5337289…给出144条；其中2个局部组件不能采用。旧preserve_primary_for_review_gaps按完整主处理句保护范围，粗块覆盖整个窗口，故把所有核对结果一起撤回，并非ASR未出文字或模型完全没分句。

修复：V8只接受与本次请求一致的可选translation_target元数据；不同语言、错误类型、其他未知顶层字段、源绑定变化继续拒绝。主处理失败而产生的无脚本/无译文粗块不冒充已验证整句，不能吞掉核对中独立证明来源的正常句子；最终仍逐字核对完整原文覆盖，合法主处理整句保护规则保留。V6/V7路径不改，原始响应不改。

相关验证：V8解码12项通过（1项历史显式夹具测试跳过），核对局部恢复2项通过。私有保存原件经App+内存SQLite离线重放得到140个播放单元，首段0–14680ms、30字符；原稿220个cue逐字保留。剩余无法可靠分开的声音范围仍保留粗块。测试不加载CTC、不运行ASR、没有网络调用，额外补译在测试替身中明确拒绝；不代表用户库中的历史粗块已经改写，也不代签人工试听。


## 暂停确认与客户端反馈

运行日志现在保留固定分类的pause_phase（command/confirmation/unknown）、pause_elapsed_ms及pause_failure_kind（timeout/io/unconfirmed），不记录原生异常原文、路径或课程文字。旧日志只剩统一错误码，不能据此断言先前首次开课是模型、声卡或冷启动问题；本轮不靠增加等待门槛或伪装pause=yes消除提示。相关broker/日志/客户端接线检查通过；真实首次开课根因仍需携带新诊断才可进一步确认。

回归补检：跨批存储4项通过、语义App整组22项通过；7份Flutter相关文件通过，另外两份测试适配后20项通过（首次失败日志保留：两个文件名填错、测试日志record缺少新字段、一个旧文案断言；没有更改业务行为去适应测试）。修改文件Dart静态检查通过，core/storage/app及所有相关targets严格Clippy通过。没有运行整课、ASR、真实API或CTC模型。


## Windows交付

01575e48的1.0.2+17标准包900秒完成并安装到现有C盘位置。组件同ZIP，安装时8份既有用户配置/凭据及D盘课程库/设置不变。正常启动、4课列表、0922重开/实际视频推进/播放暂停、正常关闭2321ms及冷重开第440句1:39:59暂停通过；两次新会话未出现pause-unconfirmed。不把本次未复现扩大为旧故障根因已修。基本检查前后全部4份课程材料JSON与任务/原件/本地处理计数不变，用户库中旧20分钟粗块没有自动重排；没有重跑制课或重复API调用。GitHub仅同步源码和记录，已发布Release与Android未修改。安装收条见validation/windows-business-flow-patch-20261030.json。
