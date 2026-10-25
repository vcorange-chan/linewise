# 手动分合句实施收条（2026-10-26）

## 共用边界与当前行为

- 审查页在不可改写的原文中选文字切分位置，再试听候选声音切点；Rust验证Unicode标量、完整单词/可见字符与时间范围。初始声音点只是中点候选，未自动对齐，需逐句试听并明确确认；调整复用300ms步长。合句仅支持当前句与下一句。
- GUI/headless共用`sentence_structure_draft/adjust/preview/save`命令，Dart只转换UTF-16输入坐标、展示共享结果、管理试听和收集确认。
- 原稿、原始ASR/CTC词证据、旧脚本和旧练习留在父修订。新结构保留原文字符顺序和完整覆盖，用户确认的播放范围单独保存，不升格为自动声音证据。
- 始终生成课程修订；`course_revisions`保留审计，最小附表`manual_structure_revisions`将父修订从课程列表及自动复习队列隐藏，用户仍只有一门当前课程。未变句按显式旧/新序号映射保留原复习状态；变更句不继承旧判分或SRS。旧练习事件留在原修订，不伪造新事件或重复计算日配额。
- 旧译文保留作参考，不按字数拆分。新句译文分别输入或留空待补，只有独立匹配的新译文绑定新正文。
- 保存使用同事务快照CAS、媒体基线、命令永久收条、课程修订、句子/分析/选择及SRS迁移。旧收条重放不会把当前课程退回历史结构。
- 删除当前课程同事务删除该人工修订的祖先链，旧版不复活；仍复用既有精确文件清单和共享媒体保护。独立派生课程和外部原文件保留。

## 明确限制

- 首版仅允许已完成追加且关联处理任务终态的课程结构修改。未完成课程提示完成后再分合句，制课照常继续；保存事务再次检查状态，防旧批次覆盖人工结构。
- 当前原声课程分合句后可直接播放。若受影响句已有静音加工，旧静音计划与新正文可能不匹配，会在保存前明确要求用现有“重新准备音频”入口更新；不静默换轨、不播放错轨、不自动发模型请求。旧版本仍保留原脚本与原媒体。
- 不实现账号、付费、同步、新任务队列或新的自动译文流程。

## 离线验证

全部使用临时SQLite/合成PCM和假设备；未修改用户真实库、发API、调用模型、构建SDK、打包或安装。

- `cargo test -p linewise-app --test sentence_structure`：7项通过，含同cue多ordinal身份、二次修订与重放、删除祖先链/独立课程/原文件、原稿覆盖、非空mute错轨保护、处理状态围栏与空材料列表。
- `cargo test -p linewise-app --test manual_playback_bounds`：7项通过。
- `cargo test -p linewise-storage --test course_deletion`：9项通过。
- `manual_structure_upgrade/native_sentence_course/stage_progress/course_batches/text_memory_upgrade/sentence_timing_confirmations/processing_queue/native_stage/job_purge`：127项通过。覆盖26→27升级、重开旧资料字节保留及未来28版拒绝；旧迁移夹具只更新版本与移除新表的旧库模拟。
- `course_batches::v6_prepared_publication_and_replay_keep_exact_frozen_identity_for_desktop_and_native_ctc`：新增1项通过；仅白名单接入V5/V6，拒绝更改后的身份，不修改V5身份哈希。
- `flutter test --no-pub test/sentence_structure_review_test.dart test/sentence_boundary_review_test.dart test/study_controls_test.dart`：17项通过，含UTF16→Unicode、声音点调整后重新确认、独立译文、Windows/Android原UUID路由及编辑框空格/IME快捷键防护。
- 新对话框/controller/platform/review页及其测试的定向`flutter analyze --no-pub`无问题。
- app结构测试与storage新增迁移/课程发布测试的定向`cargo clippy ... -- -D warnings`通过。

构建输出仅在`D:/Projects/Linewise-artifacts/target-manual-structure`。上述离线回归不代表安装包或真机验收。
