# 原生能力独立整合（2026-10-20）

## 第五轮组合补验结果（固定e888118）

指定39项通过：原生对齐控制8、runtime18、两个队列测试集6+6、App历史执行上下文1；相关bootstrap四测试/App lib严格Clippy均0。首轮依赖编译四101/零执行后，仅清理core开发缓存并重编，源码内容不变，原错误消失；路径metadata与1282输入摘要及全部日志保留，不泛化构建工具根因。正式validation/native-integration-sync-20261020-03.json。主线fe云包已另外交付但未安装，本树不反合master、不接正式schema19、不运行真实模型，56/65不变。

## 第五轮：同步豆包解析兼容修复（组合待验）

固定主线fe097aa46008baf5a5a08e9bf9051ed4e54f588a合入本独立树；仅DEVELOPMENT/PROGRESS文档冲突，双方记录均保留，原生token修复及schema20不丢失。包含同配置豆包v2/v3旧请求身份兼容和明确空白占位修复，以及此前d471诊断补丁交付记录；主线41项离线通过属于主线原批次，合并后的组合验证另记。主目录正在从固定fe097aa构建现成云版，不修改其源码、不反合本树、不安装schema20。

## 第四轮：原生词戳投影定向修复（未安装）

受控测试先复现token聚合错误：7个新增案例有4项失败；修复后16项host案例全过，正常及legacy成功JSON与历史基线逐字节相同。仅有实义token的非法时间会拒绝该投影；非负零宽ASCII标点不覆盖已取得的有效词边界。后续已补完整Android ARM64适配编译；未推理真实模型或运行真机，不能把此次受控缺陷当作历史15词缺词戳样本的确定根因。源依赖whisper.cpp精确恢复至d1be6fde11ac6e0407606b4e42fe72d34add8037（不含模型）；以后打包须重建对应原生组件及源身份。主线、schema19和现成包未动，当前总56/65不增加。正式记录validation/native-token-word-projection-20261020-01.json。

## 第三轮：同步已签Windows云GUI（2026-10-20）

固定master `d4710b2ed057b93cb307e26f7d6429846062974c` 文档/验收记录合入本独立树；三处冲突仅README/DEVELOPMENT/PROGRESS，采用主线最新56/65与云使用指引，同时保留本树schema20标识、原生TXT入口及本轮缺模型阅读稿真实入口证据。无Rust/Dart生产代码变化，不重复模型或整包检查。主目录构建固定d471期间未变更其源文件；本树未安装、未合回master。新TXT实际DLL/headless阅读稿与删除源文件后的重放/冲突1/0/0见validation/native-text-entry-reading-20261020-01.json，不能外推自然强制对齐成功。

## 第二轮：同步固定主线（已完成）

固定主线`060f41df275a4a22a7cd433349f8d92eda763e85`合入本树，合并提交`b1c5eb341085310d998e80b655081278978c7216`。仅PROGRESS顶部文本冲突；保留master最新55/65和双方历史，DEVELOPMENT独立树说明保留，三个交叉Dart路径自动合并。当前两端已装仍d98d7b57，本schema20树没有打包、安装或打开正式用户库。

定向四文件：processing_queue、settings_controller、settings_initialization、private_file_picker，62通过/0失败/0跳过；相关八文件分析0。package_config确认解析本integration目录，11个输入前后同，未需pub get，未运行真实模型、厂商请求、SDK或大型构建。正式记录`validation/native-integration-sync-20261020-02.json`；下列首轮的8d/53进度、固定源与验证保持原时点，不作为现在安装版说明。

后续先补当前组合的原生入口/媒体恢复与关闭定向验证；自然模型成功、schema20升级/回退、新同源包和Android同包实机均独立待验。原自然CTC失败及Whisper零有效词戳不因同步而改判。

## 首轮整合历史

用户授权：合到独立整合分支，保留当前已发布测试版。

- 分支：`codex/native-integration-20261020`
- 独立目录：`D:/Projects/Linewise-integration-20261020`
- 起点：主线`1ead9e66f7987f6688969cd2abd9c2d90d6e17f7`；主目录`D:/Projects/Linewise`不切分支。
- 当前安装/交付版本仍为`8d220142`；本轮不替换程序、不打开用户库、不运行真实模型或第三方API。
- 已发布验收进度保持53/65。源码合并不是新模型、安装包或真机验收。

## 三个源分支分别做什么

