# Linewise 极客版候选 f34f56f6

固定产品源码：`f34f56f668c8d73103a2859f1bfd82f07781bdbe`。Windows安装包/ZIP及Android APK已构建验包，实际正常启动通过；尚未创建新的GitHub Release，既有预发布保留。

本轮增加豆包独立录音文件极速接口、约10分钟分批制课与同课追加、整理和翻译流水及可见阶段计数。译文语言在导入时选、无默认；学习先可用，审查可选。处理后正文和音轨一起更新，保留学习位置。新增可点击/拖拽时间条和Windows编辑框外Space播放/暂停。

## 文件及SHA-256

- `Linewise-geek-windows-x64-f34f56f6-setup.exe`：`4af8d8a4861c63204c8a0d1b623f7786224eae407561859859db879660d5ac01`
- `Linewise-geek-windows-x64-f34f56f6.zip`：`025fc2a5be5e07cc1cf5dba31e68ae8d5261d9eff7f09d37be10f402a3489f64`
- `Linewise-geek-android-f34f56f6.apk`：`a647c4437a5185047aeb94d9b6d6feedef36ea3e6998e00104e3dda5d6c94fcd`

另提供 `SHA256SUMS-f34f56f6.txt`。Windows安装位置可选，现有用户资料保留；便携候选没有覆盖旧安装程序。Android沿用原测试签名，以保留数据更新安装。

## 使用提醒

- 文件制课选豆包“录音文件识别（极速版）”；麦克风仍选实时听写服务。旧任务身份保留，不会自动改服务或重发未知请求。
- 未选择翻译语言不隐式指定中文。纯英文离线路线仍保留原文原声、无翻译。
- 阶段百分比是已发送/收到/完成的工作量，不代表厂商内部推理进度；分批时后续输入到达可改变文本处理分母。
- 审查不是使用课程的前置条件。红色风险句可后续处理，确认后仍能修改。
- 新包真实跨批次课程与处理音轨人工听感仍待用户确认；受控测试与历史试听不能替代它们。Android使用现有Debug证书，应用内部标签仍linewise_app。

具体验证边界与最后三步见 `validation/tasks/CURRENT-GOAL-20261024.md`。
