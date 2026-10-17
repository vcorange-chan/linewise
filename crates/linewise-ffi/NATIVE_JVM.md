# 同步 JNI 传输接续

2026-10-17。`native_jvm` 模块只负责 Rust/JVM 传输，不包含业务流程或停止证明；私有 `native_stage_adapter` 的可信收条转换见下文。当前尚无 Android 会话/任务装配。

Android-only 固定 `jni=0.21.1`，宿主测试使用相同版本的 invocation feature。生产保存 JavaVM 和类 GlobalRef，每个 worker/cancel 线程独立 scoped attach 和 local frame；新附着的线程随 guard detach，原已附着的线程沿原 owner 生命周期。不跨线程保存 JNIEnv，不持有 Activity。类由 Kotlin 调用私有 registerNative 注册，避免在原生线程使用 FindClass 查应用类。相同类重注册幂等，不允许替换尚可能被活动调用持有的类。

固定 Kotlin 面：`NativeStageRunner.registerNative(): Boolean`、`executeStage(String): String`、`cancelStage(String): Unit`、`releaseStage(String): Unit`。执行输入为 `{version:1,stage_key_json:<Rust生成的原串>,record:<NativeStageRecord>}`。取消和释放使用同一原串，Kotlin 不重写任务身份生成规则。注册不加载模型、不读源文件、不发送请求；本批没有把注册接到 Activity 或把 execute 接到 worker。

长调用前释放注册短锁。cancel 只是通知，不产生 stopped 布尔；release 只在整个调用和 Rust cancel watcher join 后丢弃 broker 墓碑，也不是停止凭证。JavaException 会在原线程清除 pending exception，正文、路径和原文不进入错误结果或日志；它仍是清理未知，不能因为 JNI 返回而构造 NativeStopProof。私有 adapter 只转换严格匹配的可信 Kotlin 清理收条；完整原件及落库/释放顺序仍由共享 driver 核验。

显式宿主验证：设置 `LINEWISE_JVM_TEST_HOME` 为已安装 JDK，再运行 `cargo test -p linewise_ffi --lib native_jvm::tests::synchronous_jvm_call_retains_ownership_through_cancel_and_clears_exceptions --offline -- --ignored --nocapture`。测试真实启动 JVM，启用 `-Xcheck:jni` 并编译 Git 内 Java fixture：Rust worker 同步调用保持阻塞、另线程取消返回而活动计数仍为1、提前 release 被拒、真正返回后活动归零且 release 可用、Java 异常后后续 Unicode/组合字符调用正确，重复注册保持原类。该项实际通过，约1秒；普通回归明确 ignore，不把跳过当通过。

Android x86_64 与 aarch64 两目标已用 NDK 28.2 的 clang/llvm-ar 实际 cargo check 通过。初次未指定 Android CC 导致找不到 clang，指定后受限临时目录重命名失败；保留 `target/native-jvm-android-sandbox-failure.log`，允许已安装 NDK 使用正常临时目录后终态通过。编译检查不是 Android 链接、APK、JNI 模型运行或生命周期验收。当前尚未装配 NativeStageRunner、前台服务、原生任务 driver 或新 Android 导入路由，下一批逐项补齐。

## 私有 NativeStagePort 适配

`AndroidNativeStagePort::from_bridge(Arc<JvmStageBridge>)` 注入已存在的 bridge；`registered()` 仅克隆当前已注册对象，不注册类、不加载模型、不碰源文件。模块仅在 Android 或单元测试编译，未接 FFI Session/公开 JSON route，FRB 仍只扫描 `crate::api`。

私有返回必须显式包含 `key/status/outcome/artifact/code` 五字段（artifact 可为 null），完整 NativeStageKey 与原许可相同，状态/结果/稳定错误码组合符合当前 Kotlin 协议。严格 serde DTO 直接解析，拒绝未知或重复字段、错误类型、错 key、无效文件描述及矛盾收条；128KiB 只限制小型收条，不传输或截断识别 raw。code 使用固定枚举，Kotlin 若新增 code 须与 Rust 同批更新，不接受任意异常正文。

只有来自这条私有同步调用、匹配原 key 且 status=exited 的可信清理收条，才可转换为 `NativeStopProof::after_actual_exit`。JavaException/Unavailable/无效返回/unknown 全部无 proof；unknown 若带合法产物可先交 driver 保全。取消、释放继续使用原 serde key 字节，不以其返回值判断停止。

当前 Kotlin 没有独立可靠的清理完成查询。因此 cleanup 未知时 `wait_for_exit` 保留同一调用栈、park 等候，不轮询/重调 execute、不从超时/取消/唤醒制造证明；普通 shutdown 无权绕过该等待。实际应用进程终止后，恢复仍需单独可信进程死亡证明，当前适配器没有实现这项能力，不能宣称未知清理恢复或完整 Android 后台任务已完成。

宿主八项无模型单测覆盖 Unicode 描述、正确退出、未知清理仍保全产物、取消/失败分支、完整 key 各字段、缺失/未知/重复字段及嵌套重复、坏类型/收条矛盾/超大收条、四种 JNI 传输错误。FFI all-targets/all-features 严格 Clippy 已通过；这些解析回归不替代 Android Runner、模型或应用生命周期实测。

本批 adapter 再以 NDK 28.2、显式 API23 clang/llvm-ar 执行 x86_64-linux-android 与 aarch64-linux-android all-features/offline cargo check，两项终态通过。初次 x64 仍遇 sandbox 默认临时目录的 ring 汇编 rename 拒绝；本轮将 TEMP/TMP/TMPDIR 同时设为工作区 `target/android-adapter-temp` 后两 ABI 均成功，无需本轮升权限。这只是实际编译检查，不是 APK/Runner/模型实测，亦不改变正式包的 minSdk 或编译配置。
