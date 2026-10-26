# B7整合离线验证交接（2026-10-26）

W初始HEAD7cb3735，root三处参数修正提交8a0fdc5；此收条是FFI修复交接时点记录。D:/Projects/Linewise-artifacts/working/linewise-v1.0.2-rc.3-20261026-07/verification-root保留完整日志与verification-summary.json。CARGO_HOME=D:/Rustlang/cargo，RUSTUP_HOME=D:/Rustlang/rustup，TEMP/TMP位于该verification-root/tmp，target使用D共享target-manual-structure。

## 实际通过100个顶层测试

| 日志 | 检查 | 通过数 |
| --- | --- | ---: |
| 01-bootstrap-pipeline-retry.log | cloud独立ASR、旧None、原生RecordedSource、空窗、取消/恢复及V6接力 | 48 |
| 02-app-tail-and-final-combination.log | 新V2 EOF尾段×最终稿补译组合（成功/402两分支） | 1 |
| 同上 | 既有semantic_tail_prefix | 4 |
| 03-app-final-translation.log | 最终正文MT绑定、位置/role隔离、缓存/Unknown、optional失败 | 9 |
| 04-app-word-timing.log | 局部词时间/删除证据保留 | 6 |
| 05-bootstrap-tail-admission.log | tail/ASR/admission冻结与历史不升级 | 11 |
| 06-bootstrap-final-admission.log | 新autoV6最终稿补译及旧/显式版本冻结 | 4 |
| 07-core-tail.log | 原严格规则与V2 prefix/tail | 16 |
| 08-storage-tail.log | V2真实SQLite发布scope（含三tag×recorded六正控及V5负控） | 1 |

新增组合fixture证明：prefix同版MT原样保留；EOF粗尾仅一次既有TranslateBatch补译；没有额外primary/review/划句修复；正文、raw、声音范围和mute不变；补译明确拒绝仍返回原课程。

五包core/app/providers/storage/bootstrap的actual features factory-sqlite,factory-http,factory-native-ctc、all-targets、-D warnings增量严格检查通过（09-five-packages-strict-retry.log，exit0/10.80s）。先仅clean-p-core一次，日志确认W路径实际重新编译，没有拿独立树旧产物充验收。

## 保留失败及边界

- 首次01-bootstrap-pipeline.log是E0061编译失败，未执行测试：native三调用重复tail_recipe。root精确删三行后retry才48/48，不把旧日志算通过。
- 首次09-five-packages-strict.log是Rust1.95新增single_range_in_vec_init lint：MT fixture的vec![0..13]。按root授权改为std::iter::once(0..13).collect()，保持Vec<Range<usize>>语义，strict retry通过；未无谓重跑已通过业务测试。
- **FFI尚未通过**：10-ffi-native-ctc-strict.log，linewise_ffi --features native-ctc --lib为E0004，frb_generated.rs的WorkspaceEventKind穷尽镜像缺新TextTailDeferred。已交model_provisioning正常mirror/codegen修复；此收条不冒签其后修复通过。
- 因真实编译阻断超出原10分钟有界窗口，未再启动FFI取消/close lib测试；实际打包DLL默认loader仍由root标准打包检查。没有API/模型/真实课程/GUI/SDK实验，没有改生产逻辑；本提交仅新组合fixture、一行test lint及本收条。
