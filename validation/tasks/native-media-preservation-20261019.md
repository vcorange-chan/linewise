# 隔离分支：媒体重制保留声学范围

- 分支 `codex/native-media-preservation`，起点 `46d39ffeb2a6722f81c143aabf73d1ed03486d13`。
- 只在 `working/native-media-preservation` 开发；不修改正在构建的 `native-offline-next`，不合并主线、不安装设备、不调用模型或云。
- 现有变化边界不变：Rust 共用一次实现，Flutter/headless/未来入口复用；没有新队列、恢复协议、页面算法或服务端。

## 修复

`attach_pcm` 原来重建 `MediaAssets` 时总清空 `acoustic_boundaries`。现在使用可选 `acoustic_media_identity` 绑定原始 PCM 文件 SHA 与不可变 `Material` 摘要。摘要包含原始字幕、原始词戳、句子映射及处理身份，不包含独立存储的编辑、翻译、选择、静音计划或 clean 文件。

身份只在保存的 Align artifact SHA 验证后封存：该响应字幕必须与材料 raw 字幕相同，实际 owned PCM SHA 必须等于该 Align 请求记录的 PCM SHA。原始 Align 字节、请求身份与模型 recipe 不改。

重制时新 owned raw SHA、材料证据摘要、采样率及帧数全部一致，且全长渲染与范围校验通过，才能复制既有范围。`attach_text_media` 的不重渲染快路径也执行同一身份判断，防止只改变内部词戳而静音计划未变时绕过失效。

旧 JSON 缺字段按 None 读取并保持省略序列化；旧无绑定范围不会在重制中被悄悄升级为已证明范围。原件仍保留；不自动重跑模型。沿用尚未公开交付的下一版 schema20，不改首版 schema19 数据或安装包。该实验分支的新 JSON 不应交给此前 schema20 实验二进制读取。

## 运行结果

独占窗口释放后，固定 `5b9bdfb6628be8fcc2bc33f962486fba6cb66112` 的原执行句柄 `31327` 实际退出0：新媒体控制4通过/0失败/0跳过，既有 Native Alignment 7通过/0失败/0跳过，bootstrap/core/storage/app 四个 crate 的相应 feature、all-targets 严格 Clippy 退出0。242个Rust/Cargo输入前后SHA一致，`offline`、单job、独立target；没有全workspace或真实模型回归。

正式收条 `validation/native-media-preservation-20261019-01.json`，原日志与输入摘要在本树 `target/native-media-preservation-check-20261019-01/`。这里的清洗控制种入已结构校验的有据删除分析，不冒充云改写/独立核对调用；已保存 Native Align 控制则实际走原件检查、身份封存、重制与冷开。与主线 Prepare 完成尾段的整合仍须在未来合并批次核对，当前没有合并。

## 源码提交时的验证状态（历史）

源码已完成，`rustfmt` 与 `git diff --check` 通过。下列运行控制已准备，尚待独占编译窗口释放，**目前不宣称测试通过**：

- 实际 SQLite＋PCM、有据 Um 清洗改变 clean，媒体 IO 失败后同 UUID 续作、冷重开及声学范围内书签保留。
- 同路径同长度 PCM 改样本、句包络不变但原始词戳变化：经现有媒体快路径不沿用旧范围。
- 旧无绑定范围不在重制时自动封存；旧 MediaAssets JSON 字节兼容。
- 既有 NativeTextFile 声学控制增加真实原件/PCM封存与重开身份断言。

没有把声明式 VAD 夹具当真实模型、人工听感或首版安装验收。
