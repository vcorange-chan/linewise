# 2026-10-26 集成候选构建与安装记录

首轮已构建候选源码固定为 `ca67c779c4be6fb57f8c72b0246c13a31466de6c`，产品版本 `1.0.2+5`（Windows安装器 `1.0.2.5`）。本记录只整理既有证据，没有重跑测试、模型或网络请求；当前Release保留，主源码仓库继续私有。

证据根目录（下称B）：`D:/Projects/Linewise-artifacts/working/linewise-v1.0.2-rc.3-20261026-01`。

## 两端正式构建

均使用正式入口 `lib/main.dart`，退出码0；源码构建头一致。时间按原始收条UTC记载，换算本地日期为2026-10-26。

| 平台 | 开始UTC → 结束UTC（2026-10-25） | 实际耗时 | 证据 |
| --- | --- | --- | --- |
| Windows | 21:42:10.635 → 22:02:37.812 | 1227.178秒，20分27.178秒 | B/windows-build-result.json、windows-build.log |
| Android | 22:21:52.952 → 22:53:44.642 | 1911.690秒，31分51.690秒 | B/android-build-result.json、android-build.log |

本轮复用已有定向测试（manifest `checks_skipped=true`，构建收条 `targeted_tests_reused=true`），未宣称重新运行全部测试；强制包内检查保持开启。Windows复用已验GPU worker，本轮未重新编译该worker。

| 成品（B/artifacts/） | 字节数 | SHA-256 |
| --- | ---: | --- |
| Linewise-geek-windows-x64-ca67c779.zip | 597179545 | `89697277c2efd9d1017abc2014233d53b1fd7c37e309e241c172327c3ad7d3d0` |
| Linewise-geek-windows-x64-ca67c779-setup.exe | 563162502 | `7196c9653c97d8dbd26d8257c2857e2b3baf4fa869a41677ec594df354126905` |
| Linewise-geek-android-ca67c779.apk | 145499874 | `cbbb164f8f0bbeb09da12d95c84a2e796a8c6ceeb933c5825701ac37fa5c9cb2` |

证据：B/artifacts/manifest-ca67c779-Windows.json、manifest-ca67c779-Android.json及Windows安装器同名.json；B/windows-package-verified.json另核对87个ZIP条目、正式组件和原生依赖。两端默认加载器验证通过。Android包内ORT 1.22.0的arm64-v8a/x86_64字节与notice检查通过，APK签名验证通过，仍为现有debug证书的候选包。

以上是构建、包内字节/加载器/签名检查，不能等同于Android真机CTC、神经推理或完整制课验收。

## Windows真实安装与模型准备

已安装到 `D:/Apps/Linewise`，`/TASKS=localmodels`。B/windows-install-result.json记录退出码0；安装日志本地08:25:08明确`Installation process succeeded`且无需重启。B/windows-installed-verified.json确认已安装exe、linewise_ffi.dll、data/app.so与此候选的摘要一致。root已完成正式安装启动检查；本记录不以这些安装字节检查代替制课结果。

安装器实际调用共享Rust准备服务，`D:/Apps/Linewise/omp-models.json`发布三项；日志按实际模型格式和摘要校验后记录ready：

| 模型 | 现场结果（本地时间） | 字节数 | SHA-256 |
| --- | --- | ---: | --- |
| Whisper base-q5_1 | 08:23:31 ready，复用已有正式AppData文件，managed=false，未复制权重 | 59707625 | `422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898` |
| 英文CTC | 08:24:51 ready，下载到D:/Apps/Linewise/models/linewise-ctc-ls960-v1/ | 377856217 | `00425739055e2357b9f76ddbaba10d5cb1232cbb6fb263390b084495cf456952` |
| Silero | 08:24:53 ready，下载到D:/Apps/Linewise/models/silero-vad-16k/ | 2327524 | `1a153a22f4509e292a94e67d6f9b85e8deb25b4988682b7e174c65279d8788e3` |

只读复核三文件存在且大小与清单一致，CTC/Silero的MIT许可与source.json齐全，无.part残留。此准备只做兼容格式/摘要检查，不进行模型推理；不将ready等同于真实课程对齐质量通过。

## 真实首课暴露的四类故障与修复

以下是后续现场修复，不能反推首轮ca67包已包含修复。本次仅整理既有脱敏收条与提交记录，没有新跑API、模型、SDK或测试。

