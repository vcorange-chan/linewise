# 可选批核对 App 基础（2026-10-25）

本批只交付共用契约、未发布候选内核及测试；没有真实 API、模型、GUI 或安装包验收。

- `batch_review` 缺省且省略序列化时保持 legacy 字节和行为；新 disabled 跳过逐句 LLM 核对；新 configured 冻结 `thinking_recipe: enabled_v1`，先形成清洗/译文草稿，再作有界批核对，不叠加逐句核对调用。
- 核对成功优先采用合法稀疏修正；正文修改始终相对原文坐标，沿现 schema/规则锁/停顿词与声音证据校验。改正文且已有译文时必须同时提供对应译文。不允许改原文、时间、用户已确认选择或范围外句子。
- 核对报错、无可保存结果、重复/未知句 ID、非法修正时，保留当前清洗结果及译文并附诊断，不强制退原文，不自动重试；取消、身份和持久化完整性仍硬报。原始响应/派发凭据沿现 executor 保存，冷重放不新增调用。
- 新 Some 模式可用空译文目标，只处理文稿及核对，跳过 MT 并拒绝核对服务凭空新增译文；旧 None 仍要求目标语言。未启用文字处理的纯离线路径不应由装配层自动补 preparation。
- `prepare_unpublished_batch(snapshot,spec)` 返回内存候选，未改 live analysis、媒体或播放；`prepare_course_candidate_with_completion` 复用原 UUID/指纹收条，将媒体与原子采用交给共用平台 callback。新 Some 误走旧 completion/prefix 入口会明确拒绝，绝不静默忽略。

验证：Core preparation_contract_tests 5；App batch_review 4（含多场景）、inline_course_preparation 14、preparation_failure_retention 2、configured_audio 10、processing_context 9、translation_fallback 3，共47个唯一测试通过。Core/App lib 与新 batch_review test 严格 Clippy 通过，相关 diff 检查通过。

兼容基础：含 StageProgressSink.report_committed 默认委托接口（可靠进度实现另批），及所有已定位 App/Core/Bootstrap/Storage 构造的 None 补齐。提交前 diff 核对发现两处兼容脚本误把函数返回类型当 literal，已精准删掉误插并用 rustfmt 语法解析全部14个外部夹具；Bootstrap对应编译/测试待后续窗口，不把App结果扩称装配通过。

仍待：Bootstrap 新音频及显式 Prepare Some 共用 candidate→review→media→原子采用门接线、相应公开入口验证、保存服务检查6项、真实模型角色实验。Provider/UI基础另见 `validation/optional-batch-review-provider-ui-20261025-01.json`。本提交不发包，不更新当前真实运行客户端。
