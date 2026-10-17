# Android 本地语音识别

`LocalWhisper.transcribeRaw(modelPath, audioPath, language, cancelled)` 使用已明确选定的本地 GGML 文件和 PCM16 WAV，返回 UTF8 `ByteArray`。JNI 不使用 `NewStringUTF` 搬运正文，避免 emoji/非 BMP 字符在 modified UTF8 中损坏；文件路径显式从 UTF16 编码为标准 UTF8。调用方先持久化原始字节，再交共享 Rust `parse_whisper_response` 验证，Dart 不转换成另一份业务字幕。

CPU 运行库固定官方 whisper.cpp v1.9.5 commit `d1be6fde11ac6e0407606b4e42fe72d34add8037`；关闭 GPU、OpenMP、FFmpeg 和依赖宿主 CPU 的编译选项，不假设 Android 设备有额外 SIMD 指令。模型不随 APK 打包，构造及启动不下载模型。显式选择的模型文件缺失或 JNI 未安装时返回错误。

处理有界：每次最多读取 30 秒 PCM，流式下混单声道，窗化 sinc 低通重采样至 16kHz，再调用同一上下文推理。所有时间戳加回原时间偏移。词戳缺失/乱序/非正区间/跨越句边界时不给伪造词级证据，保留原句而清空该句 words。BPE 碎片合并为有效 UTF8 后才输出词；无空格语言的细粒度词戳、30 秒窗口边界精度仍待单独质量夹具，不将一次英文合成语音通过视为全语种认证。

取消通过共享 AtomicBoolean 监测线程进入 native 原子标记，ggml abort callback 停止推理。上下文、文件和任务登记均有作用域回收。原始响应最大 16MB；音频最多 4 小时；不会将整片解码音频或浮点音频载入内存。模型自身内存仍随型号变化。

## 构建与模型准备

显式运行 `prepare_whisper.py` 获取/验证固定源码；脚本拒绝错误 commit 和被改动的源码。可用已装有 PyTorch 的 Python 运行该脚本的 `--convert-model <已有small.pt> --whisper-assets-root <包含whisper/assets的父目录> --output-dir <输出目录>`，调用官方转换器输出 `ggml-model.bin`。它不下载模型。

运行 `build_whisper.py --sdk <Android SDK路径> --abi x86_64 --abi arm64-v8a`。NDK CPU 静态依赖合入单个 JNI `.so`，16KB ELF 页对齐；输出在仓库 `target/media-android-jniLibs/<abi>`，Gradle sourceSets 已引用该目录。没有覆盖 Flutter 的原生 CMake 入口。`--quantizer` 额外构建官方离线量化工具（不入 APK）。模型转换/量化都生成新文件，不覆盖原件。

