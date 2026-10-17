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

## 完整 Android 学习流的可复用验收入口（待实跑）

`tool/native_validation.dart` 已去除 Windows headless 进程依赖，Android 使用应用内明确 loopback 分组夹具、实际 FFI/SQLite/系统解码/MediaKit/安全存储。`scripts/verify-android-workspace.py` 安装显式工具 APK、把彩色夹具校验后复制进 app 私有目录、启动 Activity，等待本轮独立 proof root；即使失败也保存报告、logcat、完整私有 proof tar 和可用 PNG，旧库/旧 outbox 不清除。该脚本当前仅语法检查通过，不能提前记运行通过。

构建目标为 `tool/native_validation.dart`，显式 `--target-platform android-x64`，并传 `--dart-define=LINEWISE_SMOKE_MEDIA=/data/user/0/dev.linewise.linewise_app/files/workspace-video-clock.mp4`。先运行 APK ABI 校验，再向脚本提供 `--adb <SDK adb.exe> --apk <该工具APK>`。工具使用本地分组夹具，不调用外部服务、不替代 SAF/保存对话框点击、ARM 真机、400MB 内存或正式发行签名验收。

### Android05 首轮实际运行（失败已保留）

2026-10-17 完整 debug 工具APK构建58.8s，未排除Flutter/Cargokit/插件。构建日志 `target/android-workspace-build-05.log` 只出现 x86_64-linux-android，显式单ABI不再额外编i686已实际确认。增强APK校验通过，FFI为17,405,504字节、ELF LOAD≥16KiB，所有native ABI均有对应Flutter/Rust且Whisper JNI存在。APK 137,721,917字节，SHA-256 `cfdecf397388490822e6db573e7282f1fc77afb0bf278514fa840e2e6704ef4f`；脚本核对已安装base.apk为同一SHA，API36/x64/4KiB页模拟器实际进入FFI。

本轮 `target/android-workspace-proof/20261017T100229Z-905b69b333ec` 在配置阶段被正确的独立模型守卫拒绝：`semantic verification requires an independent model`。是验收夹具误将rewrite/verify路由到同一模型，**不是产品守卫缺陷**；未进入完整学习流程。原APK、失败JSON、303KB私有proof tar及logcat均已归档，不覆盖、不重派原请求。工具现改为独立fixture-verify模型，并补明确rewrite/verify/translation及审查采纳按钮场景，仍需下一轮实际运行；不能把修夹具等同流程通过。

此APK不包含当时尚未挂载的0012文件接收协议；后端后续批次与本轮二进制范围分开。媒体代理随后target JNI为overlay实验，未将实验二进制当产品默认；下一次完整APK必须等媒体恢复默认JNI与后端稳定窗口。物理音频/内存/ARM真机的原有门未因这轮启动通过而改变。

用户本轮补充：400MB继续保留为优化目标，当前不作为六阶段继续推进的阻断条件；未达到的实测不能写成达标。完整学习链、正式包实测与稳定性优先，overlay/tiny等实验不得未经验证替换产品默认。

### Android05b：实际学习已进入，截图方式需平台适配

固定ad93c41与恢复默认JNI的完整debugAPK35.7s构建、校验及安装成功。SHA-256 `eb0cd248c17d90619e437ac7434a54f5a5535f3703af84dc60a2c1e514ada019`，137,722,686字节，FFI17,752,488字节且LOAD≥16KiB。`target/android-workspace-proof/20261017T102158Z-7ee4633ebd91` 已通过实际字幕HTTP夹具导入、系统媒体准备、原件不变、1.25x、AB三次回跳（最大266ms）、句边界clean真实外轨、SQLite关闭重开书签及听写入复习。最终audio-pts八次均100ms，300→480ms稳定增量均0，80ms音频目标未达。

随后Android Player.screenshot返回null，工具原先将其作为必需解码帧而中止，尚未跑到四档/设置/审查采纳。该失败不是业务进程自行崩溃；原包/本地proof tar/JSON/logcat均保留。后续工具加入ADB真实display screencap握手：保持可见Texture拍屏，原生PNG API是否可用单独记录；截图方式限制不再阻断后续学习项。修复仍待下一完整包实跑，不使用排除Cargokit的方法冒充最新整包验证。

### Android05c检查点：功能已分项通过，黑屏与新增夹具未收口

完整构建66.9s，固定b4ef1f1后端和默认JNI；APK137,723,690字节、SHA-256 `b390ed2c106b4ab08cd95897c887e6a55ff47a9bb0b8939c9e2ef62e668b7f70`，强ABI/FFI16KiB检查通过。归档 `target/android-workspace-proof/20261017T102809Z-485b89135e77`。ADB真实拍屏握手已经执行，但 `study-video-device.png` **视频区域实际为黑色**；彩条源已在Windows独立帧验证，不能把黑区或握手成功算Android可见视频通过。logcat有EGL_BAD_ATTRIBUTE，后续需结合原生vid/vo/codec等属性定位Surface/渲染。

本轮四档评分、保持率93%/日安排0/0及普通设置新controller重启、密钥安全存储/分离、零安排仍可手练、空音轨暂停、已练习课程修订并存/旧课保留/原PCM复用均通过。最终音频位置仍八次100ms，精度目标未达。新增prepare审查夹具被设置测试刻意保存的空profiles影响，导入未切换新课，故后续断言拒收；工具已在新provider请求前恢复明确fixture配置并补导入notice/raw_text检查，修复待05d完整运行，不能记完整链通过。

