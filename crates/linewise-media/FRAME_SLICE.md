# 整数帧单句 WAV 实验

本实验只生成独立派生文件，未导出到生产 `lib.rs`，未接默认播放器、句末边界或缓存策略。现有 `PcmWavRenderer` 的原始轨/清理轨同样本数契约保持不变；切片不是静音渲染器的新输出模式。

`src/frame_slice.rs` 由 example 和测试显式包含，同一实现接受已验证 PCM16 RIFF/WAVE、原轨 SHA256、raw/clean 标签及整数区间 `[start_frame,end_frame)`。每帧包含全部声道，逐字节分块复制；不加 fade、不重采样、不改变音量或速度。输出只用 `create_new` 创建，拒绝已有路径和原轨覆盖。错误/取消清理本次输出。区间必须正且不超过源帧数；RIFF 大小与字节率溢出明确拒绝。

毫秒入口两侧统一取 `ceil(ms * sample_rate / 1000)`，与既有静音渲染器一致。相邻片段共享同一个整数边界；44.1kHz 的 1ms、5ms、20ms 对应 45、221、882 帧。切片长度是帧差，不能用整数毫秒时长反推并补齐样本。报告保存原轨校验和、声道/采样率、帧范围、派生 WAV 与 PCM 校验和；`start_frame` 仅提供原轨位置映射，不会改变课程时间轴。

复验：

```powershell
cargo test -p linewise-media --test frame_slice --offline
cargo build -p linewise-media --example frame_slice_spike --example render_pcm --offline
python crates/linewise-media/tools/verify_frame_slice.py --driver target/debug/examples/frame_slice_spike.exe --renderer target/debug/examples/render_pcm.exe
```

Python 标准库 `wave` 独立创建/读取合成音频，再使用原有 renderer 生成完整清理轨。22.05kHz 单声道、44.1kHz 双声道、48kHz 单声道分别验证原始/清理层的首帧、末帧、全长、非对齐帧区间、非整毫秒边界与跨静音保护带片段；包括有奇数长度 JUNK 块的源 WAV。oracle 用独立固定边界表和源文件 `setpos/readframes`，逐字节比较派生 payload、首末帧及 SHA256。每次保存不可变 run_id 和两个执行文件/模块/oracle SHA；只把成功的真实 proof 单独归档到 validation。源码测试另覆盖预先取消、越界、原轨覆盖和溢出。

验证器确认一个给定报告与两个文件的字节关系；报告不是签名凭证，也不决定业务句子或清洗证据。未实现生产缓存命中、失效/LRU、选择修订身份、播放 generation、视频同步或 EOF 状态接线；后续消费者必须先比对当前请求的源身份、层和句区间。不能将任意合法报告当作当前课程的切片。

当前 `source_matches` 会多次流式校验完整源文件，仅用于离线 spike 的严格验证。未来生产播放不能在每次播放或每句准备时重新扫描整门课程：应按不可变资产版本完成一次验证，再复用可信句片引用。该缓存身份、失效与持久化策略还须单独设计和验收，本实验不提前实现，也不将当前扫描成本计为可上线热路径性能。

2026-10-17 实测：Rust 3 项测试和针对 example/test 的严格 Clippy 通过；独立运行 `20261017T115907Z-07891f584c2c` 的 **42/42** 切片完整 payload、整数帧数和首末帧与 Python oracle 相等，7 类负例通过，`errors=[]`。不可变摘要见 [validation proof](validation/frame-slice-20261017T115907Z-07891f584c2c.json)，本地完整派生文件在 `target/frame-slice-proof/20261017T115907Z-07891f584c2c/`。构建时 spike 未提交，身份由报告中的模块/oracle/执行文件 SHA 固定，`git_source_head` 是当时仓库基线。未测处理中途取消时序，现有测试只证明预先取消不产出文件。

随后给 oracle 加入禁用断言时拒绝启动的保护，第二次运行 [20261017T120042Z-6370317f4590](validation/frame-slice-20261017T120042Z-6370317f4590.json) 同样 **42/42、7 类负例、errors=[]**；首轮文件不覆盖。实际 `python -O` 负例已确认在文件操作前失败，避免优化模式悄悄跳过样本断言。

文件验收与播放验收分开：整数帧和 payload 相等只证明文件切点；没有调用播放器，也没有录制扬声器/回环音频，不证明句末自动暂停 ≤80ms、P95、听感或设备缓冲排空。下一步可先用派生 WAV 单独测 native EOF，再对照长视频附加短音轨；短音轨结束不等于长视频 EOF。默认 range 仍保持关闭。
