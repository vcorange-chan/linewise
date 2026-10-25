# 三课真实GUI验收驱动（2026-10-26）

当前仅准备；未启动App、模型或API。改进完成、两端新包实际安装后，由主代理调度运行。

## 共用边界

显式 `--agent-control-dir=<绝对本机目录>` 激活安装版Windows App中的文件inbox；默认启动不构造控制桥，不监听网络。`--agent-workspace-root` 必须位于control目录内部。使用同一个 NativeWorkspaceApi、WorkspaceController、outbox和Rust后台队列；`import_audio` 直接委托正常按钮使用的 `controller.importAudio`，不能另开headless或SQLite writer。

本轮三课共用 `D:/Projects/Linewise-artifacts/validation/three-course-20261026-01/workspace`，与用户正式资料隔离。最后在同一GUI中可看到三课。环境凭据只注入该子进程；配置文件只有引用，无API预检。切换配置调用现有 `reloadServiceSettings`（与设置恢复相同，configure验证不发API）；设置页常规保存的可用性检查不因此改变。旧任务身份/原件不改。

## 顺序与配置

| 顺序 | 新鲜完整素材 | ASR | 主文本 | 独立核对 |
|---|---|---|---|---|
| 1 | `0910[MATH2302_S2_2026_ST-s1-low.mp4` | Windows GPU Whisper | Claude `claude-haiku-5-5` | DeepSeek `deepseek-flash` |
| 2 | `AstroTutorial.mp4` | `doubao_file` / `bigmodel` 录音文件极速版 | Kimi `kimi-k2.6` | DeepSeek `deepseek-flash` |
| 3 | `ComputerArchitectureLecture1.mp4` | ElevenLabs `scribe_v2` 文件ASR | 火山方舟已有 `ep-20261026003511-grccj` | DeepSeek `deepseek-flash` |

三课显式CTC `target/ctc-export-20261022-01/english-ls960.onnx`，Silero `target/silero-native-model-20261024-01/silero_vad.onnx`；准备收条冻结源文件/模型字节数和SHA256。Claude保持已确认 `prompt_json` 方言；文字服务本次超时900秒、账户并发上限2，DeepSeek核对显式thinking enabled。使用新任务V6配方；配方受理身份与实际运行证据另核。译文目标zh。

## 操作

`pwsh -File scripts/observe-three-course-gui.ps1 -Action Prepare` 只检查素材和模型文件、写无密钥配置；已有root拒绝覆盖。本轮已执行Prepare。

新安装包固定核验后，执行 `-Action Launch -ExpectedAppSha256 <实际安装exe哈希> -RunReal`，启动真实GUI但不提交任务。`-Action Snapshot` 查看握手、模型路径、活动provider/model、队列和文本stream快照；`-Action Navigate -Page progress` 显示正常进度页。

依次执行 `-Action Course -Course 1 -RunReal`、2、3。每次先核前课Completed和无未完成任务，再切换无密钥settings并恢复配置；发送前保存 `course-N-submission.json`，通过同进程inbox导入整段素材。上一课未完成、已有submission、来源hash变化、GUI无新受理UUID均停止，不自动重发。父代理须审查每课结果后再启动下一课；不要三次并跑。

文件协议为 `requests/<唯一ID>.json`，内容 `{ "action": "snapshot", "params": {} }`。先rename到claimed再调用；response同名写在responses。崩溃/超时保留claim，不自动重派。动作限snapshot/import_audio/reload_configuration/navigate/open_course、任务终态的persist_current_settings及queue_get/course/export/events_since只读查询，禁止任意Rust命令、shell或取消。最终persist动作会走正常设置保存及其既有服务检查，其他动作不探测API。后续诊断/显式恢复由主代理对原任务决定，不创建替代ASR任务。

`-Action Query -QueryAction course -QueryParams '{"material_id":"..."}'` 可读完成课。`projections.jsonl` 保存GUI真实变化；`course-N-queue-samples.jsonl` 保存有变化的原队列投影；latest中的unchanged_seconds只表示多久未观察到变化。查询快照不是业务仍运行的证据。

## 验收与计时

每课记录新受理UUID、代次、冻结配置、课程id、批次、原件与实际CTC/Silero运行结果；不能将找到模型/字段存在当推理成功。完成需全文对应新ASR、主文本与实际DeepSeek核对原件、CTC/Silero模型hash和原始报告、音轨准备/发布收条及GUI课程可查看。模型处理失败允许沿原任务已保存ASR证据定位修复，不重识别、不用历史成品替代。

计时从实际stage_progress与text_stream保存真实观察点，分别记录准备/上传/ASR/主处理/核对/媒体/发布。stream的call_id、started_at_ms、sequence、batch、elapsed_ms、phase、received_bytes、received_sentences保留；首次网络字节、Thinking、Writing、Received按所见记录，非流式Waiting不能写成已观测Thinking。前批核对/后批主处理重叠以不同call_id的真实时间区间核，不累加重叠当墙钟。

