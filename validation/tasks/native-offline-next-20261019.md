# 下一版原生离线批次（独立分支）

- 分支：`codex/native-offline-next`，基线 `8509ec3bb01e669d6f806b65b9ddf2541cd71882`。
- 用户裁定：本批不合并首版极客版，不阻塞云制课、播放和两端发布。
- 变化点复用：服务商/语言/平台会增加，Flutter/headless共用Rust业务；未来商业服务仅留端口，不新增账号、支付或第二套队列。
- 所有写入、Git与后续构建仅在本独立工作树；不写或复用主线编译缓存，不读主线API凭据。既有模型、第三方源码、原始发行归档与编译器仅按root授权只读复用并记录哈希。

## 三批实现

1. 复用已存在的whisper.cpp worker、30秒会话、原件及退出证明；沿用原生CTC入口，旧Python任务仅保留历史解析/身份。
2. 共用Silero ONNX推理与纯Rust句边界策略；原词戳不覆盖，另存播放范围与疑点。整课处理音轨样本数/时间轴不变，双模式仍仅句末停不停。
3. 复用已有原生打包开关，补无Python运行检查与短链证据。实际模型、设备、试听分别记录，不以编译代签。

## 最新状态（历史批次见下）

- 源码、Rust定向/strict、Flutter53个不同控制组合、双ABI原生库及全13 Android媒体Kotlin源实际编译已通过；不等于Android APK或真机。
- 同源headless真实CTC+Silero合成3句/15词、48秒21句/105词跨20/40秒接缝与同UUID冷重放通过；部分VAD尾界无安全静音则保原词并标疑点，不代签听感。正式`validation/native-offline-next-real-model-20261019-01.json`。
- Whisper仅一次15词正文/0词戳；词戳未证明，不再换模型重试。新编worker仅EOF启动0，不将旧worker推理证据冒充新包推理。
- b2a87ff独立Windows ZIP/安装器actual0；固定ORT官方DLL、65文件解包一致、PE/通知/worker EOF、1063输入零漂移通过，正式`validation/native-offline-next-windows-package-20261019-01.json`。没有安装/启动GUI或合并主线，本包不含后续preservation/preview改动。
- 自然20.16秒样本已实际运行一次CTC：原41707 driver1/模型子进程0，原件为`ctc_evidence_below_threshold`，原文3句完整保留为阅读稿；没有发布词戳，Silero未运行。只查询课程的冷重开0、原件SHA不变，七项输入零漂移。正式`validation/native-offline-next-natural-model-20261019-01.json`；自然边界未通过，不调门/换模型/追加推理。Android APK/真机模型、GUI模型全链与人工试听尚待。

## 各批历史检查（以下描述限对应当时）

- **自然样本首次驱动失败在测试分句夹具，未调用模型**：原59018实际1，headless子进程0；生成阅读稿`segmentation_failed`，native stage/raw均0，峰值约23.2MiB。原因是夹具把三句都trim，原TXT句间空格丢失，违反`grouped.sentences.concat()==raw_text`；不是CTC置信或Silero失败。首UUID/原件/阅读稿完整保留，七项输入前后零漂移，正式`validation/native-offline-next-natural-fixture-20261019-01.json`。只为新测试夹具恢复第2/3句前导空格并先自检逐字一致；新UUID/新输出隔离，原WAV/VTT/TXT不改，不降低业务校验。

- **真实模型前置检查定位到旧失败根因**：既有CTC导出模型输出为`logits Float[Addlogits_dim_0,frames,29]`，原检查误要求声明batch字面为1，历史raw为`ctc_onnx_incompatible_io`，尚未到推理。只允许声明输出batch为符号或固定1，固定2仍拒绝；真实输出仍严格`[1,frames,29]`及长度，0.5置信/词表/数值规则均未改。纯形状1条+ONNX容器12条控制actual0；本树headless单job离线构建原69346 actual0。正式`validation/native-offline-next-symbolic-batch-20261019-01.json`，此时没有模型推理，不把根因定位当实际识别通过。
- **真实短链输入已齐**：59.7MB GGML、377.8MB OMP recipe ONNX、2.3MB现存Silero及MIT许可、ORT1.22.0及CRT、6.763秒WAV/3句15词原文已逐一记录实际SHA。参数与保存UUID在本树`target/native-offline-validation-20261019-01/real-inputs-01/preparation.json`。沿已有验证脚本限制子进程PATH不含Python；明确检查Silero实际recipe/modelhash和无AcousticUnavailable，不将可选降级记成VAD通过；记录输入前后SHA和所属进程内存。当前等主线真实取消恢复验证归还模型窗口，至少3.5GiB后才启动，不下载、不改主库。
- **后续原生装箱待核**：现存官方ORT1.22.0 DLL的Windows ProductVersion为`1.22.20250508.5.f217402`，不等于语义版本字符串；`prepare-windows-native.ps1`当前按`^1.22.0`判断会误拒绝。短链先使用已锁包/SHA的现有DLL，不为该装箱项阻挡首版云包。真实短链后再按官方包身份和兼容API窄修，不任意放宽到所有1.22。