媒体代理轻量复核同一APK：许可证assets字节1099/hash匹配，Whisper x64库与恢复默认产物相同且overlay=null；公开签名验证成功、debug=true。此为完整调试包证据，不是正式发行签名或ARM真机证明。

### 05d模拟器渲染兼容方案（已实跑，未修复）

一手上游记录：[media-kit #1343](https://github.com/media-kit/media-kit/issues/1343)，API36.1/Windows下同类EGL_BAD_ATTRIBUTE与黑屏，公开对照通过mediacodec_embed直接Surface输出绕开guest EGL。当前本机Flutter3.47.7/Dart3.13.5，锁定media_kit1.2.6、media_kit_video2.0.1、media_kit_libs_android_video1.3.8；并非假定与上游全部版本相同。

MainActivity既有dev.linewise/media薄通道新增isEmulator，单点依据Build.FINGERPRINT generic前缀、HARDWARE goldfish/ranchu或MODEL sdk_gphone；本机实际ro.hardware=ranchu、model=sdk_gphone64_x86_64。仅识别为模拟器时VideoController设置vo=mediacodec_embed/hwdec=mediacodec，真实设备仍用默认配置；规则不散到页面或Rust业务。收证脚本记录硬件/模型/fingerprint，工具记录原生vid/vo/codec等属性，识别和后端均可复核。仍使用原彩条资产及ADB真实拍屏，显示未实际确认前不记修复通过。

完整05d构建61.2s、强ABI/FFI校验与安装成功，固定cff513b后端；APK137,721,953字节、SHA-256 `588b796b3c58d0dfb26e6d500ade28004adcb537ae01cb6e180581d9af4c8524`。归档 `target/android-workspace-proof/20261017T103950Z-ef70bddd3bbc`。实际current-vo=mediacodec_embed、vo-configured=yes，证明模拟器分支运行；但vid=no，codec/params/hwdec为空，ADB视频区域仍黑。不能由上游其他编码的成功推断本MPEG-4成功。

四档/设置重开继续通过，audio-pts八次均100ms仍未达精度门。空音轨检查得到pause=no、300/480ms位置均510ms，虽时钟稳定但不满足明确暂停状态，因此失败保留；不能把时钟不动放宽成状态隔离成功。工具在此断言中止，prepare/diff/采纳尚未执行。下一轮仅将这个已知错误记录后显式共享pause，以便继续收后半链证据，错误门不变。原生异步旧Tick跨课/代问题将按共享Clock/Ended契约另批修复。

05e准备新增mpv debug日志（仅验收工具开启，产品默认error）、track-list，并增加同源H.264 baseline的独立文件/属性/ADB图对照。MPEG-4原件和失败不替换；H.264即使通过也只证明该编码对照。工具/平台定向Dart analyze已终态无问题，实际对照尚未运行。

### 05e：编码故障已定位，正确规则拒收短审查夹具

完整构建55.7s、ABI/FFI检查与实际安装成功，固定5c9ac0c（含原子设置发布）；APK137,735,417字节、SHA-256 `565beea6bfaa70d19aac89eea529a1983106ad3799326215f23b8cb421cce951`。归档 `target/android-workspace-proof/20261017T105038Z-e629ff30a911`。debug原生日志明确：mpeg4_mediacodec报Unsupported or unknown profile、MediaCodec failed to start；回退yuv420p无法转换到mediacodec_embed，最终Could not initialize video chain，vid=no。当前模拟器该编码路径不支持，不能把问题笼统归因Surface或声称已修复；新H.264对照尚未跑到。

本轮实际HTTP导入/翻译成功；rewrite删“um hello world”的um为1/3，超过共享20%改动率，正确回退并显示“修改超出允许范围，已保留原句”。工具要求diff/无据建议的断言因此拒收，不是产品守卫错误。下一轮改用八词句删一个填充词（12.5%），不改生产规则、不重派旧UUID。原始响应与失败proof已归档。八次终态音频误差100ms、空音轨pause=no/540→540的已知失败继续记录，设置重启/安全存储分项通过。整条新增采纳/导出/H.264链尚未完成。

### 05f：独立H.264显示与完整审查导出链已收证

完整构建27.3s、强ABI校验及安装成功；APK137,731,849字节、SHA-256 `90ce97847aacb6d046c1dbb3f87218b89c6e9ccdbd483bd8aca412d781a32bb2`。归档 `target/android-workspace-proof/20261017T105441Z-4cd216ef9e09`，报告到达completed_at。H.264与审查导出是独立try场景，失败不吞、分别记错误，不再互相阻断收证。

`study-video-h264-device.png` 已亲自查看，真实ADB屏幕清晰显示彩条；原生vid=1、codec=h264、hwdec=mediacodec、vo=mediacodec_embed，内置AAC未选中而外部raw.wav选中。这只确认该H.264编码在此模拟器路径显示正常；原MPEG-4截图仍黑，不概括为所有视频格式修复。

八词删一词的明确夹具经真实原始响应链，rewrite2次、独立verify1次、translate2次；审查页实际“采纳文字建议”按钮执行后保留完整raw_text，clean_text只删um。共享课程JSON实际写入并核验material_id/raw_text；TXT阅读降级通过。四档/设置重启/安全存储/日安排/书签/修订保留的既有分项继续通过。系统SAF/保存对话框点击、ARM真机与正式发行仍未由工具证明。

本报告仍有且仅有3个已知失败：8次终态100ms、原MPEG-4轨禁用、空音轨pause=no且543→543稳定；因此status仍为failed，不称整轮全通过。下一批将迁移带generation的Clock/Ended与原生范围执行，旧Tick竞态与物理音频精度分别验证，不用新显示成功冲抵它们。