新增独立 `alignment` / `acoustic` 行；CTC整批区段可包含配置的Silero及本地校验，不拆成未经测量的两份推理时长。独立AcousticOnly每来源批一次，真实原件须有boundaries、reason为空且模型hash/句数可审计；V2组合原件另核report.observation，不能只凭配置字段认定模型运行。未知total仅显示正在处理，实际整批收束后显示测得总量；同批晚回调不能回退完成状态。

## 本批离线检查

- `flutter test --no-pub test/local_agent_control_test.dart test/boundary_test.dart --reporter expanded`：12通过。覆盖默认关闭、路径限制、同按钮委托、未完成课互锁、无受理不报成功、来源/只读动作限制、claim防重、错误脱敏、同目录重开及原启动降级。
- `dart analyze lib/main.dart lib/src/app.dart lib/src/workspace/local_agent_control.dart test/local_agent_control_test.dart`：No issues found；安全模型投影加入后再次通过，桥6项也再次通过。
- PowerShell parser：零错误。Prepare完成，三源字节数与给定一致，模型hash已保存。没有真实模型/API调用或安装进程操作。

## 实际阶段trace（默认关闭）

驱动Launch仅向本轮GUI子进程注入 `LINEWISE_STAGE_TRACE_PATH=<ControlRoot>/stage-trace.jsonl`。SQLite adapter在已有owner/term/generation围栏校验和事务提交成功后追加允许字段；不新增Core端口、不改变App业务规则、不新增schema表或迁移（原进度是JSON，阶段条数上限9增到11）。原生开始/终态不因短SQLite锁丢失；trace失败独立忽略，不能改变制课结果。相对或UNC路径不启用。

每条区分callback进入SQLite adapter的UTC毫秒与成功提交后的UTC毫秒，并保存同进程单调时钟、pid、原UUID/代次/worker、stage/activity/batch/count。stream另含call_id/sequence/elapsed/phase/字节数/句数；不写原文、音频、原始模型响应、error正文或密钥。状态变化不受普通进度一秒节流压掉；日志仍是观察证据，不授权派发或采纳。

`-Action Timing` 生成 `timing-summary.json`：真实回调起止区段、stream阶段、首次已观测字节、并发请求重叠和无回调区间。`course-N-queue-samples.jsonl` 保留为单独的轮询观察。无回调区间可能仍在provider等待或本地运算，不能称纯思考或空闲。日志中的Alignment总区段包含其必要本地编排/校验时间，不冒充纯CTC或纯Silero推理时间。

定向验证：阶段存储10通过（含11行、防倒退、围栏与内容脱敏），trace模块2项通过，core相关47项通过，Flutter相关33项通过且analyze无问题。纯离线PS夹具核对3000ms原生区段、2000ms请求重叠、非流式无伪思考；未调用任何真实服务或模型。最后的原生开始锁策略修改另重跑阶段存储10项，相关严格Clippy通过后提交。
## 三课完成后恢复普通使用

Agent工厂现在直接复用正常 `createLocalWorkspace` 和Vault的load/save。环境fallback只通过显式DI用于NativeWorkspaceApi.configure：先选当前配置引用，再以Vault值优先补ENV缺项；正常controller.loadSecrets始终Vault-only。这一点不能直接合并成“Vault+ENV loadSecrets”，否则SettingsStore会把未落盘ENV值误认成已保存版本。

三课完成后，主代理明确执行一次 `-Action Persist -RunReal`。它拒绝有未完成任务的workspace，调用原 `controller.saveSettings(serviceConfig, resolvedSecrets, preferences)`，由现有SettingsStore生成不可覆盖的local-v1凭据版本、存Vault并正常发布设置；也会执行既有保存时可用性检查。该操作不另建凭据协议，日志/设置文件不含密钥正文。保存请求有单独防重复收条，不自动重做检查。

随后正常关闭GUI，用 `D:/Apps/Linewise/linewise_app.exe --workspace-root="D:/Projects/Linewise-artifacts/validation/three-course-20261026-01/workspace"` 冷开。独立 `--workspace-root` 只选择数据目录，不启agent桥、不读取ENV fallback、无需prepared-inputs或命令文件。正常启动仍用默认资料目录，没有新增多workspace管理界面。普通冷开从正常Vault解析最后发布的引用，可查看三课并继续正常设置/制课。

本批相关验证：root选择/运行时Vault优先/ENV转不可覆盖Vault版本、桥终态保存委托及正常启动共16项通过；实际只剩Alignment/Acoustic时主粗体标题分别显示对齐/声音校正，不再沿用已完成的“正在整理句子”，进度相关31项通过；最终7文件Dart analyze无问题。没有启动App、真实API或模型，真实Vault写入及冷开由三课结束后主代理执行。