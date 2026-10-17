# 句末暂停测量：新旧证据与输出诊断

> 2026-10-18：本文以下为历史测量方案和证据，已被 ADR-CODEX-05 / `functional_v3` 替代，不再要求 30ms、冷热 N≥30、环回或引擎锚点。现行验收为有界播放不截词不串句、状态一致及不少于五段真机人工试听；停止追加测量专项，既有数据不回改。

2026-10-17，依据 ADR-CODEX-03 / 09 NFR-T1。本文是测量执行边界，不是性能通过报告。

## 引擎边界 probe

独立入口 `tool/pause_boundary_validation.dart`，不由产品 `main.dart` 引入。使用真实 Rust/SQLite、MediaKitDevice 和原生范围开关；不改生产默认缓冲、不开另一个 AB 判定器。只有测试字幕分组使用显式本机完整 HTTP 夹具，不运行模型。

- 版本为 `engine_boundary_v2`，属性固定 `audio-pts`，目标来自同代 Rust `play_until_ms`；禁止以 `time-pos`、EOF 目标、旧有效时钟或 0ms 填补空值。
- 使用现有 `onPause` 观察点：broker 已确认暂停、尚未 seek。工具再独立读取一次原生 `pause`，确认 `yes` 后立即读取 `audio-pts`。`confirmation_source=tool_native_pause_read_after_broker_confirmation`，旧 hook 传入的预读 clock 不用于新指标。
- 保存确认返回 UTC/单调时刻、确认到读开始的延迟、读起止与耗时、原始属性字符串、目标与差值、material/generation/因果设备事件。查询排队时间属于采样延迟，不能命名为物理 drain。
- 冷路径为 fresh player handle 首次媒体加载后的第一次播放；热路径为同 handle、同媒体的重复共享 rearm。各自尝试30次，各自报告可计量/不可计量数及最大绝对误差。每条路径至少30条可计量且全部 ≤30ms 才达门；不能把无效样本静默剔除或把两条路径合并。
- 300/480ms 后续音频时钟另存诊断，不覆盖即时快照。原生 EOF 时属性为空如实记录；全空则未通过。尚未实跑的工具不得以静态检查代替验收。
- 每次运行使用新工作区，拒绝覆盖已有数据库。旧 `windows-native-proof-06j` 及此前80ms终态报告保持原样；后续业务 runner 的八次旧样本明确为 `legacy_terminal_audio_pts_v1` 诊断，新30ms指标未采时标记 `not_measured`。

## 一次环回捕获方案

先执行一次 Windows WASAPI loopback 连续捕获会话，在同一会话内采集多次已知合成音频的暂停事件，报告分布，不设门槛、不自动改 `audio-buffer`。

1. 选择与实际播放器一致的输出 endpoint，记录 endpoint 标识、实际 WASAPI 后端、混音采样率/通道/格式、设备驱动与客户端版本。捕获开始前保留基线静音段。
2. 同步保存每个捕获 packet 的 device frame position、QPC 100ns 时间戳及 silent/discontinuity/timestamp-error 标志；记录每次原生暂停被确认时的 QPC。将样本帧位置按实际采样率换算到同一 QPC 轴，不能仅用跨进程 UTC 或收到 packet 的墙钟作毫秒级对齐。
3. 使用已知有声合成夹具并保留输出原件，列明“非零”的实际量化格式与检测阈值/静音基线。每次计算最后非零输出样本时刻减暂停确认观察时刻，报告每次原值、最小/最大/分位分布与捕获不确定性；负值不取绝对值、不截成0。这只是暂停确认代理量；没有独立取得 actual_engine_stop_QPC，就不能称为用户定义的精确 drain。命令起点至 pause=yes 确认仅界定本次调用窗口，不能保证实际 render-stop 在该窗口内。捕获丢包、时间戳错误、无夹具信号或混入其它音频时列为无效，不伪造 drain=0。
4. 明确测量点：WASAPI loopback 可能使用硬件 loopback pin，也可能只是音频引擎复制到 capture buffer。未确认 tap 时称“输出端点数字环回诊断”，不能据此宣称测得 DAC、扬声器或空气中的实际静默。若需要物理输出证据，另做真实线缆/麦克风捕获并记录其采样链延迟。
5. 保存一次捕获的原始数据、packet/暂停时间轴与分析参数，后续可只读重算。旧70–90ms差值全部来自物理 drain 仍是待验证解释；新诊断也不能事后把旧失败改为通过。

