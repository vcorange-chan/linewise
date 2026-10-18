# 本机原生能力独立开发，首版前不合并

用户 2026-10-19 直接要求：fork 当前工作实现原生 Whisper、Rust CTC/ONNX 与句子声学安全边界；第一版极客版发出后再考虑合并。本机能力不阻塞云制课、正常播放及两端交付。

- 执行子代理：`/root/native_offline_next`。
- 独立工作树：`C:/Users/1/Documents/OMP/working/native-offline-next`。
- 独立分支：`codex/native-offline-next`，起点 `8509ec3bb01e669d6f806b65b9ddf2541cd71882`。
- 已收到独立提交：`cfa549f`（纯 Rust 安全播放范围）、`c6cda82`（可选 Silero/CTC/媒体与播放接线）。这是源码进展，尚不能记为编译或真实模型验收通过。
- 范围：沿用现有原生 Whisper、CTC/ORT、任务协议、原件保存与恢复；添加有证据的边界修整及交付接线。Python 仅可用于开发/转换/测试，最终用户运行不依赖 Python/PyTorch。
- 保留整课双轨与绝对课程时间轴；原始词时间不覆盖，派生播放范围另存，不删样本、不另建任务队列或恢复协议。
- 独立构建目录，不复用主线 target 写入；主线 Android/Windows 构建优先，未经分配不并跑重型编译或模型。
- **首版发出前不 merge、不 cherry-pick；首版后先核对双方变更与实际验证结果，再决定合并。** 不把此分支状态写成主线功能已交付。

主线构建已固定 8509；主仓之后的验收文档提交不改变该批安装包源码。
