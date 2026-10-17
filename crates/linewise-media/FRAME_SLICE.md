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

文件验收与播放验收分开：前述整数帧和 payload oracle 只证明文件切点，没有调用播放器。后续独立 native 对照见下；两类实验都没有录制扬声器/回环音频，不证明句末自动暂停 ≤80ms、P95、听感或设备缓冲排空。短音轨结束不等于长视频 EOF。默认 range 仍保持关闭。

## 独立 native EOF 对照（2026-10-17）

`tools/probe_slice_eof.py` 使用现有 Windows Debug `libmpv-2.dll` 与随包 `client.h`，每个 case 创建全新 handle，`keep-open=yes`，不设置 end/range、不 seek、不修改 UI。独立 handle 为避免合成噪声设 `mute=yes`，实际观察到的音频输出驱动是 WASAPI；不是无设备 `ao=null` 或 PCM 文件输出。这是静音的播放器逻辑实测，没有录制实际声音。

输入为已验的双声道 44.1kHz 切片 **17,729 帧**（精确时长 `17729/44100` 秒）及 1.021333s 彩色视频。切片的源区间为 `[13186,30915)`，原轨偏移 `13186/44100` 秒。两个 case 都从本地切片零点播放；外轨未施加原轨偏移/生产视频同步，报告明确区分该位置元数据与实际播放偏移。原始/派生输入 SHA 前后不变。

| 第二轮观察 | 单独播放短 WAV | 长视频 + 同一短 WAV 外轨 |
|---|---|---|
| `eof-reached` 首次 yes | 141ms，pause=no | 828ms，pause=yes |
| 首次同时 EOF 与 pause=yes | 359ms | 828ms |
| 观察窗末 | 703ms，EOF=yes/pause=yes | 1328ms，EOF=yes/pause=yes |
| 末尾 `audio-pts` | null | null |
| 短 clip 标称时长之后 | 不适用 | time-pos=0.5s 时 pause=no/EOF=no，视频仍继续 |
| 窗内 `END_FILE` 事件 | 未观察到 | 未观察到 |

表内毫秒是独立 probe 发出 play 后的单调时钟观察值，**不是句末误差**。`eof-reached` 会先于 pause=yes 出现；属性为空不填 0ms。末尾 time-pos 在本次分别为 0.326427s/0.916667s，也不当作源文件样本数量或扬声器停止位置。keep-open 窗内未出现 END_FILE，不能仅依赖该事件识别句片播放状态。

首轮 [20261017T121036Z-4f16596d5b58](validation/slice-eof-20261017T121036Z-4f16596d5b58.json) 在初次 EOF 标志后仅观察 200ms，audio-only 343ms 窗末 pause 仍 no，不能称为已暂停。保留此结果后，脚本延长到主素材标称时长后至少 300ms、初次 EOF 后至少 500ms；第二轮 [20261017T121228Z-4d0753ce5140](validation/slice-eof-20261017T121228Z-4d0753ce5140.json) 两 case 都完成观察，`errors=[]`。完整采样及当轮脚本源分别保存在 `target/slice-eof-proof/<run_id>/`，摘要固定运行时/头文件/输入/脚本 SHA。

对照证明单句文件的自然 EOF、暂停属性、长视频结束需要分别处理；短外轨结束不会让长视频立即暂停。未接产品播放 generation 或默认范围控制，不计 NFR-T1、物理停止精度、视频同步或跨平台播放验收通过。
