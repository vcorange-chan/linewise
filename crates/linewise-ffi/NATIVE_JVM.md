# 同步 JNI 传输接续

2026-10-17。本模块只负责 Rust/JVM 传输，不包含业务流程、停止证明或 Android 任务装配。

Android-only 固定 `jni=0.21.1`，宿主测试使用相同版本的 invocation feature。生产保存 JavaVM 和类 GlobalRef，每个 worker/cancel 线程独立 scoped attach 和 local frame；新附着的线程随 guard detach，原已附着的线程沿原 owner 生命周期。不跨线程保存 JNIEnv，不持有 Activity。类由 Kotlin 调用私有 registerNative 注册，避免在原生线程使用 FindClass 查应用类。相同类重注册幂等，不允许替换尚可能被活动调用持有的类。

固定 Kotlin 面：`NativeStageRunner.registerNative(): Boolean`、`executeStage(String): String`、`cancelStage(String): Unit`、`releaseStage(String): Unit`。执行输入为 `{version:1,stage_key_json:<Rust生成的原串>,record:<NativeStageRecord>}`。取消和释放使用同一原串，Kotlin 不重写任务身份生成规则。注册不加载模型、不读源文件、不发送请求；本批没有把注册接到 Activity 或把 execute 接到 worker。

长调用前释放注册短锁。cancel 只是通知，不产生 stopped 布尔；release 只在整个调用和 Rust cancel watcher join 后丢弃 broker 墓碑，也不是停止凭证。JavaException 会在原线程清除 pending exception，正文、路径和原文不进入错误结果或日志；它仍是清理未知，不能因为 JNI 返回而构造 NativeStopProof。后续可信 adapter 必须独立核验 Kotlin 清理收条、完整原件及真实停止，异常时继续 drain/保留执行槽。

显式宿主验证：设置 `LINEWISE_JVM_TEST_HOME` 为已安装 JDK，再运行 `cargo test -p linewise_ffi --lib native_jvm::tests::synchronous_jvm_call_retains_ownership_through_cancel_and_clears_exceptions --offline -- --ignored --nocapture`。测试真实启动 JVM，启用 `-Xcheck:jni` 并编译 Git 内 Java fixture：Rust worker 同步调用保持阻塞、另线程取消返回而活动计数仍为1、提前 release 被拒、真正返回后活动归零且 release 可用、Java 异常后后续 Unicode/组合字符调用正确，重复注册保持原类。该项实际通过，约1秒；普通回归明确 ignore，不把跳过当通过。

Android x86_64 与 aarch64 两目标已用 NDK 28.2 的 clang/llvm-ar 实际 cargo check 通过。初次未指定 Android CC 导致找不到 clang，指定后受限临时目录重命名失败；保留 `target/native-jvm-android-sandbox-failure.log`，允许已安装 NDK 使用正常临时目录后终态通过。编译检查不是 Android 链接、APK、JNI 模型运行或生命周期验收。当前尚未装配 NativeStageRunner、前台服务、原生任务 driver 或新 Android 导入路由，下一批逐项补齐。
