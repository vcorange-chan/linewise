# Windows 模型自动准备（用户需求，2026-10-26）

状态：2026-10-26 已实现共用模型目录、显式发现/下载/取消、安装器与设置页接线；Rust/Flutter定向验证与真实安装验收分别记录。CTC独立模型资源库已获用户明确授权，固定版本资产由root发布且远端大小/摘要核实后接入；真实安装/两端制课另由root验收，不以源码和定向测试冒充完成。

## 用户体验

安装时准备 Whisper、英文 CTC 对齐及 Silero 声音边界模型，安装包不内置权重。优先复用本机兼容文件；找不到则联网下载，显示当前模型、下载量和完成/失败。成功后设置可直接显示可用路径，用户仍能浏览、更换。用户已有非空配置不被自动替换；升级不覆盖服务选择，不自动从云切本地或启用 CPU Whisper。

模型下载失败、取消或离线不阻止基本 App 安装和云制课；明确标示哪些本地能力尚未准备，设置页可继续准备。普通启动与功能调用不新增扫描/联网探测，遵守已有零配置零外部请求边界。安装是显式准备入口，云制课不要求为了使用 App 强制下载所有本地模型。

## 共用实现

- Rust 共用模型目录描述模型用途、语言、兼容格式、版本、固定下载源、大小、SHA-256 与许可；不在各页面或安装脚本各写一份模型判断。
- 安装器与 App 设置的“发现/准备本地模型”、headless 维护入口调用同一准备服务。Flutter 仅显示进度、收集路径与用户选择；core 不做磁盘或网络 IO。
- 先查当前设置、以前的模型目录记录、应用管理目录、用户选定目录及已知工具/模型缓存。使用明确候选，不扫描整块硬盘、读取凭据或把开发机 target 路径写成消费者默认值。
- 发现阶段复用既有 GGML 头检查、CTC ONNX 元数据检查、Silero 兼容性检查；不是看到 .bin/.onnx 后缀就可用，不启动神经推理验证，也不要求用户安装 Python。
- 下载使用目录中固定版本和摘要，流式写临时文件并显示字节数，取消后不发布半成品；完成后复用格式检查并原子发布。失败不覆盖现有可用模型/配置，不无限重试。
- 新下载文件放在用户选择的安装/模型位置；本机遵守 D 盘项目与应用空间选择。外部复用文件仍归用户所有，卸载不删除；应用管理模型的清理遵循既有用户数据保留选择。
- 自动发现的安装默认值与用户设置分层，App 只在未配置时采用；用户明确清空、禁用或改选后的状态不在下次启动被自动填回。实际采用的模型/规则身份在新任务受理时冻结，运行中及历史任务不读新默认值串用。

## 当前文件核实

本机现有英文 CTC 为带 Linewise 元数据的模型，377856217 字节，SHA-256 `00425739055e2357b9f76ddbaba10d5cb1232cbb6fb263390b084495cf456952`；Silero 为2327524字节，SHA-256 `1a153a22f4509e292a94e67d6f9b85e8deb25b4988682b7e174c65279d8788e3`。两者实际文件与历史验证记录一致。正式设置两项为空。Whisper 已配置 GGML 模型，与 CTC 不同。