- **Flutter定向批已通过**：本树`pub get --offline --enforce-lockfile`actual0，锁文件未改；共用模型复制/失败清理、Windows/Android选择器、可选VAD关闭、NativeTextFile配置和新控制器重开读取模型路径，共53个不同控制组合通过。首轮原6441为52/1/0；旧小屏保存重试按钮未完全入屏，修测试时首次误用全局动画settle（原97204为7/1/0），再改为明确表单/光标布局帧及ensureVisible，原12192设置文件8/0/0；不改生产、不放宽断言，其他4文件45项复用首轮通过。9个受影响Dart文件定向analyze原5017 actual0，124源码输入前后未变。正式`validation/native-offline-next-flutter-20261019-01.json`。没有构建客户端、启动Android SDK/Gradle、运行模型或请求云服务。

- **入口与冷重开补验已通过**：独立headless/FFI全功能Rust检查原50455 actual0；已存在的声学范围控制加强为实际关闭并重新装配App/SQLite，50ms余量内书签恢复、原词100ms证据不变，actual chunk33dc5c 1/0，不重复计新增案例。收条`validation/native-offline-next-entries-20261019-01.json`，提交ac28c90。
- **Android薄桥控制已通过**：沿已有Align permit/LocalCtc/JNI单次同步调用透传可选模型及不透明策略，CTC返回后共用媒体VAD尾处理；不新增阶段、队列或退出协议。独立standalone Kotlin/JVM实际9/0；Rust实际5/0，FFI all-features/all-targets严格Clippy0。真实JNI函数体纳入host-test编译，宿主runtime绑定明确unsupported；新增host分支缺Result类型的首次E0282失败保留，补显式类型后同组5/0。`javap`确认JNI为long+8个String→byte[]。未启动Gradle/SDK/模型，未编译含Android系统类的NativeStageRunner；尚未交叉编译、打APK、跑真机或真实Silero模型。正式`validation/native-offline-next-android-20261019-01.json`。本批仍不合并首版。

- **原生装配与存储受控链已通过**：bootstrap所有功能生产检查actual0；原生TXT7条＋legacy/阅读3条＋SQLite47条，共57个不同控制通过；bootstrap/storage所有功能all-targets严格Clippyactual0。正式`validation/native-offline-next-bootstrap-20261019-01.json`。旧Python CTC provider保留原身份和raw解码，已删除生产新派发代码，fresh send明确NotSent；未把旧UUID改投原生。旧模型/原件继续保留，媒体层开发用Python适配器仍在，客户端生产路由不调用。FFI/headless Rust入口检查进行中，未启动SDK/模型。

- **媒体生产接线已实际可编译**：原11442检查actual0，VAD5＋对齐2＋ONNX11共18个不同控制通过，媒体all-targets严格Clippyactual0。首轮VAD两个硬链接沙箱权限失败及两处Clippy建议保留；同源提升5/0、窄修两个match guard后ONNX11/0。正式`validation/native-offline-next-media-20261019-01.json`。没有加载ORT模型或启动SDK；bootstrap生产装配检查继续中。

- **最新实际结果**：root释放纯Rust窗口后，独立target单job离线完成core边界6条与身份1条，共7通过/0失败；core lib/tests严格Clippy0。正式`validation/native-offline-next-core-20261019-01.json`，原51483/53416actual0。其后可用内存1.40GiB，按root指示停止向媒体/ORT首次依赖编译扩展；没有运行模型、SDK或网络。下列“尚未编译”的描述为对应静态提交阶段记录。
- 身份测试随后从JSON值等价加强为序列化字节完全相等，防止旧请求hash顺序漂移被测试漏过；仅改测试，actual chunk`099b75`exit0/1通过。增量缓存曾提示硬链接失败后复制，不影响actual0；随后使用本树`CARGO_INCREMENTAL=0`做core lib/tests严格Clippy，原`65746`actual0。不增加不同测试数，不回改01收条。

