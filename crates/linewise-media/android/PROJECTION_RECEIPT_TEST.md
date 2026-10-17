# 新版坏投影原件的标准只读取证

这是独立测试源集 `projectionReceiptTest`，不是产品入口。旧 `releaseReceiptTest`、其构建器、校验器及已归档收条保持原字节。第一批完成宿主控制验证；2cf 默认入口加载失败单独留存，后续 96e 已实际修复默认加载，并完成旧任务取消保全及一次独立坏窗口原件保全/严格拒收，见文末独立设备结果。

新测试使用标准同签名 release Instrumentation，目标保持不可调试。下一轮构建源码固定为干净提交 `96e59923e5fa1f97d9800f2bf631ac282d01e318`（上一轮 `2cf8eb6e8465a0540a3beb378ed9ca3fa5e27b53` 的包与收条原样保留），但只有取得该候选 APK 的精确 SHA 后才允许构建测试 APK。测试和目标均核开发证书，不能据此称正式发行签名已验收。

## 输入与读取范围

- 必填目标 APK SHA、旧任务预期状态 `needs_manual` 或 `cancelled`。
- 固定旧 Task7：`01a14b24-9429-7b36-9938-7d51d077fd41`。只在明确预期旧任务已取消时允许额外提供一个不同的 UUID v7，读取该新短窗测试任务。
- 旧任务核 94 个 accepted 原件、游标 94 / 45120000、原件文件 SHA 与取消前收条一致。读取取消后的事实不等于恢复完成，不能修改或迁移旧前缀。
- 新任务核模型实际文件 SHA（`422f1ae4…01a8898`）与 plan/request 一致；PCM canonical 路径限本 App files，实际全文件 SHA 与 plan/request 一致。按 RIFF chunk 读取真实 480000 帧 payload，要求 SHA `040efdd1…4d5ed01`、PCM16 / 16000 Hz / mono，允许容器头不同；文件读取前后哈希不变。新任务只允许预期独立 480000 帧、16000 Hz、单声道、英文、independent、新 recipe 的坏窗结果：NeedsManual、原件 1 个、accepted 0、无 manifest。核 v2 信封的原始 response 字节 SHA、完整标记及固定窗口；坏投影须无顶层 `segments`。
- 坏投影只输出各句段原始 tick、原文字节长度及 SHA，不输出正文或十六进制原文字节。此测试不是正确率评估，也不修改字幕证据。

测试以 `OPEN_READONLY` 打开 SQLite；DB 与 WAL 的读取前后字节须相同，SHM 是否变化单列。发布的原件文件在读取前后复核 SHA。标准 Instrumentation 可能重启目标进程，不作为 same-PID 生命周期证明。它不调用取消、Resume、模型或外部服务，不装目标 APK，不放开 `run-as`，不清数据。

## 顺序

1. 新候选构建方交付 APK、manifest、精确 SHA 及双 ABI 新 JNI 身份。
2. 按已授权更新目标 APK，先用只读测试核原 Task7 未变。
3. 使用现有真实页面取消我们自建的旧 Task7，保留原件；再只读核取消事实及 94 原件/游标未变。
4. 新 UUID 从精确原窗 PCM 创建独立任务。只有任务实际结束、FGS 已退出后，才读取新坏投影原件；若实际引擎结果不同，保留事实，不为匹配此 oracle 重推或修改原件。

构建命令使用实际 C 盘源码路径，无短盘映射。`build_projection_receipt_test.py` 要求 `--target-apk`、`--expected-target-sha`，只构建标准 `assembleReleaseAndroidTest`，单 Gradle worker / 单 Cargo job，并记录所有 tracked 源的前后 SHA。`verify_projection_receipt.py` 要求精确测试 APK SHA、目标 SHA、原 Task7 before 收条和显式状态；安装范围仅 `.test` APK。

## 已完成控制验证

不可变记录：`target/projection-receipt-controls/20261017T201754Z-339c1958fff2/summary.json`。实际新 Java runner 对 API 36 编译成功，其纯静态输入/信封控制 21 项、Python 参数控制 3 项通过。校验原响应 SHA、错 key/plan/window、非法 hex、存在 `segments`、非零宽结果、错误实际模型、错误 plan 模型 SHA、PCM 整文件不匹配及整文件身份匹配但原 payload 被改动等拒收边界。原归档 3 个工具源哈希保持不变。

这些宿主控制没有执行 Android SQLite、标准 Instrumentation 或私有数据读取，不能代替新版 APK 的实际设备验证。新版六源 recipe 已改变，测试不能使旧 Task7 的 94 个前缀在新 recipe 下续推。

## 首轮新版包与设备结果（2026-10-18）

后续实际标准 release test APK 已成功构建（Gradle 54 秒），775 个 tracked 源前后不变，测试源码未变。测试 APK SHA `c6ea36c9e64724f88e93c7f7bc036c914ed870758a2695f977df5d57f3ec8178`；签名、targetPackage 与只含新 runner/test R/编译器 outline 的类门均通过。