CTC需要兼容的权重和Linewise元数据，不能直接使用任意公开wav2vec2 ONNX。用户已授权仅将独立模型资产/许可/来源说明/摘要发布到 [linewise-models固定版本](https://github.com/vcorange-chan/linewise-models/releases/tag/english-ctc-ls960-v1)，主源码仓库继续私有。目录仅在root核实公开资产大小/SHA后接入此固定源；已有模型直接复用，不重新导出或重新识别课程。

## 定向验收范围

已有兼容模型不下载且配置可更换；缺失模型下载并显示进度；断网/取消保留可用 App 和原配置；升级与用户主动清空不被默认值覆盖；GUI/headless 同一结果；当前发布包不变。源码、受控下载检查、实际安装分别记完成证据，不以目录设计或找到本机文件冒充已交付。

## 2026-10-26 实现与发布边界

- 共享实现为 `crates/linewise-bootstrap/src/model_provisioning.rs`。`catalog()` 是三模型用途、语言、兼容格式、版本、固定源、字节数、SHA-256与许可的唯一目录。现有GGML头/Linewise CTC元数据/Silero结构检查均复用Rust接口，不加载ORT或Whisper推理。
- `prepare_local_models` 启动显式后台准备，`local_model_preparation_status` 读取逐模型字节进度，`cancel_local_model_preparation` 发出停止；GUI和headless经现有`environment::command`调用同一服务，不持有App/队列锁。网络最多一次，无自动重试；取消在100ms轮询边界结束本地写入，网络读线程不持有文件或设置且有15分钟总截止。
- `omp-setup --models-only --install-root <目录> --model-root <模型目录>` 为离线发现；加 `--download-models` 才联网。可重复 `--search-directory <明确候选目录>`，可用 `--settings-file <文件>` 传入路径选择；`--cancel-file`仅观察显式安装会话的停止标记。普通工具安装仍使用`--install-root/--payload-root`。
- 安装辅助程序必须启用 `factory-native-ctc`；Cargo二进制的required-features和`prepare-windows-native.ps1`均已改为这一特性，禁止以旧factory-media-only打包造成CTC检查缺席。
- Inno可选“准备本地模型”任务调用同一辅助程序，显示当前模型/下载量/检查结果，单独按钮取消模型准备；缺失/失败/取消不使基本App安装失败。下载权重不进入安装载荷；新权重默认放在用户所选安装位置的`models/<model-id>/`。载荷明确排除构建机的`omp-models.json`和模型目录。
- 发现按当前选择、既有清单、选定模型目录、明确额外候选和已知App/工具缓存顺序，不遍历磁盘。正式`dev.linewise/Linewise/workspace/settings.json`只读取preferences中的模型路径以复用既有文件；不写该设置或读取密钥。开发机target目录没有写入消费者默认列表。
- `.part`与最终文件在同目录；完成固定大小/SHA/兼容格式检查后，以不覆盖既存文件的hard-link发布并删除临时链接；失败/取消移除本次临时文件。下载目录附上游MIT许可和固定来源`source.json`。`omp-models.json`仅原子发布已验证路径，包含实际摘要/大小；非目录原版摘要的用户兼容文件标记`user-compatible/user-supplied`，不代用户声明来源许可。
- 普通启动的`runtime_paths`只读取`omp-models.json`及文件存在性，不扫描、哈希或联网。Flutter的非空用户路径永远优先；`local_model_explicit_clear_v1`中标记的明确清空优先于默认。按本轮用户已要求自动发现并采用对齐/Silero的意图，一次迁移允许旧空值且无标记时采用安装默认，不写回旧设置；历史上空值是否主动清空无法从旧格式分辨。新设置页的清空按钮在明确保存后写标记，以后启动不回填。保存设置或显式准备不会切换云/本地服务、启用CPU Whisper或改历史任务。新音频任务的Android/Windows两个入口均传入同一已选择的CTC与Silero路径，Rust负责冻结和规则。

### 已核实的分发来源

| 模型 | 固定版本/摘要 | 来源与许可 |
| --- | --- | --- |
| Whisper base-q5_1 | HF revision `5359861c739e955e79d9a303bcbc70fb988958b1`；59707625字节；SHA-256 `422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898` | https://huggingface.co/ggerganov/whisper.cpp/tree/5359861c739e955e79d9a303bcbc70fb988958b1 ，模型卡MIT；随下载附OpenAI Whisper MIT许可 |
| Silero | commit `066409f3d9db45a30d21dfcbf9147826ffdd7052`；2327524字节；SHA-256 `1a153a22f4509e292a94e67d6f9b85e8deb25b4988682b7e174c65279d8788e3` | https://github.com/snakers4/silero-vad/tree/066409f3d9db45a30d21dfcbf9147826ffdd7052 ，MIT；与本机已验证模型一致 |
| 英文CTC | `linewise-ctc-recovery-export-20261022-v1`；377856217字节；SHA-256 `00425739055e2357b9f76ddbaba10d5cb1232cbb6fb263390b084495cf456952` | 本机`english-ls960.onnx.export.json`与`scripts/export-ctc-model.py`确认由官方TorchAudio 2.7 LS960 checkpoint导出并嵌Linewise元数据；[官方模型页](https://docs.pytorch.org/audio/2.7.0/generated/torchaudio.pipelines.WAV2VEC2_ASR_BASE_960H.html)明确MIT再分发。上游.pth不作为客户端ONNX下载源；[已授权固定ONNX资产](https://github.com/vcorange-chan/linewise-models/releases/download/english-ctc-ls960-v1/english-ls960.onnx)；同版本MIT许可1086字节，SHA-256 `52412d7bc7ce4157ea628bbaacb8829e0a9cb3c58f57f99176126bc8cf2bfc85`，root已核实远端4附件摘要 |

CTC发布前审查资料保留在私有 `D:/Projects/Linewise-artifacts/maintenance/ctc-model-release-candidate-20261026`，登记本机权重与许可来源；它不属于公开发布内容。用户授权后，root仅发布独立模型ONNX、MIT、来源兼容说明、摘要文件并核实远端SHA；私有仓库、用户设置、音视频和private manifest未发布。
### 本模块定向验证（2026-10-26）

- `cargo test --offline --locked -j1 -p linewise-bootstrap --features factory-native-ctc --lib model_provisioning::tests`：6通过/0失败，显式外网Range测试默认忽略；覆盖兼容文件复用、普通默认读取不重检、原设置保留、受控流完整发布、许可/来源附带、摘要失败/断流/取消不留半成品、已有文件不联网。
- 显式 `approved_ctc_range_matches_verified_local_export --ignored --exact`：1通过/0失败；共享HTTP流只请求`bytes=0-47`，与本机已验证模型首48字节一致，未重复下载377MB。CTC远端全文件摘要由root发布流程核实，本模块不把Range等同于全文件下载验收。
- `environment::tests`：3通过/0失败；严格 `cargo clippy ... --lib --bin omp-setup -- -D warnings`最终通过。并行V6中间状态曾导致AcousticOnly不存在和too_many_arguments失败，相关实现完成后已收口复验；测试构建仍有既有candidate_media测试辅助函数dead_code提示，不影响生产lib/bin严格检查。
- Flutter模型准备/音频配置：8通过/0失败；既有设置初始化/控制器：23通过/0失败；控制器、设置页、新测试的analyze通过。覆盖安装盘模型目录、旧空值采用默认、明确清空保留、非空用户路径优先、服务路线不变与两音频入口CTC/Silero转发。
- 原始日志/编译/临时文件只写 `D:/Projects/Linewise-artifacts/validation/model-provisioning-20261026` 与D盘检查target。此模块未安装App、未运行真实制课、未改正式设置，也未打包或上传资产；Windows/Android实际安装与全量制课由root另行执行并记录。