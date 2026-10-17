# Android 平台验证

本记录区分交叉编译、模拟器验证与真机验收；2026-10-17 首轮构建已成功，双 ABI 修复验证继续执行。

## 可复现入口

在 `apps/linewise_app` 中运行 `flutter build apk --debug --target-platform android-arm64,android-x64 --no-pub`。Flutter SDK 需有写缓存权限，首次构建需要下载 Gradle/Maven、Dart Cargokit 和未安装的 Rust target。不要并发启动另一份 Flutter 构建或绑定生成。

在仓库根运行：

```powershell
./scripts/verify-android-apk.ps1 -ApkPath apps/linewise_app/build/app/outputs/flutter-apk/app-debug.apk -RequiredAbis arm64-v8a,x86_64
```

该脚本直接读取 APK，要求指定 ABI 中确实包含 `liblinewise_ffi.so`，验证 ELF 架构与每个 LOAD 段至少 16 KiB 对齐，拒绝存在 Rust ABI 却没有对应 Flutter 引擎的包，并输出 APK SHA-256。它不把文件存在当作 FFI 可调用证明。

## 环境实证

- Flutter：`C:\Users\1\flutter-sdk`。
- Android SDK：`C:\Users\1\AppData\Local\Android\Sdk`，已安装 API 31/33/34/35/36/36.1/37，NDK 28.2.13676358。
- Java：Android Studio JBR OpenJDK 21.0.9；应用 Java/Kotlin 目标 17。
- 当前 Gradle 9.3.1、AGP 9.1.0；Rust 插件仍声明 AGP 7.3.0，由应用解析统一版本，是否兼容以真实构建结果判断。
- 首轮 arm64 Rust 动态库已真实交叉编译成功；NDK `llvm-readelf -l` 显示 4 个 LOAD 段对齐均为 `0x4000`。
- 无 USB 设备。现有 AVD `Medium_Phone_API_36.1` 已通过 WHPX 无窗口启动，`emulator-5554`、API 36、x86_64、4 KiB 内存页、1080×2400 / dpi 420，`sys.boot_completed=1`。

## 已修复

- `INTERNET` 原先只在 debug/profile 清单中，正式安装模式无法使用自配服务；现已声明在主清单。
- 忽略 Android Kotlin 编译器会话缓存，避免将机器缓存提交至 Git。
- Cargokit debug 会额外打包 x86/x64 Rust 库。首轮单 arm64 Flutter APK 因此错误宣称支持 x64，模拟器虽然安装成功，却出现 `libflutter.so is for EM_AARCH64 instead of EM_X86_64`。应用 `ndk.abiFilters` 现跟随 Flutter 的 `target-platform`，避免只含一部分运行库的虚假 ABI；APK 守门同时覆盖这个反例。
- 发现 Cargokit Windows 批处理吞掉 Dart/Rust 失败退出码：第二轮日志有 Rust 编译失败，Flutter 却报告 Built 并返回 0。已显式保存/返回退出码，pub get/kernel 编译失败也立即退出；真实无效命令反例返回 1，不再伪造成功。

## 首轮产物实证

- `flutter build apk --debug --target-platform android-arm64 --no-pub`：434.5 秒成功，88,175,608 字节（debug 首次全量，包括依赖初始化）。
- 包内 Rust 库实际 strip 后：arm64 4,939,768 字节，x64 5,544,576 字节；两者 ELF LOAD 对齐均至少 16 KiB。
- SDK `zipalign -c -P 16 4` 返回 0；`aapt dump permissions` 已确认主清单 `android.permission.INTERNET`。
- 首次安装成功后的 ABI 错误已如上定位；不把安装成功或 Activity 启动返回 ok 当作 Rust/Flutter 启动成功。
- 双 ABI 重构过程中与 provider 依赖写入并发出现 `httpdate` 依赖声明瞬态；provider 已补全依赖。该轮最终 APK 因旧批处理吞错，**不作新代码构建证据**。ABI过滤修复与 Android MediaExtractor 薄桥接入后，需待共享 Rust 批稳定统一重新构建验证。

## 尚未通过的验收

- APK 构建、包内 ABI/ELF/ZIP 对齐与模拟器启动待本轮产物验证后更新。
- 模拟器启动与 Rust 握手不等于真实媒体、SAF 导入、密钥存储、后台恢复、四小时性能及真机听辨验收。
- 当前 release 仍使用 Flutter 模板 debug 签名；未配置正式签名和发行身份，不能将其称为正式发行包。
- 真机 16 KiB 内存页加载与 Android 静音渲染 spike 需要对应设备/媒体实现；当前 4 KiB 模拟器不能替代。

## 系统媒体底座实测

媒体模块提交 `a9380a3` 已在上述模拟器通过框架原生 Instrumentation：真实 AAC 视频系统解码 48,128 帧；同一 Rust 渲染器端内渲染后保持帧数、19,200 个预期静音帧全部为零，Windows/Android 输出字节一致。详细测量与复现见 `crates/linewise-media/android/`。应用侧已接入 main/androidTest sourceSets、runner 和 `dev.linewise/media` 薄通道，所有判分/静音规划仍在 Rust。

该媒体专项主/测试 APK 构建明确排除了当时正在修改的 Cargokit FFI 任务；Kotlin/Manifest/ABI配置编译通过，**不能当作最新完整 Flutter/Rust APK 成功证据**。全应用原生握手、播放与最新版 FFI 待六页接线后统一验证。

## 2026-10-17 完整客户端打包复核补充

媒体专项代理完成不排除 Cargokit/Flutter 的完整 Android x64 debug 构建与首帧/FFI握手，但 ZIP 复核发现 arm64 的 Rust/Whisper 库混入，只有 x64 Flutter engine。此前 Gradle 的 `abiFilters +=` 未清除 Flutter 插件预设的三个 ABI，故不能将此 APK 称为可分发包。现改为先 clear 再指定目标；APK 校验脚本也扩大为每一个 native `.so` 所属 ABI 都必须有对应 Flutter engine 与 Rust bridge，并支持 `-RequireWhisper` 检查本地 ASR JNI。修复后的 APK 仍需重新打包、校验和实际安装，当前只保留既有 x64 专项证据，不补记 ARM 真机通过。

修复后完整 x64 debug main/test 已重新构建并安装：111653302 bytes，SHA-256 `2201e8c59c238a6e04df07d3131d6dfb510483233bd7121bc5d0826289c0ae9b`。增强校验 `-RequiredAbis x86_64 -RequireWhisper` 通过（所有 native ABI 均有 Flutter/Rust 配套，FFI LOAD 16 KiB，Whisper JNI 存在）；首帧和实际 Rust 映射通过。它仍不是 ARM 真机或正式 release 证明。媒体代理的全 App ASR 内存另有未达 400MB 的记录，以其证据为准。

Cargokit debug 之前无条件追加 i686/x64，显式单 ABI 构建也会做无关编译。后续脚本已改为仅无显式 target-platform 时添加模拟器 ABI，并去重；具体单 ABI debug 构建仍需下一次构建日志确认，不根据 profile 构建提前认定这条 debug 分支验证通过。
