# OMP 开发交接记录

2026-10-17：Codex 接替 GLM 5.3 编码。依据产品文档 02/03/04/05/06、Q4/Q9 定稿及本次遗漏评审。

## 已确认边界

- 扩展点：多服务商、多语种、Windows/Android；核心算法单源 Rust，provider 经端口注入。
- 多入口：Flutter、headless、未来 MCP 共用 app 业务及 bootstrap 装配；商业云 driver 只共享 core。
- 暂不实现：账号、支付、云同步、后置需求登记项；本轮不因预留接口提前建设。
- 用户批准：命令发送前持久化 UUID，重试复用；材料内容哈希/draft_id 独立作业务去重键。替代 02-R1 / 06 §10.8 将它们直接作为请求重放键的表述，后续接线同步正文。
- 用户要求：每批完成后立即 Git 提交，附验证结果和待办，便于 AI 衔接。旧任务书的“不提交”指令已被覆盖。
- 原 ADR-U0-04 规范排序保持不变；跨设备 FSRS 时间/因果重放需另定政策，不能直接使用按设备排序的 fold。

## 进度

1. 合并正确性：同 event_id 校验课程/句子归属；同内容修订的 conflict_flag 单调 OR。永久回归测试 `merge_regressions` 验证归属冲突及合并三定律。
2. 已修复评审 1–13：重叠正文合并保留、词戳合法性显式拒绝、完整 token 保护、采纳选择与证据分离、逐字符无损切分、脚本版本 999 变异、不可变 FSRS 校验参数、LRC 终点估计标记及真实媒体终点覆写、命令面板空结果、桥生命周期、系统返回和 Esc 共用动作。FFI 原生布局新增 end_estimated，api_version 升为 2，Rust/Dart 绑定已重新生成。
   - `cargo test --workspace --quiet` 全通过（core 单元 216、边界回归 5、合并回归 2，golden/变异及其他 crate 全过）。
   - `cargo clippy --workspace --all-targets -- -D warnings` 通过；沙箱文件系统有 incremental hard-link 环境警告，无代码 lint。
   - Flutter 8 个测试通过，`flutter analyze --no-pub` 无问题。新增延迟握手成功/失败、根页/跳转页系统返回、空搜索恢复及真实 launch 加载器失败回归。
   - 未验证：Android 实机、真实音频渲染、发布产物；不能把组件测试当作实机验收。
3. 按既有路线的下一批：app + bootstrap + headless 同日落地，共用最小处理链；逐步接存储、媒体、真实 provider。

验收口径：设计、实现、模拟验证、真实平台验证分别记录；尚未实机验证的四个架构 spike 不因已有演示被视为通过。

文档守门已补：缺预期目录、任一目录零配对均失败；成功只声明标题/ADR/指定作废表述/孤儿检查。`scripts/test_check_drift.py` 2 项通过，实际 21 对通过。02/06 md+现有 html 同步请求重放键批准项；类图纠正区间合法性与样本归零校验的区别。核心版号拒绝无迁移猜测；尚未实现旧版迁移器。