| 分支 | 用户得到什么 | 实现及现有证据边界 |
|---|---|---|
| `codex/native-offline-next`（20a3650） | 以后可用本机模型识别音频；已有原文时可生成有证据的词/句时间；不要求安装Python | whisper.cpp识别、Rust CTC/ONNX对齐、可选Silero句首尾边界、模型导入、原件保存及恢复。受控6.763秒/48.144秒CTC样本通过；自然20.16秒课堂仍回退完整阅读稿。Whisper一次短样本15词但有效词戳0，不冒称自然材料全面可用。 |
| `codex/native-media-preservation`（b8fffe4） | 整理文字或重新生成处理轨时，不丢失原先可靠的播放边界；换了素材后不误用旧边界 | 将声学证据绑定原始PCM、材料与版本；满足同源条件才复用，失配则使当前投影失效；保留原始证据和书签约束。已有媒体4项、原生对齐7项控制及严格检查；不是独立产品安装包。 |
| `codex/native-release-preview`（67b3fe4） | 把上述能力接回现有制课、清洗、恢复、设置与安装流程 | 已含media分支和原生主体；吸收基本制课媒体完成、清洗候选失败回原句，以及媒体失败后只补媒体的恢复控制。旧固定源有Rust/Flutter和Windows预览包证据；不能替代与当前主线合并后的验证。 |

举例：识别器负责把声音变成文字；对齐器在已知原文时确定词出现在哪里；边界修整避免按过紧时间截掉首尾音；媒体证据保留确保清洗重制以后这些位置仍属于同一份材料。

## 本次合并顺序与冲突

1. 从当前master创建独立分支及工作目录。
2. 合入preview，产生合并提交`b04cec5`。只冲突`DEVELOPMENT.md`和`PROGRESS.md`；保留最新主线记录，加独立整合标识。分支历史与独立验证文件留在Git中，不覆盖主线验收。
3. 再合入offline-next的4个后续提交，产生`0496943`。补入可选本机打包、Android真实双ABI链接和自然模型失败原件等记录；仅DEVELOPMENT冲突，保留整合交接顶部。
4. 三个源分支都已验证为整合HEAD的祖先；media不重复合入。源码自动合并仍须组合回归。

## 数据与发布边界

- schema19库会升级到20；即使不选择本机模型，也不能把已升级库直接交给19旧包读取。正式切换前须独立备份并说明回退方式，不修改user_version绕过拒绝。
- 新JNI/原生参数须随同包的Rust库与Kotlin代码一起构建，不给现用客户端替换单个SO/DLL。
- 本机能力仍按用户原裁定属下一版，不继续试模型/调阈值来补绿；云制课与现有播放的正确性优先。
- 不因本轮合并自动安装预览包、改变现有服务设置或重新派发历史任务。

## 本次验证（固定源0496943，已收齐）

只在本目录使用私有测试输入和既有全局编译缓存：完整Rust workspace/all-features回归及all-targets严格Clippy；Flutter定向文件选择、队列、设置控制器与相关Dart分析。跳过项和失败原件均按实际记录，不把旧预览的通过数抄为本轮结果。

运行原件：`target/integration-20261020-01/`。新App、实际自然模型、Android同包运行不在本轮源码整合的通过范围内。

- Rust：`cargo test --offline --locked --workspace --all-features --no-fail-fast`实际退出0；全workspace/all-features/all-targets严格Clippy实际退出0。461个受保护输入前后一致，原件rust-exit.json。
- Flutter：文件选择、处理队列、设置控制器定向51项通过；相关8文件analyze退出0，pub离线退出0，原件flutter-exit.json。不是旧预览234项验收的重复记账。
- 已发布Windows DLL、Windows安装器和Android APK均只读核对，原摘要未变；本整合批次未构建或安装App、未触发第三方API或模型运行。
- **后续主线已新增a709b0b退出与配置提示补丁，本整合源尚未合入。** 不能将本次0496943结果说成涵盖今天所有修复；正式预览打包前须合入主线修复并补受影响检查。本地模型仍有自然素材证据不足，保持下一版边界。
2026-10-20 原生投影后续补检：固定dc4e8e7，完整Android ARM64适配编译及16项host均实际0，输入摘要未变；无模型/设备、未发布JNI或安装。正式记录native-token-word-projection-20261020-01.json的android_compile_followup；此前host-only边界仍属原批次。
