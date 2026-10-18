# 本机原生能力独立开发，首版前不合并

用户 2026-10-19 直接要求：fork 当前工作实现原生 Whisper、Rust CTC/ONNX 与句子声学安全边界；第一版极客版发出后再考虑合并。本机能力不阻塞云制课、正常播放及两端交付。

## 最新状态（真实模型批次已提交）

**后续批次已收口至独立分支`20a3650`。** Windows原生ZIP/安装器以`b2a87ff`固定源码构建并实际退出0，65成员解包一致、递归PE/运行库/notice守门通过，无Python运行文件；worker在仅System32的PATH空启动退出0，不是再次模型推理。仅在独立树`target/geek-release`，未安装、未替换首版，也不包含另树的媒体身份修复。

自然20.16秒数学课堂另验后**未通过声学证据门**：首次夹具漏句间空格，只得阅读稿、没有加载模型，原件保留；修夹具后原文/音频/字幕不变，真实CTC执行47.17秒、native实际退出0，失败原件已保存，仍保留完整3句阅读稿。driver退出1、Silero未运行、不造词戳；未调阈值/换模型/重复Whisper。该统一原因也涵盖无效跨度或非有限数值，原件不足以定位具体词，不能直接称某词置信偏低。只读冷开无新派发，峰值约1028MiB。真实自然边界、GUI模型全链与Android真机模型仍留下一版。

正式收条在该独立树`validation/native-offline-next-windows-package-20261019-01.json`与`validation/native-offline-next-natural-{fixture,model}-20261019-01.json`。另树`codex/native-release-preview`已整批接入首版自动媒体和受限清洗，修正测试夹具后单条完整Prepare/媒体恢复控制通过；仍不合主线。

预览Rust检查随后收口：`9c953d5`完整workspace **803通过/0失败/18忽略**，旧strict因新增测试helper类型复杂度退出101并保留；`0ff32ee`仅将该测试返回类型改为别名，随后定向8项和完整workspace strict均退出0，1129输入不变，收条提交`c8b2a59`。这是两个源码快照的组合证据，不写成同一次同源全绿。对应独立树`validation/native-release-preview-20261019-{03,04}.json`。后续仅补两处离线构建支持固定为`6899074`，1130输入不变，私有FFI预编译实际退出0；完整Flutter/Windows预览包另验，不把源码验证写成已装包或真实自然模型通过。

原先等90分钟测试结束再用SDK的安排已更正：本机Flutter源码确认cache启动锁在更新/pub后释放，独立项目/target、同锁定版本及offline条件下走正常锁即可并行。完整预览driver随后实际退出0，不删锁、不设置绕锁环境变量；第一版2c5与用户安装仍不动。

**整合后的Windows隔离预览也已构建。** 包固定`6899074`，交接HEAD为`67b3fe4`，1130输入前后不变；pub/analyze及完整Flutter234通过/0失败/32环境跳过，原装箱门、安装器、ZIP解压65文件逐摘要与PE检查均通过。产物仅在独立树`target/geek-release`，未启动或安装App、未运行模型、未访问用户库、未合主线；schema20仍不能当作首版schema19的无条件升级/回退包。正式收条是独立树`validation/native-release-preview-windows-20261019-01.json`。Cargokit把manifest由U别名转为实际C路径，导致项目FFI确实重新编译；预编译与入包DLL两摘要均保留，不声称全缓存复用。总新增Windows准备/构建约1.99GiB。

| 独立分支 | 交接HEAD | 用途与边界 |
| --- | --- | --- |
| `codex/native-offline-next` | `20a3650` | 原生执行、CTC/Silero、真实合成样本和自然样本失败原件；原包源码b2a87ff |
| `codex/native-media-preservation` | `b8fffe4` | PCM与材料证据绑定，保留/失效声学范围专项；未单独交付App |
| `codex/native-release-preview` | `67b3fe4` | 整合首版自动媒体与受限清洗后的控制/完整检查/Windows预览；包源码6899074 |

三树均位于`OMP/working/`对应目录；U仅映射预览树，V和W仍保留原归属。用户醒后验收继续使用首版2c5两端安装版，不从本表选择预览安装器覆盖。

睡眠窗口后续：独立原生分支`b2a87ff`已完成Android ARM64/x86_64实际链接、ELF/16KiB/JNI导出和全部媒体Kotlin编译，267输入前后不变；其Windows原生包按新提交另行冻结构建。另树`codex/native-media-preservation`的`b8fffe4`已验证原始PCM/Material证据绑定与清洗重制保留范围：媒体4项、Native Alignment7项及四crate严格检查均退出0、242输入不变。两个分支**仍未合主线，彼此也未混入冻结安装包**。

真实回退控制已在主线提交`f6823ab`：从关闭的schema20模型测试库只读备份私有副本，固定首版2c5程序明确拒绝打开，版本和34表内容及原件/音轨摘要未变；不写回user_version、不重发、不操作用户安装。见`validation/windows-2c5e7a2e-future-schema-rejection-20261019-01.json`。这证明版本拒绝有效，不代表20库能直接由19客户端回退读取。

