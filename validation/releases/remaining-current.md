# 当前剩余工作（2026-10-21）

固定检查点 **59/65（90.8%）**，人工试听 **5/5**。当前云测试版的多入口一致性及最新回归已签收；本机能力按用户决定留在独立下一版，原65项分母不变。

| 原项 | 当前已通过 | 尚未完成 |
|---|---|---|
| #19 真实服务全链 | Windows真实短音频/视频云制课、翻译、保存、自动媒体及重开；Android云适配和设备闭环 | 新原生本机离线制课，延期到下一版 |
| #20 取消恢复闭环 | 用户已验错误继续/重开、取消/FIFO；两端长字节上传取消保存原件；Windows等待HTTP时关闭及重开不重发 | 下一版本机30秒chunk的完整真实模型链 |
| #21 TXT对齐与阅读稿 | 现有阅读稿、原文完整性及无据不造时间规则 | 原生CTC真实成功对齐与交付 |
| #33 TXT对齐播放 | 共享时间映射及播放链已在已有证据课程验收 | 依赖上一项真实对齐成品，延期 |
| #62 长媒体真实推理/性能 | 历史Windows4h记录；本轮Android实际解码、Windows标准PCM直传，均为4h合成字节负载，含播放/取消；Windows关闭及冷重开均实际退出0 | 合成音调不证明自然语音质量；新本机长推理延期 |
| #63 完整App取消/异常/重启 | 程序主动退出崩溃已修；挂起HTTP正常关窗/保存raw/冷重开不重发；Android服务及worker退出；受控存储故障后切页、重试关闭及原任务重开恢复 | 旧正式整窗卡死根因仍未定；下一版本机离线部分延期 |

#60/#61本批按用户已裁定的当前云版范围签收：304项当前原生配对回归，加两项文件ASR/实时语音公共入口对照，共306个不同用例通过，两项本机检查仍延期。这是首轮加定向修正的组合证据，不是一次全量全绿；本机/TXT能力继续由上表原项记录，未用夹具代签。

当前两端安装均为78c4d861，包在`C:/Users/1/Documents/OMP/releases/geek-20261021-78c4d861/`。Windows日志导出/退出/重开已验，Android日志查看已验，SAF导出及返回App未签收。下段afb/fe为此前安装历史。
两端现已更新：Windows afb09ebf的55个安装器应用文件逐SHA核同；Android fe097aa4保数据安装及标准冷启动实际0、远端APK核同。旧课均由公开界面观察保留，未shell读取正式库。用户已确认新版Windows声音、句末暂停、听写文字保留三项正常，详见本轮两端更新记录；这不关闭上表延期项。测试/文档变化不需要再构建安装包。

公开故障诊断补丁已固定3cfe6db0构建两端并核验交付，85项相关回归及新包实际DLL桥接1项通过；本批未安装，不据此关闭#63旧卡死根因。见`validation/runtime-diagnostic-release-3cfe6db0-20261021-01.json`。本地运行日志与相关友好提示随后已在78c4d861实现并构建两端；该后续包尚未安装，见`client-runtime-log-next-patch.md`。完整商业壳仍为未来工作。

下一版：`D:/Projects/Linewise-integration-20261020`，保持schema20与当前schema19隔离。400MB只作优化目标；播放按ADR-CODEX-05功能和人工听感验收。

依据：`validation/cloud-client-current-scope-signoff-20261021-01.json`、`validation/cloud-speech-multi-entry-20261021-01.json`、`validation/current-client-regression-20261021-01.json`、`validation/windows-cloud-resource-client-20261021-01.json`。此前八项快照保留在`remaining-eight-20261021.md`。

日志补丁78c4d861已固定构建两端并核验交付，99项相关回归和全app分析通过，未安装；原生组件均复用相同字节，不据此关闭六项或旧卡死根因。详见`validation/client-runtime-log-release-78c4d861-20261021-01.json`。

Windows78c4d861随后已保数据安装，实际日志查看/导出/正常退出0和冷重开留存通过，原两课程仍可见；Android本轮另记，六项不加，见`validation/windows-78c4d861-log-install-20261021-01.json`。

预发布说明已整理，按用户要求本批提交后暂停。Android78随后已保数据安装，初次COLD Ready/7旧课/日志查看通过；当前停DocumentsUI，导出与返回后重读待补验，见`validation/android-78c4d861-log-install-20261021-01.json`。不关闭原六项；说明见`linewise-geek-78c4d861-prerelease.md`。

2026-10-21后续发布记录：[geek-preview-20261021-78c4d861](https://github.com/vcorange-chan/linewise/releases/tag/geek-preview-20261021-78c4d861)已发布为预发布，三个包和校验清单的远端摘要均核同。仓库保持私有；本次发布不关闭上述六项或追加设备验收，完成后继续暂停。见../linewise-github-prerelease-20261021-01.json。