第三方许可见 [licenses/whisper.cpp-LICENSE.txt](licenses/whisper.cpp-LICENSE.txt)；官方源码和发布记录见 [whisper.cpp v1.9.5](https://github.com/ggml-org/whisper.cpp/releases/tag/v1.9.5)。

## 2026-10-17 实证及未通过门

用户已明确当前优先级：400MB数值继续保留为项目优化目标，记录所有超标事实；x86_64模拟器profile结果不代表ARM正式包，也不据此阻塞六阶段后续开发。本轮无收益实验归档后，停止连续模型/内存实验，先推进完整学习链与可复现release构建、目标设备稳定性验收。这里不修改冻结设计中的400MB数值，也不把超标改写为达标。

- 两个 ABI NDK 编译及 strip 成功。恢复默认上游初始化后 x86_64 2,043,192 bytes，arm64-v8a 1,755,592 bytes，不含模型，也不依赖额外 FFmpeg `.so`。JNI SHA256 为 x86_64 `eb5f52c737db7c5e729cc9551080343227c31b9dccac87d25266489d0a8a9c38`、arm64-v8a `6e4d7ecdb3f007cee59253b914689bcee31b04c47e93cdbc7b5aa986983ceba5`；增加的常量元数据标识 `decoder_init_overlay=none`。该默认构建本轮只验证编译恢复，设备实测如下分别记录；arm64仍缺真机运行证据。
- API36.1 x86_64 模拟器实际推理：现有 small.pt 经官方转换得到 487,601,967 bytes GGML；22.05kHz、6.76 秒 Windows 本地 TTS 英文，经 JNI 内重采样后返回 1 段 15 词，37.218 秒。emoji 文件名路径正常。
- 原始 JSON 文件保存在 `target/media-android-proof/asr-response.json`；真实共享 Rust 重解析和词戳验证测试通过。
- 真实 JNI 取消：250ms 后设置同一取消标记，模型加载/推理停止且上下文释放，4,821ms 返回 CancellationException；设备 runner 通过。复跑正常推理39.884秒、15词、峰值746,168KB。
- **small F16 和 small Q4 均未通过 Android 400MB 设计门。** 不能把本地运行成功当作手机内存达标。
- 该项是 JNI/设备专项，主 Flutter/FFI 全集成安装包、真机、语言质量、词戳 ±40ms、长文件窗口边界均分别验收。

固定夹具为 6.76 秒本地 TTS 英文。runner 检查完整 15 词与预期原文一致、不是只检查有文本，同时验证取消成功和安装包中实际 JNI 的 SHA256。各次证据有独立 run_id，目录为 `target/media-android-proof/asr-runs/<run_id>/`，含原始响应、runner 输出和模型/音频/JNI hash；顶层文件仅为最新结果别名。Git 中 [validation](validation) 保存不可变摘要，模型不入 Git。

| 模型/选项 | 模型 bytes | ASR ms | 取消 ms | 峰值 RSS KB | run_id |
| --- | ---: | ---: | ---: | ---: | --- |
| small F16 | 487601967 | 39884 | 4821 | 746168 | 20261017T083303Z-a70785250bca |
| small Q4_0 | 145458015 | 5968 | 5623 | 444588 | 20261017T083410Z-179ee1db08fb |
| small Q4_0 + Flash Attention | 145458015 | 8763 | 5733 | 443492 | 20261017T083854Z-29de4e1e677f |
| base Q5_1 | 59707625 | 8835 | 6834 | 385016 | 20261017T084257Z-e539bafff7b8 |
| base Q5_1 + 完整 Flutter 调试界面 | 59707625 | 8141 | 561 | 593336 | 20261017T091922Z-acb7190857b3 |
| base Q5_1 + 完整 AOT/profile 界面 | 59707625 | 8207 | 6651 | 499384 | 20261017T093238Z-6df2575dd44a |
| base Q5_1 + 完整 profile + 分配测量 | 59707625 | 8186 | 6788 | 500456 | 20261017T095919Z-d9e55c0b17bb |
| base Q5_1 + profile + 显式初始化实验 | 59707625 | 8181 | 6794 | 502604 | 20261017T101709Z-90c31a4d187a |

Flash Attention 本夹具仅减约 1MB 且更慢，已回退关闭。base Q5_1 是显式取得的官方开发实测资源，不更改产品默认模型，不引入启动下载；SHA256 `422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898`。该次 JNI 组件峰值为 394,256,384 bytes，距十进制 400MB 仅约 6MB；测试未启动 Flutter。后续完整调试包首帧/真实 Rust 映射后，ASR 峰值为 **607,576,064 bytes，未过 400MB**。正式发布包/真机仍未测，不能将调试峰值直接当正式包结果，也不能用组件值代替整 App 门。短英文合成夹具正确不代表真实语料/多语言质量。

完整 x86_64 主包与测试包由一次无排除任务 Gradle 构建取得，build_id `20261017T091559Z-17d21ee0cc32`，日志/源码起点/两个 APK 归档在 `target/media-android-proof/build-runs/<build_id>/`。主包 111,653,302 bytes，SHA256 `2201e8c59c238a6e04df07d3131d6dfb510483233bd7121bc5d0826289c0ae9b`，全部 `.so` 的 ABI 与 Flutter/Rust 配套、FFI 16KiB LOAD 对齐、Whisper 存在检查通过。随后新增业务不属于此固定安装包的验收范围。APK/模型不入 Git，Git 保存 run 摘要及固定合成夹具。

AOT/profile 包另由无排除任务完整构建，build_id `20261017T092658Z-2f93bc8adecd`，55,680,957 bytes，SHA256 `32632136d71f55daaaf60987ff330019b634addbbb38c05ffadbbb2f28c0f48b`；确认有 `libapp.so`、无 debug `kernel_blob.bin`，全 ABI/FFI16KiB/Whisper 检查通过。本机 Flutter profile 继承 Android debuggable=true，仍明确是 profile，不冒充 release。脚本必须先核对 build record 的 APK hash 与实际安装包一致，才记录 build_mode/build_id。

该 profile 测试在真实视频解码后启动界面，ASR 前 RSS 251,964KB（258,011,136 bytes），包含解码后缓存、界面/框架和已加载 Rust，不是纯空白 Flutter 基线。ASR 内峰值 497,692KB；完成取消后读取 `/proc/self/status` 的最终 VmHWM 为 **499,384KB（511,369,216 bytes），仍未过400MB**。表中 profile 行取最终进程峰，旧行仅有 JNI 返回时 `getrusage` 峰。模型运行期相对 ASR 前 RSS 增加约252MB，这是观测差值，不把各阶段高水位机械相加当内存归因。正式 release、真机、播放同时运行的最坏情况仍需分别实测。

同一已安装 profile APK 单独比较官方开发测试 `tiny-q5_1`，不改产品默认：32,152,673 bytes，SHA256 `818710568da3ca15689e31a743197b520007872ff9576237bda97bd1b469c3d7`。失败 run `20261017T093937Z-6fb10558ac2b` 的归一化全文15词匹配（WER=0），但原生词戳未满足既有严格约束，JNI清空该句 words（0条），因此被 oracle 正确拒收。JNI内峰425,884KB（436,105,216 bytes），**依然超过400MB，也没有有效词级证据**；取消分支未执行、最终进程峰未测，不列入成功性能表。原始响应和失败诊断保留在该run目录；Git保存失败摘要。

内存源码定位（固定 upstream commit）：`whisper_init_state` 先按模型 `n_audio_ctx` 分配 KV，分别初始化 conv/encode/cross/decode 图，decoder按 `n_text_ctx` 最坏批；`full_params.audio_ctx` 到实际 full 调用才设置。仅把已很短的输入切更小，不能据此保证降低初始化高水位。vocab×文本context的 `reserve` 也只是容量，不能直接当RSS或声称可节省同等内存；后续优化须保留正确文本、真实正词戳和取消证据。

数值采集版以完整无排除任务构建，build_id `20261017T095503Z-687823ca1526`（3分23秒），主包57,730,744 bytes，SHA256 `c27d95c5810ad6897856026482f9edf92ff14f9cbffea44f8efc94a013b85126`。AOT布局、所有ABI配套、FFI16KiB及Whisper检查通过；源码起点 `ef6a382`、未提交源码及其hash在构建目录保留，后续文件命令模块不属于此固定包。run `20261017T095919Z-d9e55c0b17bb` 完整15词与原文一致、8186ms，取消6788ms；ASR前RSS252,376KB，最终进程峰500,456KB（512,466,944 bytes），**仍未通过400MB**。原始字节保存后，共享Rust词戳重解析测试通过，其测试二进制及raw hash单独归档。

`runtime.initial_allocated_mb` 只接受固定源码的8类初始化分配行：model59.12、kv_self6.29、kv_cross18.87、kv_pad3.15、conv16.28、encode85.88、cross4.66、decode96.37，单位十进制MB。这些是初始逻辑容量而非RSS，不能直接相加当作实际进程峰值；此版只测量，没有更改图容量、模型、窗口或推理参数。日志回调按精确白名单读取数值，其余消息丢弃，响应不携带正文日志或文件路径。`verify_asr.py --require-allocation-metrics` 要求8个有限正数齐全；`--build-record` 在推理前与完成后均核对安装包身份。

## 默认关闭的初始化实验与负结果

`build_whisper.py --decoder-init-overlay` 只在构建目录生成替代翻译单元，固定 [patches/decoder-init-batch32-v1.patch](patches/decoder-init-batch32-v1.patch) 将初始化占位decoder图的token批从模型文本context改为最多32；不改变KV、模型、实际推理参数或音频窗口。实际图不足时仍由现有GGML allocator扩容。生成器要求规范化上游源码SHA `891168a838301bd2baa5e8b87422a854dafeeb7da914d40a2e4c6bf33ff448ed`、补丁SHA `33b6b3d22b7a63819c97bcf576c35bd05f319c2842f4ada2c880f2c3c84cdecf`、生成源码SHA `a085e66c9b80db4899327484d47a42a718cfe3c9948617c419de3ae31258f075`，CMake再次核对生成源码。改源、向vendor写输出的负例均被拒绝，vendor保持固定commit干净状态。另一AI只读复审确认原目标编译、链接、包含路径设置保留。两ABI均实际编译成功；不带flag时显式清除CMake overlay缓存，默认采用上游原始初始化。

实验完整profile build `20261017T101227Z-ccb74ba36d17` 使用无排除任务构建3分38秒，APK57,731,368 bytes，SHA `f01c77eb2d582174a9eef53fef67adbe687e5ed091e672a1fa26df6e01787d85`；AOT、全ABI配套、FFI16KiB、Whisper检查通过。源码起点 `6f9ddb0` + dirty，构建目录记录改动源码hash；不能据此验收之后的业务接口。

run `20261017T101709Z-90c31a4d187a` 的15词全文、每词起止时间和概率与归档基线逐字段完全一致，8181ms、取消6794ms，原始响应先归档再通过共享Rust重解析。decode初始逻辑容量确实96.37→8.36MB，但最终进程峰502,604KB（514,666,496 bytes），**没有观察到RSS收益，仍超过400MB目标**。两包间其他业务源码亦有变动，约2MB峰值差不能单独归因于补丁；本轮不宣称性能改善。实验默认关闭，已恢复两ABI无overlay产物；设备当时安装的实验包只作为不可变验证工件，后续产品包使用恢复后的默认库。

`build_profile_proof.py --sdk <SDK> --java-home <JDK> --flutter-root <Flutter>` 保留完整profile主包/测试包、构建日志、Git起点、dirty源码hash及APK SHA；不排除Rust/Flutter任务，不自动安装、不下载模型。验证实验可加 `--expect-decoder-overlay decoder-init-batch32-v1 --reference-response <已保存基线JSON>`，要求安装包返回的实验标记正确，并逐字段保持识别证据一致；不能把该脚本的构建成功当作release、目标机或质量验收。

显式量化：先 `build_whisper.py --sdk <SDK> --abi x86_64 --quantizer`，再 `quantize_model.py --adb <adb> --model <本地GGML> --output <新文件> --type q4_0`，运行固定官方离线工具且拒绝覆盖。

设备重跑：主包/测试包安装后，运行 `verify_asr.py --adb <adb> --model <显式模型>`，默认使用 Git 内固定合成测试资产 `src/androidTest/assets/hello.fixture.wav`，SHA256 `19aa120b27a7a9e99f404827913f70b65402a6fab3830c39fdd01ddc838200b0`；它只进测试包，不进主包。可用 `--audio` 明确覆盖，但须符合固定原文 oracle。Windows 的 `adb shell` 标准输入会在 0x1a 处截断；脚本使用二进制 adb push 后复制入测试应用私有目录，并逐文件 SHA256 核对，避免把截断文件误判成推理问题。

`--with-ui` 将实际启动主 Activity，等 Flutter 首帧，检查当前首选 ABI 对应共享 Rust 库已映射，再保留整个界面与插件进程进行推理和取消。Android 直接从 APK 映射 `.so` 时，检查 ZIP 中该库的真实字节范围与 `/proc/self/maps` 可执行段，不能只搜库文件名，也不能误取另一个 ABI 的同名库。输出明确区分 `native_component` / `full_app`，记录安装 APK 的 hash/大小和 debuggable 状态；调试包结果不代替正式包或真机门。

此项以 Instrumentation 直接调用 JNI 测量界面与模型同时存在的进程峰值；界面导入 → 共用业务命令 → SQLite 原件持久化的完整用户流程另行验收。

## 2026-10-17 完整原件与取消边界修补

`LocalWhisper` 通过同一 `LocalSpeechCall` 协调同步 JNI 和取消 watcher。JNI 已返回完整 bytes 后不再因晚到取消抛弃响应；现有 MainActivity 仍先写 `.part`、flush/fsync、发布原始 JSON，Dart 再阻止下一处理阶段。取消通知不等于退出：协调器仍等待同步 native 调用实际返回，并在成功/失败两路 join watcher。join 被线程中断时继续等待，最后恢复调用线程中断位，避免丢失完整响应或让旧 watcher 活到后续任务。

可使用已安装 JDK 与 Gradle 缓存离线验证：

```powershell
python crates/linewise-media/android/verify_speech_coordination.py --java '<JDK>/bin/java.exe' --gradle-cache '<Gradle缓存>/modules-2/files-2.1'
```

JVM run `20261017T120237Z-859284173945` 实际编译 LocalWhisper/LocalSpeechCall，5 个受控 native 边界场景通过：预取消零调用、晚取消完整 Unicode bytes 可落盘、通知已到但同步调用未退出时继续等待、原异常保留与 watcher 退出、中断 join 仍返回原件并恢复中断位。不可变摘要见 `validation/speech-coordination-20261017T120237Z-859284173945.json`。该验证没有加载 JNI、模型、Android Activity 或安装 APK，不替代新包/设备推理和生命周期验收。

本批尚未将 Activity 所有权迁入前台服务，`onDestroy.shutdownNow` 和 MethodChannel cancel 的布尔回执仍不能作为可信停止证明。持久任务的原生许可/独立回报通道继续按 bootstrap/NATIVE_STAGE_PLAN.md 实施，不因这 5 项协调测试宣称全链取消闭环。

## 发行准备与媒体许可

`release_support.py` 是构建入口共用的媒体打包检查，不下载模型，不读取私钥，也不调用签名操作：

- `check-jni-inputs --abi arm64-v8a --abi x86_64` 校验本地库ABI、固定commit、大小和SHA，并拒绝实验overlay。
- `copy-windows-notice --directory <Release目录>` 写入 `notices/linewise-media/whisper.cpp-LICENSE.txt`；`verify-windows-archive --archive <zip>` 核验ZIP内唯一条目、大小和完整内容。现有内容不同则拒绝覆盖。
- `verify-apk-notice --apk <apk>` 核验实际 `assets/whisper.cpp-LICENSE.txt`；`verify-apk-media --apk <apk> --abi x86_64` 另核验APK中JNI唯一条目、大小和SHA与本地默认输入完全相同。根发行脚本还比较打包前后输入身份，拒绝构建途中被更换的ignored产物。
- `check-apk-signature --apk <apk> --sdk <SDK> --java-home <JDK>` 只调用SDK的 `apksigner verify --print-certs`，输出公开证书指纹和debug签名标记。可给 `--expected-certificate-sha256 <公开指纹>` 核对预期身份；未指定正式身份时不把开发签名标成正式发行。

许可文件使用Git固定的LF原始字节，共1078 bytes，SHA256 `94f29bbed6a22c35b992c5c6ebf0e7c92f13b836b90f36f461c9cf2f0f1d010d`；Windows和Android归档均要求完全相同的字节，不接受仅换行不同的替代品。Android由main.assets接入媒体licenses目录，不夹带模型；Windows由发行脚本显式复制到打包目录。这只是此媒体运行库notice的检查，其他发行依赖仍以各自打包证据为准。

工具实证 `20261017T102850Z-134f3b3eff7a`：实际PowerShell `Compress-Archive` 产物内notice校验通过；媒体条目ZIP传输正例、同大小JNI字节变造负例、旧真实APK缺notice负例、公开证书不匹配负例均按预期通过。条目ZIP是工具夹具，不能充当可安装APK或完整release证明。

Android05c真实工具APK另验 `20261017T102934Z-d628257108fa`：137,723,690 bytes，SHA `b390ed2c106b4ab08cd95897c887e6a55ff47a9bb0b8939c9e2ef62e668b7f70`；已实际携带正确notice、x86_64默认JNI与本地产物hash完全相同，overlay为空。签名验证成功，但公开证书为Android Debug，`distribution_identity_confirmed=false`。这是debug工具包检查，不是release包或ARM真机验收。

可复现开发release构建准备使用同一 `build_profile_proof.py --mode release --abi arm64-v8a --abi x86_64 --sdk <SDK> --java-home <JDK> --flutter-root <Flutter>`；保留历史文件名兼容profile命令。release默认只构建主包，`--with-tests` 可显式加debug测试包；profile仍默认两包。构建不排除Flutter/Rust任务，打包后核对notice及JNI字节、比较JNI起始身份，再记录公开签名。它按应用现有Gradle签名配置构建，既不生成正式密钥，也不替换配置。在该工具分支首次记录时尚未实际完整构建。随后固定源码 `d724b222` 的自用候选已通过根 `scripts/build-geek-release.ps1 -Target Android -SkipChecks` 实际完整Release构建及双ABI包检查，单端命令退出码为0；真机ARM更新安装也已通过。包不可调试但仍是开发证书签名，正式发行身份未确认；记录见[候选打包总汇](../../../validation/releases/geek-candidate-d724b222.json)。该总汇写入时真机结果尚待回报，安装通过不代表新包的模型推理、R8下JNI完整链或目标机稳定性已经验收，亦不替代以上05c历史事实。

## 首轮 ARM 实体识别：文字正确，词戳验收失败

实体别名 `physical-arm64-01`（SM-X520 / API36 / ARM64）安装新源码完整 profile 主/test 包后，平台发布模块 4 项已真实通过，见 `NATIVE_STAGE_RUNNER.md`。随后 run `20261017T133557Z-4d5090e994a9` 使用已固定 base-q5_1 模型（59,707,625 bytes，SHA `422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898`）与既有 15 词合成语音（SHA `19aa120b27a7a9e99f404827913f70b65402a6fab3830c39fdd01ddc838200b0`），传输后再次核对设备内输入哈希。没有下载、更换模型或启用 overlay。

真实 raw 已先写盘。它的文字完整正确：`Hello. This is a local audio test. We keep every word on the same timeline.`；`runtime.complete=true`，但唯一句段 `words=[]`，严格 15 词/真实词戳校验因此失败。适配器在候选词存在无效区间、重叠、越界或拼接不一致时保留句段原文并清空整段词戳；本次尚无数值拒因诊断，不能臆断具体是哪条条件触发，也不能补造时间。476-byte 原件 SHA `2518491248210db73d7c65e942c900ba17fd70c17855cf1a87c4add6350808a2`，不可变 raw 与 failure-analysis 均在 `validation/` 留存。

本次沿 withUi 路径执行，要求 Flutter 首帧与 Rust 库加载后才调用本地 JNI；质量断言中止了 instrumentation 汇总，不能把缺失的成功 marker 当完整 UI/ASR 验收。它也未进入后续取消测试，取消必须另行验收。raw 数值 `max_rss_kb=564776` 为该进程峰值，不是设备总内存或单模型体积；400MB 保留为已批准的优化目标而非当前阶段阻断，不通过更换模型掩盖结果。本轮不是共享 Rust 队列/FGS/JNI 注册接线验收，也没有启动未完成 checkpoint 的四小时任务。
