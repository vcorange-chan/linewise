# v2 语义划句窗口安全降级（2026-10-25）

当前批：App 窗口算法与兼容诊断返回口，未调用真实 API、模型、GUI 或正式资料库。

- 每窗 HTTP 明确拒绝、结果未知、JSON/schema 或覆盖校验失败时，原模型候选仍被拒绝；不排序、去重、补编号或把端点解释成范围。该原窗另保留为完整粗块，句界待核对，后窗继续。
- 无效模型原件或原派发审计保持不变；冷重放不再次发送未知/已拒绝请求。取消、原件/存储损坏及请求身份冲突继续硬报；最后完整覆盖校验保持严格。
- `coarse_ranges` 进入已有 degraded fidelity，粗块不声称完整句或精确词时。`build_audio_batch_material_with_issues` 返回 material 与窗口 cue/time/task/安全原因；旧返回 Material 的构建口保持兼容。
- 窗口半开 cue 范围以本批 linear transcript 为准，声音范围在全课时间轴。详细原因只用结构化校验或供应商已有脱敏投影，不复制任意解码器回显内容。

证据：`cargo test -p linewise-app --lib grouping::cue_v2::tests` 10 项全过；App lib 严格 Clippy 与相关 diff 检查通过。覆盖 HTTP400、坏 JSON、漏尾片段/端点反例的局部保全与后窗继续；完整无重复覆盖、原件不变、冷重放无新增请求；取消/损坏/身份硬错误；诊断可定位及粗块不宣称词级精度。

边界：bootstrap 两条批次链把窗口诊断并入新句 `analysis.fallback_reason`、随 append 原子保存，由并行 pipeline 批次接线验证，本提交不冒称完成。旧直接构建口可保粗范围/fidelity/raw，但不会额外持久化详细窗口说明。当前真实运行客户端保持原二进制，不热替换。