| 真实故障 | 最小修复与身份边界 | 已完成定向检查 |
| --- | --- | --- |
| V6独立核对HTTP400：`json_object`要求提示含JSON，而review提示仅列结构 | `3005aec`补明确单个JSON对象/禁止代码围栏和评论；provider升`chat-json-v2`并绑定提示全文摘要，旧UUID不能换正文。该身份属于整个HttpRegistry，包含primary/review并参与组合service context；采用正常新queue提交复用ASR，没有回滚身份或手工改旧任务 | providers离线8项通过，严格Clippy通过；后续真实DeepSeek核对收到合法响应，原始响应先存后验 |
| 首轮`course_batch.parent_scope_changed`：生产者含CTC+Silero，storage仍按CTC-only重建父身份 | `6319593`让bootstrap与storage共用core纯身份helper，保原生产者字节；worker/term/generation/取消/退出围栏不放宽 | SQLite发布2项（覆盖5种音频入口）及实际生产者字节等价1项通过；错误模型、策略和owner/generation等反例拒绝 |
| 新UUID复用旧任务的permit-bound本地原件，报`semantic_alignment_saved_admission_missing` | `7143e79`仅在CTC/AcousticOnly的recording namespace绑定不可变UUID+file envelope；同UUID恢复稳定，跨UUID不借用本地执行凭据。纯课程计划身份、ASR身份与完整缓存不变 | 真实SQLite journal+实际executor定向2项通过，无模型/API |
| 取消后的空业务指纹仍被当active，第三UUID约3秒即`processing_requires_review`、stage=null | `0b393bb`同事务检查全部同fingerprint空结果行，仅忽略Cancelled+cancel_requested、native为0或严格Stopped、无production/publications/既有结果的旧占用；旧idem/UUID/ASR/Unknown原件全留，真Active/NeedsManual与部分已发布仍阻挡。`c6c47b3`另将固定已知冲突投影为安全的`file_import.input_in_progress`诊断 | 新SQLite6项+既有file_commands4项+processing_context5项共15通过，storage严格Clippy通过；已知冲突投影5项通过。同UUID完成回放/输入冲突保留，Unknown仍不得自动重发 |

身份一致性细节见[CTC+Silero父范围修复](course-batch-parent-scope-ctc-silero-20261026.md)与[本地原件受理范围](semantic-native-recording-admission-scope-20261026.md)。以上定向检查不是全课或真机模型质量签收。

## 当前现场进展与包边界

- 当前修复源码为`0b393bb87b2618fa385b9c2b8dc5c789a86654d9`，已推送私有仓库。Windows `1.0.2+6`标准包基于`7143e79`，构建940.378秒（15分40.378秒）、exit0；现场随后更新至0b DLL，SHA-256 `11f315572bf58c533840cb8a110978ba19c3f44219a03a771bda98e0c9aed212`。证据B2：`D:/Projects/Linewise-artifacts/working/linewise-v1.0.2-rc.3-20261026-02`下windows-build-result.json、windows-native-patch-installed.json；后者明确`final_installers_pending=true`。
- 首课第三UUID `01a17585-a712-76b4-afa8-590e28906f37`经正常resume进入generation2，parent仍Active。只读收条在本地10:38:20确认首批125句/前20分钟已发布；root随后现场确认累计**2/3批、294句（125+169）**。首课仍未全课完成，不能按已发布批次把三课记为完成。
- ASR继续复用原完整manifest与120块，没有为此次恢复重新识别；首批review复用已有合法响应。这里不扩张为整个运行过程零API：后续文本处理/核对仍可处于真实运行中。
- 首批收条记录119句有译文、6句缺译文并保留原文、36句fidelity=degraded；这些仅指首批观察，不当作全课汇总或全部清洗/对齐通过。完整耗时、后两课及最终质量由root后续补证。
- 脱敏证据根：`D:/Projects/Linewise-artifacts/validation/three-course-20261026-01`；引用observer-course-1-diagnostic.json、observer-course-1-retry-asr-reuse.json、observer-course-1-retry-diagnostic.json、observer-course-1-third-admission-diagnostic.json、observer-course-1-gen2-progress.json。原始音视频、响应正文与凭据留私有目录，不在本文复制。
## 此刻尚未完成

- 三个服务组合的完整全课验证仍为 **0/3**；首课运行中，已发布2/3批不算整课完成；后两课待root串行继续。总耗时和最终质量稍后补充。
- **包含全部修复的最终两端安装包与统一设备验收未完成**。首轮构建/包内检查、Windows现场DLL和前缀发布均不能替代最终包或Android真机CTC验收。
- 这里只建立集成候选证据，不改PROGRESS勾选，不替换当前Release，不将主源码仓库公开。
