# Linewise 极客测试版 a7d2c85f

这是独立整合分支的预发布，供边用边测。**自动检查和本轮运行回归已完成，自然 TXT 的最后人工试听尚未完成**；整体检查点为64/65，不宣称全部验收通过。此前78c4d861测试版保留。

## 下载

| 文件 | 用途 |
| --- | --- |
| `Linewise-geek-windows-x64-a7d2c85f-setup.exe` | Windows安装包，可选择安装位置并提供卸载入口 |
| `Linewise-geek-windows-x64-a7d2c85f.zip` | Windows便携包 |
| `Linewise-geek-android-a7d2c85f.apk` | Android安装包，包含arm64-v8a和x86_64 |
| `SHA256SUMS-a7d2c85f.txt` | 上述三个文件的SHA-256校验值 |

## 本轮成果

- Windows原生GPU Whisper与Rust CTC／ONNX接线；用户运行不需要安装Python。本地模型权重仍需自行配置，不包含在安装包中。
- Windows英文TXT句级离线链：CTC→声音停顿检测→句界规划→全文与课程保存→冷重开。保留原文原声、不翻译；边界不可靠时保留合并粗块，不补造精确词时间。
- 课程列表、任务与课程删除、受管媒体清理，以及局部增强失败保留可用原版的整合修复。
- 修复播放器把硬解尝试失败、随后软件解码成功误报为整课播放失败；真正缺失／损坏文件仍报告失败，旧媒体回执按代次隔离。

## 已验证与待验证

- 播放错误分类相关57项检查通过，包含真实播放器的缺失／损坏文件负控制。
- Windows真实四单元播放、句末暂停、连续／逐句模式往返、冷重开和正常关闭通过；Android同MPEG-4素材回退解码、画面／音频时钟及关闭通过。
- 两端正常入口打包与实际组件摘要检查通过；Android双架构、16KiB及既定签名检查通过。Android仍使用既有开发证书。
- **待用户人工试听自然TXT四个播放单元**，确认句首尾完整、不串句。自动时钟和状态检查不代替听感。
- 未核定的逐词时间保持不可用；合并粗块不等于逐词对齐已通过。Android本轮同步通用客户端修复，不宣称Android新增本机离线制课验收。
- 本批正常安装包尚未对用户正式资料执行覆盖安装验收；保留既有版本。媒体依赖的字节／告知检查不等于历史源码对应及完整许可审计已完成，详见仓库既有依赖记录。

## 固定源码与记录

- 构建源码：`a7d2c85f91173690ed44e6c1ea183062352a9d40`；分支：`codex/native-integration-20261020`。未合并master。
- [两端验包记录](https://github.com/vcorange-chan/linewise/blob/4c05def8bc9d566b14fa9d0249c220236af7af2a/validation/native-v2-client-packages-a7d2c85f-20261024-01.json)
- [配置与使用指南](https://github.com/vcorange-chan/linewise/blob/4c05def8bc9d566b14fa9d0249c220236af7af2a/docs/geek-configuration-guide.md)
