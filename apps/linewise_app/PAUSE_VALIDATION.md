# 句末暂停测量：新旧证据与输出诊断

2026-10-17，依据 ADR-CODEX-03 / 09 NFR-T1。本文是测量执行边界，不是性能通过报告。

## 引擎边界 probe

独立入口 `tool/pause_boundary_validation.dart`，不由产品 `main.dart` 引入。使用真实 Rust/SQLite、MediaKitDevice 和原生范围开关；不改生产默认缓冲、不开另一个 AB 判定器。只有测试字幕分组使用显式本机完整 HTTP 夹具，不运行模型。

- 版本为 `engine_boundary_v2`，属性固定 `audio-pts`，目标来自同代 Rust `play_until_ms`；禁止以 `time-pos`、EOF 目标、旧有效时钟或 0ms 填补空值。
- 使用现有 `onPause` 观察点：broker 已确认暂停、尚未 seek。工具再独立读取一次原生 `pause`，确认 `yes` 后立即读取 `audio-pts`。`confirmation_source=tool_native_pause_read_after_broker_confirmation`，旧 hook 传入的预读 clock 不用于新指标。
- 保存确认返回 UTC/单调时刻、确认到读开始的延迟、读起止与耗时、原始属性字符串、目标与差值、material/generation/因果设备事件。查询排队时间属于采样延迟，不能命名为物理 drain。
- 冷路径为 fresh player handle 首次媒体加载后的第一次播放；热路径为同 handle、同媒体的重复共享 rearm。各自尝试30次，各自报告可计量/不可计量数及最大绝对误差。每条路径至少30条可计量且全部 ≤30ms 才达门；不能把无效样本静默剔除或把两条路径合并。
- 300/480ms 后续音频时钟另存诊断，不覆盖即时快照。原生 EOF 时属性为空如实记录；全空则未通过。尚未实跑的工具不得以静态检查代替验收。
- 每次运行使用新工作区，拒绝覆盖已有数据库。旧 `windows-native-proof-06j` 及此前80ms终态报告保持原样；后续业务 runner 的八次旧样本明确为 `legacy_terminal_audio_pts_v1` 诊断，新30ms指标未采时标记 `not_measured`。

## 一次环回捕获方案（工具已实现，实际采样待跑）

先执行一次 Windows WASAPI loopback 连续捕获会话，在同一会话内采集多次已知合成音频的暂停事件，报告分布，不设门槛、不自动改 `audio-buffer`。

1. 选择与实际播放器一致的输出 endpoint，记录 endpoint 标识、实际 WASAPI 后端、混音采样率/通道/格式、设备驱动与客户端版本。捕获开始前保留基线静音段。
2. 同步保存每个捕获 packet 的 device frame position、QPC 100ns 时间戳及 silent/discontinuity/timestamp-error 标志；记录每次原生暂停被确认时的 QPC。将样本帧位置按实际采样率换算到同一 QPC 轴，不能仅用跨进程 UTC 或收到 packet 的墙钟作毫秒级对齐。
3. 使用已知有声合成夹具并保留输出原件，列明“非零”的实际量化格式与检测阈值/静音基线。每次计算最后非零输出样本时刻减暂停确认观察时刻，报告每次原值、最小/最大/分位分布与捕获不确定性；负值不取绝对值、不截成0。捕获丢包、时间戳错误、无夹具信号或混入其它音频时列为无效，不伪造 drain=0。
4. 明确测量点：WASAPI loopback 可能使用硬件 loopback pin，也可能只是音频引擎复制到 capture buffer。未确认 tap 时称“输出端点数字环回诊断”，不能据此宣称测得 DAC、扬声器或空气中的实际静默。若需要物理输出证据，另做真实线缆/麦克风捕获并记录其采样链延迟。
5. 保存一次捕获的原始数据、packet/暂停时间轴与分析参数，后续可只读重算。旧70–90ms差值全部来自物理 drain 仍是待验证解释；新诊断也不能事后把旧失败改为通过。

一手接口依据：[Microsoft WASAPI Loopback Recording](https://learn.microsoft.com/en-us/windows/win32/coreaudio/loopback-recording) 说明捕获点及 shared-mode 条件；[IAudioCaptureClient::GetBuffer](https://learn.microsoft.com/en-us/windows/win32/api/audioclient/nf-audioclient-iaudiocaptureclient-getbuffer) 说明首帧 device position、QPC 100ns 时间戳与错误标志。上述来源支持接口能力，不是本项目已经完成环回实测的证据。

### 独立诊断工具与验证状态

- `tool/windows_loopback_capture.cpp`：WASAPI shared-mode 默认输出端点捕获，保存原始样本和每包 QPC/device position/flags，输出使用 CREATE_NEW 拒绝覆盖。MSVC `/W4 /EHsc /std:c++17` 编译链接已实际 exit0（7.42s，无警告）；产物和完整日志在 `target/windows-loopback-tool/`。**尚未执行采样器，不代表音频捕获成功。**
- `tool/windows_loopback_probe.py`：选择匹配同一 endpoint 的 libmpv WASAPI 输出，保持默认 buffer；一次 capture 会话内播放已知997Hz合成信号及显式静音基线。固定数值阈值不外推素材：非零阈值由实际基线峰值与存储量化步长计算，列明规则及0.5/1/2倍敏感性；无信号、基线污染或无效时间戳不能记为零延迟。float32步长注明为满量程ULP，不声称每个幅度都有相同间距。系统混音可能含其它进程，安静基线不能证明随后没有其它声音，需保留原件核对。
- `tool/test_windows_loopback_probe.py`：4项离线 oracle 已通过（0.336s），使用已知整数帧位置验证正/负时间差不截断、错误时间戳不变成0、无信号/污染基线拒收和基线时间无效拒绝；没有打开音频设备。Python语法检查通过。实际采样排在06l业务负例与v2测量之后。

编译需 Visual Studio x64 开发环境，独立执行 `cl /nologo /EHsc /std:c++17 /W4 /DUNICODE /D_UNICODE tool/windows_loopback_capture.cpp /Fe:<fresh-helper.exe> /link ole32.lib`。运行编排时显式提供 `--capture-exe`、`--libmpv`、`--output-root`；默认8次合成信号暂停，仅生成诊断，不设通过门。源文件及实际libmpv/采样器二进制SHA随运行留证。