一手接口依据：[Microsoft WASAPI Loopback Recording](https://learn.microsoft.com/en-us/windows/win32/coreaudio/loopback-recording) 说明捕获点及 shared-mode 条件；[IAudioCaptureClient::GetBuffer](https://learn.microsoft.com/en-us/windows/win32/api/audioclient/nf-audioclient-iaudiocaptureclient-getbuffer) 说明首帧 device position、QPC 100ns 时间戳与错误标志。上述来源支持接口能力，不是本项目已经完成环回实测的证据。

### 独立诊断工具与验证状态

- `tool/windows_loopback_capture.cpp`：WASAPI shared-mode 默认输出端点捕获，保存原始样本和每包 QPC/device position/flags，输出使用 CREATE_NEW 拒绝覆盖。MSVC `/W4 /EHsc /std:c++17` 编译链接已实际 exit0（7.42s，无警告）；产物和完整日志在 `target/windows-loopback-tool/`。实际第一次捕获见下节，与编译通过分别记录。
- `tool/windows_loopback_probe.py`：选择匹配同一 endpoint 的 libmpv WASAPI 输出，保持默认 buffer；一次 capture 会话内播放已知997Hz合成信号及显式静音基线。固定数值阈值不外推素材：非零阈值由实际基线峰值与存储量化步长计算，列明规则及0.5/1/2倍敏感性；无信号、基线污染或无效时间戳不能记为零延迟。float32步长注明为满量程ULP，不声称每个幅度都有相同间距。系统混音可能含其它进程，安静基线不能证明随后没有其它声音，需保留原件核对。
- `tool/test_windows_loopback_probe.py`：4项离线 oracle 已通过（初次0.336s，收紧调用窗口字段后0.244s），使用已知整数帧位置验证正/负时间差不截断、错误时间戳不变成0、无信号/污染基线拒收和基线时间无效拒绝；没有打开音频设备。Python语法检查通过。实际采样已在06l业务负例与v2测量终态后串行完成。

编译需 Visual Studio x64 开发环境，独立执行 `cl /nologo /EHsc /std:c++17 /W4 /DUNICODE /D_UNICODE tool/windows_loopback_capture.cpp /Fe:<fresh-helper.exe> /link ole32.lib`。运行编排时显式提供 `--capture-exe`、`--libmpv`、`--output-root`；默认8次合成信号暂停，仅生成诊断，不设通过门。源文件及实际libmpv/采样器二进制SHA随运行留证。

## 首轮真实结果（2026-10-17）

`validation/windows-boundary-v2-01-summary.json`固定60条逐次证据：cold30/hot30，全部有原生范围同代Ended及pause=yes，立即audio-pts为空，300/480ms后仍为空。两条路径可计量数均0，最大值为null，运行exit1，**30ms指标未验收**。没有使用time-pos、最后有效读数、Rust目标或0代填。确认到读开始延迟及读耗时逐次保存，不能把空值解释成排队延迟或物理drain。

实际组合为06l固定EXE/DLL/engine复制件加单独编译的diagnostic Dart资源，不是新完整包或发布验收；原06l资源与二进制未改。初次资源编译因PowerShell未quoted dotted TargetFile失败，第二次quoted参数exit0且生成资源SHA与复制件相符；成功时无stdout，故独立结果元数据代替不存在的成功日志。源/资源/原生SHA在同摘要及target/windows-boundary-v2-proof-01/runtime-manifest.json。

实际libmpv为`mpv v0.36.0-403-g652a1dd907`，DLL SHA256=`d5f0694b08c124e785d858d00082f3e3b158dd9138bfc48c0382bf1eb443a5fc`，FFmpeg n6.0，完整configuration保存在摘要。对应[官方commit的audio-pts实现](https://github.com/mpv-player/mpv/blob/652a1dd907/player/command.c#L798-L807)在audio_status达到EOF后直接返回UNAVAILABLE；这与本轮EOF后即时空属性相吻合。它解释当前后端的终态可观测缺口，不提供30ms数值，也不构成换时钟或修改冻结口径的授权。

一次WASAPI数字环回run `20261017T134911Z-4901a8be1a8c`，采样器与分析exit0，8/8捕获/暂停确认代理分析完成，errors为空；**真正actual_engine_stop_QPC未取得，用户定义的精确drain仍未完成**。同一QPC频率10MHz，48kHz stereo float32，包首帧QPC加实际帧偏移对齐；暂停调用往返0.1066–0.2247ms只描述调用窗口。既未证明硬件tap，也不是扬声器/空气测量。

摘要`validation/windows-loopback-01-summary.json`保留阈值敏感性：基线峰值0、非零阈值2.384185791015625e-7；0.5/1/2倍阈值的代理最大值分别375.564/267.1823/265.6823ms，中位数240.0421/196.5708/134.4925ms。阈值敏感性很强，不能选单一分布称固定物理drain，也不能证明旧70–90ms全部来自排空。未改变播放器audio-buffer（只读报告0.2s），没有产品参数或分级。

原始schema1报告及raw/packet数据保持不可变。其中`engine_stop_uncertainty_interval_ms`字段原命名过强：它实际仅由pause命令/确认QPC计算，摘要明确纠正为调用窗口代理；原`measurement_completed=true`仅表示8次捕获/代理分析成功。后续工具schema2使用`pause_call_window_delta_interval_ms`并显式actual_engine_stop_qpc_observed=false，不追改本次原件。旧80ms证据继续保持原结论。

后续原生终态可观测性调查/受控原型见TERMINAL_AUDIO_OBSERVABILITY.md。此处源码锚点已按直接下载固定原字节纠正（网页解析器会压缩行号）；旧已提交摘要保持不可变。