独立分支`e66ebdb`/`2c36f54`已保存真实模型证据：6.763秒短样本CTC＋Silero得到3句15词；48.144秒跨20/40秒窗口得到21句105词，两者首次执行与同UUID新进程冷重放均实际退出0，原件、输入和模型摘要不变。Silero的真实recipe与模型SHA已核，未把可选降级算作VAD通过。跨窗headless实测峰值约1.03GiB；这是短样本原生进程，非完整App或长课性能结论，也不受400MB优化目标阻塞。句子仍有`no_quiet_end`质量标记，不强制扩张、不代签听感。

Whisper按约定只运行一次：原生worker＋约60MB GGML转录15词、保存原件并退出通过，**有效词戳仍0**，明确降级；不换模型或重复运行以补绿。用户运行链的PATH仅System32，未使用Python；开发验证工具仍可使用Python。

正式收条位于**独立工作树**`validation/native-offline-next-real-model-20261019-01.json`。`46d39ff`另修装箱误拒：用已锁定官方发行物/实际DLL SHA确认ORT，不把Windows ProductVersion构建号误作语义版本；实际1.22.0正控/1.22.1负控2项及media strict通过，收条`validation/native-offline-next-ort-packaging-20261019-01.json`。接下来仅串行补该分支Android实际交叉编译与Windows原生runtime包，不覆盖主线安装、设备或交付目录。

两端首版仍是`2c5e7a2e`；全局48/65、人工0/5不变。本分支**未合并**。接线前还须处理清洗重渲染保留有效声学边界的问题及schema20回退边界，见`validation/tasks/native-offline-next-integration-plan-20261019.md`，不能仅因没有文本冲突就直接合并。

## 此前状态（UTC 2026-10-18 18:40 前后）

主线同源`2c5e7a2e`已形成两端安装版并交付至`OMP/releases/geek-20261019-2c5e7a2e/`，完整安装/启动证据及醒后引导已提交`6bf676a`。本分支仍**没有合并**，也不因为主线交付就自动安排合并。

独立分支目前已提交到`a51742a`：共用安全播放范围与词戳证据分存、原生CTC/可选Silero接线、旧请求字节兼容、新任务不落入Python、Windows模型导入和Android薄桥均有源码与定向控制。Rust各层检查、严格检查、Kotlin9项及FFI主机5项、Flutter各组组合53项和分析通过；不是同一次完整App53项，也不是目标设备真实模型或困难边界通过。正式证据在**该工作树自己的**`validation/native-offline-next-android-20261019-01.json`与`validation/native-offline-next-flutter-20261019-01.json`等文件。

主线SDK与空闲Gradle已正常退出，正常主机空闲约4.3GiB后才释放独立重型窗口；模型与编译继续串行。下一项是真实短素材的无Python原生推理及重开。当前定位到旧CTC ONNX输出batch声明为符号维，原检查器要求字面1而过早拒绝：只在本分支允许声明动态batch，真实输出仍严格验证batch=1、29列和形状长度；不降低数值或置信门。该项窄修/检查与后续真实运行需另记证据，**尚不能据此宣称模型通过**。

已有60MB GGML、378MB CTC ONNX、2.3MB Silero及许可可复用，不下载第二套模型。Whisper最多再试一次，失败保留并跳过，不阻挡主线。模型/SDK/听感结果分别记录；不以可选Silero降级冒充VAD已运行。

## 原始隔离约定与历史起点

- 执行子代理：`/root/native_offline_next`。
- 独立工作树：`C:/Users/1/Documents/OMP/working/native-offline-next`。
- 独立分支：`codex/native-offline-next`，起点 `8509ec3bb01e669d6f806b65b9ddf2541cd71882`。
- 首批独立提交：`cfa549f`（纯 Rust 安全播放范围）、`c6cda82`（可选 Silero/CTC/媒体与播放接线）。当时仅为源码进展；随后编译/控制与当前真实模型状态分见上方，不回改历史证据。
- 范围：沿用现有原生 Whisper、CTC/ORT、任务协议、原件保存与恢复；添加有证据的边界修整及交付接线。Python 仅可用于开发/转换/测试，最终用户运行不依赖 Python/PyTorch。
- 保留整课双轨与绝对课程时间轴；原始词时间不覆盖，派生播放范围另存，不删样本、不另建任务队列或恢复协议。
- 独立构建目录，不复用主线 target 写入；主线 Android/Windows 构建优先，未经分配不并跑重型编译或模型。
- **首版发出前不 merge、不 cherry-pick；首版后先核对双方变更与实际验证结果，再决定合并。** 不把此分支状态写成主线功能已交付。

最初主线构建固定8509；当前已交付同源2c5。主仓之后的测试/验收文档提交不改变已经冻结的安装包源码。
