# 本地 ASR 真实分块进度（2026-10-25）

补线：RawProvider 默认 contextual fresh/continue 薄口 → 现有 task 取消/进度包装 → 本地路径映射 → Windows Lazy → ChunkedAsrProvider → ChunkStagePort。旧 trait 入口保持兼容；逻辑请求字节、服务身份、FreshLocalDispatchProof、旧 Sent 不重发规则不变。

显示量：ASR / WholeSource / AudioMs。完整 chunk 的原件及 cursor 事务成功后才报告 `next_frame * 1000 / sample_rate`，分母为全素材帧数对应时长；恢复先验证并报告完整前缀，不按耗时估算。最后一块不先冒报100%，待原件汇总、实际退出及manifest成功后再标完成；取消保留已保存前缀，不标完成。进度失败沿既有观测旁路，不覆盖业务结果。

验证：
- 新增 App 1 项：真实 executor + 私有 SQLite，通过逻辑路径映射与嵌套guard的新派发/已有计划恢复仍携带同一task取消信号与进度；whole-request fallback不得调用。
- 新增 Stage 2 项：报告时立即核对SQLite raw/cursor已提交，恢复前缀先报且不重推旧块；普通取消及close阶段迟到原件保留真实前缀，不报完成。
- 最终定向 App 1 + asr_chunk_stage 11 + chunked_asr_provider 8 全部通过（合计20，含新增3）。相关App/Providers/Bootstrap lib严格Clippy通过（factory-native-ctc/http/sqlite）；diff检查通过。
- 末轮回归曾发现空context替换旧task取消信号，已恢复LocalPath旧入口原转发，由task guard注入context；上述最终结果是修复后重新运行。

本批没有运行Whisper模型、GPU、API、GUI或构建安装包；真实客户端长素材进度由主线下一轮验收，不能把合成会话fixture视为真实推理通过。
