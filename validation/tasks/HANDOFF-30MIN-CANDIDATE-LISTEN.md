# 两端30分钟候选：只补最终窗口和人工试听

无需重新阅读全项目、重跑识别、调用文字API、重编SDK或更改现有发布版。

- 固定候选：D:/Projects/Linewise-integration-20261020，4b2c0de89cd99e7076929ce918192c155df8dd47，1.0.2+3，干净工作树。
- 最小收条：validation/thirty-minute-client-packages-4b2c0de8-20261025-01.json。
- 包和本地证据：C:/Users/1/Documents/OMP/working/linewise-v1.0.2-candidate-20261025-01/。
- final-artifacts 内Windows setup/ZIP、Android APK、SHA256SUMS均已验证；v1.0.1未变，无GitHub写操作。
- 主线另有10项历史WIP，禁止顺手提交或打进本候选。

## 已完成，不重做

Windows真实三批Astro新课程及冷重开；共享回归；两端标准打包；新Windows DLL默认加载/Unicode/历史命令重放；包内15组件；Android保数据升级1.0.2/code3、新双ABI JNI及真实6.558秒CTC 22词。Android与Windows相同模型/PCM/文本的词首尾毫秒全部一致，参见validation/android-complete-words-release-java-device-20261025-01.json。该项为合成permit的组件测试，非正式队列或FGS全链。

## 待做

1. 上轮Windows computer-use收到physical Esc，已停止全部桌面控制。只有用户新回合允许接管后，使用computer-use技能和@oai/sky恢复，不经其他UI接口绕过。
2. 从windows-payload-4b2c0de8正常程序补可见启动/就绪/页面导航/正常关闭；别用私有试听程序冒充正式main。平板新正式MainActivity也补启动/导航；此前真实组件测试没有打开用户workspace。保数据，不清库、不卸载。
3. 私有试听客户端private-listening-client和open-private-listening.ps1已准备，尚未启动。仅在用户重新允许接管后启动该脚本（PHASE固定listen）。它打开target/natural-txt-listen-astro30-01/linewise.sqlite一致性备份，实际531单元，使用最终DLL692bc3f...，不会制课、联网或自动播放。
4. 先短查当前句播放/暂停及连续→逐句同位置，然后引导人试听两组真实保留句界356/357和483/484（后两仍标粗块）；每次一问，不代签听感。全课仍37粗块，不宣称531单元全是单个整句。
5. 将实际窗口/人听结果精确入收条和PROGRESS/DEVELOPMENT，仅提交对应文件。没有新授权不要push/release，保留v1.0.1。

Android可使用可选英文CTC ONNX；不是Whisper GGML bin。旧None任务不热升级、CTC不改ASR身份。当前Android本机Whisper仍先完成ASR再记录文字批处理，不能说本轮实现了本机ASR/文字实时重叠。

## 2026-10-25安装与路径接续更新（后于上文）

- 新候选两端已安装，无需重新安装或构建。Windows正式入口是 `D:/Apps/Linewise/linewise_app.exe`，已完成可见就绪、课程页、正常关闭进程归0及冷重开；平板正式Main也已启动并看到就绪屏。此前Esc限制在用户新回合授权安装后已正常恢复，不能继续沿用“不可接管”的旧状态。
- 本轮最终产物/私有试听程序/531单元私库实际位于 `D:/Projects/Linewise-artifacts/working/linewise-v1.0.2-candidate-20261025-01`，Astro源原件与已完成CLI记录实际位于同working下 `headless-astro-v5-20261025-01`。旧C路径是目录连接，保留用于历史引用；实际12327文件已验证迁移，不得递归清这些连接。
- 仅删除未发布95过渡副本及可再生缓存；当前/发布包、模型、原件与课程均保留。下一步如用户要求试听，直接用D盘候选目录的 `open-private-listening.ps1`；新531单元还未人工签收，不重跑识别或API。