新版目标 APK SHA `594b29c59693adc4dbd4c3af36d3b34f023d286a93f14f75a076d9e40fb2323c` 已实际 `install -r`，安装后 base APK 字节匹配，UID 10316 保留，不清数据。随后标准只读 Instrumentation 实际通过：旧 Task7 保持 NeedsManual/asr/gen1，94 个 accepted 原件与前收条逐个 SHA 相同，游标及链不变，读取期间 DB/WAL/SHM 都未变。本次标准测试自身可以重启进程，不是 same-PID 生命周期验收。

之后默认页面启动失败，显示未就绪及仅浏览；一次不清数据的冷启动仍失败。实际 logcat 为加载 `libUNKNOWN.so` 失败，同一固定源码的生成 loader stem 为 `UNKNOWN`，默认 `main.dart` 调用无显式库覆盖的 `RustLib.init()`。本轮没有取消旧任务、创建新任务或运行模型，也没有用组件测试替代默认页面结果。

完整不可变证据见 `validation/android-failed-projection-startup-20261018-01.json`。旧任务及原件保持现场，等待默认加载配置修复后的新包复验；新 JNI 只完成打包身份验证，尚无本轮坏窗口实际 App 推理通过证据。

## 默认加载修复后的工具准备（历史阶段）

只读构建器与校验器的固定源码绑定改为 `96e59923e5fa1f97d9800f2bf631ac282d01e318`；必须由打包方交付该版本精确目标 APK SHA，再构建新的标准 release test APK。Java runner、原窗口/模型身份及旧 Task7 范围不变，旧 2cf 构建和失败记录不覆写。

顺序改为先更新目标并验证默认 Launcher 实际就绪/资料可读，再用标准测试核旧 94 原件。通过后才使用真实页面取消旧自建 Task7，核其原件/游标未变，随后创建独立原坏窗口的新任务。工具准备阶段尚未取得新版 APK，因此该阶段未提前记设备步骤成功；随后实际结果独立列于下节。

## 96e 默认入口与坏窗口实际验证（2026-10-18）

目标 APK `f5197594c4cb45482d7576c2a66ca01a2c9e05d25d395aba92bc15744261ad2c` 已实际 `install -r`，保留 UID 10316 和数据。默认 Launcher/main.launch 无显式库覆盖，真实页面显示“已就绪”，已有课程列表加载，旧阅读稿原文 253 UTF8 字节及 SHA `4305f849…ea4a` 在阅读页可见。这里只验证既有课程查询/UI，不移记新的 getMaterial DTO。

96e 标准 release test APK 构建 36 秒成功，802 个 tracked 源前后不变；其原字节仍为 `c6ea36c9…ec8178`，新构建收条绑定实际目标 f519/source96。旧 Task7 先只读核 94 原件，再通过真实进度页点一次“停止此任务”，核 Cancelled/gen1。跨取消操作，94 份原件文件 SHA、游标 94/45120000、链及 native 停止收条保持不变；没有 Resume 或迁移旧前缀。取消当然改变业务状态和 DB，DB/WAL 不变仅指每次只读收条自身的前后比较。

随后从真实 SAF 选择自建的原窗短副本，默认“无字幕 · 本地识别”按钮只点一次，独立 UUID `01a14ba6-881c-7791-8cd1-08906d4a625b`。真实数字 trace 仅一次新 `next_start`，窗口 `[0,480000)`；模型实际文件 SHA `422f1ae4…01a8898`，PCM 整文件 SHA `36aa3e9e…57b39ea`，原 payload SHA `040efdd1…4d5ed01` 均由标准同签名测试实际读取并绑定 request/plan。

实际原件 1299 字节已保存为发布文件与 SQLite raw，SHA `7736bf1be9bf64fa2aec3f6c165050f30b22790b823f171ca09f446029a34835`；v2 response 原字节 SHA 通过核验。`failed_projection.version=1` 保留 4 段，原段 1 的 ticks 为 `700→700`，原文 10 字节、SHA `0ff0445f…6adb`；不输出正文。顶层没有 `segments`，Rust 严格拒收后为 NeedsManual/asr、accepted 0、cursor 0、无 manifest。decode 和 ASR 均为 Stopped 且有停止收条，实际前台服务从处理中存在到终态自动消失；此自动退出证据在 Instrumentation 之前取得，测试没有显式 stop/finally 清理。

最终标准只读调用 DB/WAL 字节不变，SHM 发生变化单列；标准 Instrumentation 可能重启进程，不用它证明 same-PID 生命周期。完整证据见 `validation/android-failed-projection-default-20261018-02.json`。本轮证明坏结果不丢原件且仍严格拒收，不表示该音频已成功制课，更不表示旧四小时任务或旧 94 前缀恢复完成。