- 已新增core纯函数：50/100/150ms最小/优选/最大余量集中管理；只在已观察静音内择点，邻句间隙分半约束，拒绝重叠原词包络；缺安全切点保留原边界并标疑点。
- 已准备六个纯函数控制：绝对时间轴、弱尾音原词保护、连续讲话、短间隙邻句、不把缺帧当静音、非法证据拒绝。
- 静态格式与diff检查通过；尚未编译/运行测试。主线正在构建Android，未占用SDK、模型或首次Rust依赖编译窗口。
- 第二批接线源码已准备：CTC和Silero共用ORT加载与取消句柄；请求保存VAD模型hash/策略；完成CTC先落原件，VAD异常保留已对齐正文/原词并明确标`acoustic_unavailable`，取消仍由原任务规则决定；独立范围随既有MediaAssets JSON持久化，播放/书签共用。
- 缺省acoustic字段省略，旧命令和绑定JSON不变；新VAD配置进入请求身份。schema20仅新增JSON版本屏障，旧行不重写，旧客户端先拒绝新库。初次合并前须按当时主线最新schema重新编号。
- 帧覆盖与静音候选按二分查找附近片段，避免每句重新扫描整课帧。VAD512样本块保持循环状态，只有末块补零；绝对结束时间不包含补零时长。
- 首轮适配为Windows原生CTC端口；Android可选Silero JNI传输现已补源码并通过JVM控制，原生编译与真机仍待独立窗口；跨平台共用算法不等于已完成Android实机验收。

## 技术依据

