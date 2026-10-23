# 唯一剩余模块：自然 TXT 人工试听（最后进行）

当前64/65（98.5%）。本卡是具体任务，不需要读全项目、历史会话或运行模型。未经用户实际回答，不得勾选通过。

## 已完成，直接复用

- Windows英文、原文原声、无翻译。25秒真实课堂TXT已通过CTC→Silero→句界→保存→冷重开；5原句形成4播放单元，最后单元合并两句。
- 09009aea播放器修复通过57关联控制、Android同MPEG4实机、Windows四单元和模式往返/冷重开、正常关窗；本轮未重跑模型或云请求。
- 正常两端候选固定a7d2c85f；实际包摘要见 `D:/Projects/Linewise-integration-20261020/validation/native-v2-client-packages-a7d2c85f-20261024-01.json`。用户授权的新预发布geek-preview-20261024-a7d2c85f已公开，四个下载文件的服务器SHA-256均已核对。master仍f236f34f；接手者不合并、不再次发布、不覆盖安装。

## 用户方便后做什么

1. 只读本卡；如需查证，再读 `D:/Projects/Linewise-integration-20261020/validation/natural-txt-listening-opening-close-20261024-01.json`。不用构建或重新制课。
2. 执行 `C:/Users/1/Documents/OMP/working/windows-offline-20261022/open-natural-txt-listening-20261024.ps1`。这是独立开发试听入口，打开私有复制库，初始暂停、正文隐藏，无自动播放/验收。
3. 引导用户逐个播放4单元，确认句首、尾词完整、不混入邻句、自然停且不自启。第1单元结尾today；第2单元开头Um、结尾strong；第3单元开头Anyways、结尾surfaces；第4单元包含最后两原句是预期的粗范围回退。
4. 只按用户真实听感记录逐条通过或问题；不把自动时钟当听感。正常关闭窗口后再保存用户答复与证据。若有失败，交回主代理定位，不自行调毫秒阈值、重跑模型或补造词时间。

## 精确边界

- 工作树 `D:/Projects/Linewise-integration-20261020`，分支 `codex/native-integration-20261020`。接手者不合并、不发布。
- 冻结开发运行目录 `C:/Users/1/Documents/OMP/working/windows-offline-20261022/listening-runtime-09009aea`。正常包构建不会覆盖它；启动脚本会核对exe/FFI/AOT摘要。
- 未打开的人类私例 `target/natural-txt-listen-20261024-02`；若已有listening-session.json，不覆盖旧证据，由主代理准备新复制件。
- 私库引用 `D:/Projects/Linewise-ctc-boundary-20261024/target/natural-txt-v2-20261024-01` 原始音频，试听结束前不清理该目录。
- 词时间未核定，逐词高亮/精确声音清洗仍关闭；句级试听通过不能冒称逐词通过。#33仍开放。
- 不操作正式用户数据库/服务设置。类似短样本低内存已获批准，但本任务无需任何推理。周剩余<20%停止新开发，留此小卡交接。