Silero官方ONNX包装器使用16kHz的512样本块、64样本上下文以及`[2,batch,128]`循环状态；新文件重置状态，文件读取窗口之间保留状态。来源：[官方utils_vad.py](https://github.com/snakers4/silero-vad/blob/master/src/silero_vad/utils_vad.py)，核对日期2026-10-19。实际模型必须记录sha256和许可后再运行；本批没有自动下载模型。

## 仍需完成

- 自然语音已完成一次真实CTC检查，但声学证据门未过；保留75B失败原件和3句原文，未进入Silero，不作为自然边界通过。后续模型适配/原生质量诊断留下一版，不继续追加模型实验；冷读通过只证明阅读稿持久保存，不冒充同UUID制课重放或播放验收。
- GUI从导入原生模型到制课、重开、播放的实际操作及困难句首句尾人工试听；已有headless证据不能代签。
- Android实际APK及模型/生命周期联调；两ABI库/Kotlin编译不等于真机能力通过，不覆盖当前2c5。
- Whisper词戳未证明，按用户裁定不再追加试验；是否下一版继续由后续计划确定。
- 首版后由主代理决定整合/迁移编号与其他分支修复，本树及产物未merge、未安装；独立包仍不计首版检查点。
## 原生CTC的可选配置（源码契约，尚未实测）

现有`process_native_text_file`与共用队列入口沿用`NativeCtcConfig`，新增可选：

```json
{
  "model_path": "<CTC ONNX>",
  "job_root": "<该任务输出目录>",
  "acoustic": {
    "model_path": "<Silero ONNX>",
    "policy": {
      "minimum_padding_ms": 50,
      "preferred_padding_ms": 100,
      "maximum_padding_ms": 150,
      "minimum_quiet_ms": 32,
      "speech_threshold_milli": 500
    }
  }
}
```

模型路径在受理时解析/哈希并保存，不随活设置改变；模型、ORT或能力缺失均不转Python。Windows/Android设置共用可选Silero导入及关闭按钮，复用私有ONNX复制与Rust轻量检查；只收集路径，算法不进Dart。Rust检查复用已有有界ONNX容器读器，确认输入输出/无外部权重引用及hash，不加载ORT。Android源码能力现已接既有JNI，实际模型运行尚未验证。

初次第三批提交时的历史状态：只有静态格式/diff检查；当时独立树尚无pub get，Dart格式提示flutter_lints包未解析，格式退出0不等于analyze通过。随后已完成上文Rust与Flutter定向验证；真实模型及人工试听仍未完成，不以控制夹具代替。

## 资源窗口后的最小验证顺序

所有Cargo命令均在本独立树，`CARGO_TARGET_DIR`固定本树`target`，`CARGO_BUILD_JOBS=1`，使用`--offline --locked -j 1`。主线构建期间不执行。

1. core的`acoustic_boundary`与`optional_acoustic_model`；media的`ctc-onnx`特性、`vad_onnx`单元与`alignment_contract`/`ctc_onnx_contract`；不加载任何真实模型。
2. bootstrap的`native_alignment`集成控制、相关storage升级/书签控制与受影响包严格Clippy。控制声明的VAD输出只验证传输/保存，不能作为真实VAD推理证据。
3. Flutter两处新增控制与受影响文件分析，等root分配独立SDK窗口；不使用主线缓存。
4. 同源headless建立构建身份后，可运行`scripts/verify-native-offline-short.ps1`：传入已安装/复制的原生程序和ORT、本机模型及已知短WAV/TXT，语义响应显式离线夹具。工具不发请求、不下载、不调用Python；仅所属子进程PATH限制为System32，保留进程实际exit/原件/重开结果。它不证明主机卸载了Python，不代签GUI、Android或试听，二进制与源码绑定由独立构建收条负责。此脚本当前只经PowerShell语法解析0，尚未执行。

工具要求新的本树`target`输出目录与预先保存UUID v7，不覆盖既有结果。首次不是有时间证据的课程则失败，不把阅读稿当对齐通过；重开使用空语义夹具，同UUID应保原始材料及原生文件集合/hash不变。

## 原生模型实际执行收口（2026-10-19）

独立8a40f99同源headless实际编译69346 exit0，501源码输入复核零漂移。原75465短样本actual0：6.763秒/3句/15词，CTC及Silero真实推理、原词原件先存、SQLite冷重开与同UUID空语义夹具重放通过；初次42.51秒、冷开0.51秒、独立进程峰值约756.6MiB。原80870跨窗口actual0：48.144秒合成样本21句/105词，timeline词实际跨20秒与40秒接缝仍完整；初次54.28秒、冷开0.61秒，231采样峰值约1055.1MiB。输入/模型/原生文件hash未变。子进程PATH仅System32，不使用Python；语义显式离线夹具，无外网。CTC/Silero真实证据不等于GUI、自然长课或人工试听通过；头两句未找到安全静音尾界则保原词边界和质量标记。

Whisper仅本轮一次：原77168 actual0，49.11秒，15词正文、v2原件和真实退出通过；发布词戳为0，词戳能力仍未证明，不继续换模型重试。使用已有worker，未将其视为本分支新worker源码构建绑定。正式收条`validation/native-offline-next-real-model-20261019-01.json`。下一步仅官方ORT装箱误拒窄修/实际正负控制、严格检查及独立原生产物；仍不合并、不安装覆盖首版。

官方ORT装箱误拒已窄修：固定已有Microsoft1.22.0 CPU分发包及DLL哈希，Windows ProductVersion仅记诊断，不误当语义版本；真实1.22.0 DLL正控接受、真实另一1.22.1 DLL负控拒绝，原a839a0 actual0/2通过。媒体CTC修复后all-targets严格Clippy原c4e4ba actual0。这不是构建/安装包验收，下一步仅独立产物与Android ABI编译。

## Android实际原生编译收口（2026-10-19）

以46d39ff的267个Cargo/Rust/Kotlin输入冻结，正常host单job离线实际ARM64原21262 exit0(5m37s)、x64原46623 exit0(4m08s)；两debug .so架构、全部LOAD16KiB与5个CTC JNI导出通过。原13547沙箱clang Temp rename权限失败保留，无源码绕行。全13个Android媒体Kotlin生产文件含NativeStageRunner/Android系统类已用缓存编译原90094 actual0，3条基线warning保留；javap为long+8String→byte[]。267输入前后零漂移。正式`validation/native-offline-next-android-abi-20261019-01.json`，并非APK、模型或真机验收。

Windows原生包下一步复用原build-geek-release脚本；仅新增显式Offline开关及Cargokit Windows离线pub get透传，默认不变。这两个工具文件变化不归入旧46d全树冻结，Windows包须按新提交独立固定。已有mpv/ANGLE发行归档按插件MD5与SHA复制核验，不复用主线编译产物，不下载；原生运行库按固定官方DLL哈希装箱。当前重型窗口已释放给独立声学范围保留修复，待其测试结束再编包。

## 独立Windows原生包实际收口（2026-10-19）

b2a87ff原67335 actual0，17分16秒冷构建完成ZIP及安装器，1063跟踪输入前后零漂移；显式Offline，未下载新依赖。官方ORT原ProductVersion误拒已在真实装箱中消除；新worker与静态CRT omp-setup实际从源码编译。解包65文件hash完全一致，实际x64 PE/无Debug CRT/通知复核0，worker仅System32 PATH、stdin EOF启动退出0，不加载模型、不启动GUI/安装器。正式`validation/native-offline-next-windows-package-20261019-01.json`。产物仅本树target/geek-release，附下一版隔离说明；未放主线releases、未覆盖2c5或设备。新worker本批不再推理，唯一Whisper旧worker正文/0词戳限制保留。

窗口已交回root先做视频定向与preview回归。自然20.16秒数学语音及VTT已只读核验WAV SHA27aca47d…b03d1；尚未推理，必须等root回归收口及启动时fresh内存>=3.5GiB后才做一次CTC/Silero与冷重放，不重试Whisper、不调整置信门冒充通过。
