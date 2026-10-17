# 原生终态时钟：固定版本调查与局部原型

2026-10-18（Australia/Brisbane）。这是诊断与后续实现方案，不是30ms性能通过报告。产品仍使用现有播放路径，nativeRanges默认关闭，未改audio-buffer、Rust边界或NFR口径。

## 当前结论

当前stock libmpv未找到公开hook/property，可以在范围结束的真实AO停止转换中原子返回音频PTS和QPC。把`audio-pts`最后一次有效轮询值留下、改读time-pos、删除EOF保护后直接读内部helper，都不能补这个能力。

实际Windows DLL为`mpv v0.36.0-403-g652a1dd907`，SHA256 `d5f0694b08c124e785d858d00082f3e3b158dd9138bfc48c0382bf1eb443a5fc`；media_kit 1.2.6 / media_kit_video 2.0.1 / media_kit_libs_windows_video 1.0.11。配置与二进制身份已固定在`validation/windows-boundary-v2-01-summary.json`，对应原生range冷热各30次全部EOF后audio-pts为空。

这里用直接下载的固定commit原字节及SHA，不采用网页解析器压缩后的行号。此前PAUSE_VALIDATION引用的L740需要纠正为下表实际行号；已提交旧摘要不回写，事实仍指向同一个函数。

| 原生入口 | 固定源码与限制 | 本次验证 |
| --- | --- | --- |
| `audio-pts` | [command.c L798–807](https://github.com/mpv-player/mpv/blob/652a1dd907/player/command.c#L798-L807) 在EOF状态返回UNAVAILABLE | 真实WASAPI范围60次全空；没有代填 |
| `on_unload` / `on_after_end_file` | [官方hook清单](https://github.com/mpv-player/mpv/blob/652a1dd907/DOCS/man/input.rst#L1670-L1685) 没有AO停止hook，卸载不等于范围内keep-open结束 | stock DLL、ao=null两种keep-open设置的范围场景均audio-pts=null；keep-open=true范围EOF后要显式stop才进入unload |
| `END_FILE` / property change | [client.h事件结构](https://github.com/mpv-player/mpv/blob/652a1dd907/libmpv/client.h) 没有原生终态音频PTS与QPC对；收到事件时再读是另一次查询 | 保存事件接收QPC，明确不是native transition QPC，不作NFR值 |
| wakeup callback | [client.h L1739起](https://github.com/mpv-player/mpv/blob/652a1dd907/libmpv/client.h#L1739-L1754) 禁止在回调内调用client API | 没有借回调重入偷读或阻塞音频线程 |
| `mpv_get_time_us` | [client.c](https://github.com/mpv-player/mpv/blob/652a1dd907/player/client.c#L2132-L2135) 只是独立读取mp_time_us；不是AO状态转换时间戳 | 即使校准到QPC，也不能证明与另一属性原子采样 |

ao=null探针只验证stock API生命周期，不打开设备音频、不证明WASAPI硬件停止或任何误差。原件`target/mpv-terminal-spike-04/stock-hooks-02.json`。

## 为什么不能只删EOF条件

同commit [playing_audio_pts](https://github.com/mpv-player/mpv/blob/652a1dd907/player/audio.c#L607-L621) 用写入PTS减速度乘AO延迟；[buffer.c](https://github.com/mpv-player/mpv/blob/652a1dd907/audio/out/buffer.c#L182-L203) 的短尾块可在未来输出时刻尚未到达时把buffer playing置false。[EOF分支](https://github.com/mpv-player/mpv/blob/652a1dd907/player/audio.c#L925-L942) 随后重置AO，而[ao_reset](https://github.com/mpv-player/mpv/blob/652a1dd907/audio/out/buffer.c#L287-L322) 会清end_time_us。

WASAPI的[audio_reset](https://github.com/mpv-player/mpv/blob/652a1dd907/audio/out/ao_wasapi.c#L456-L459) 只排队，另一线程稍后在[thread_reset](https://github.com/mpv-player/mpv/blob/652a1dd907/audio/out/ao_wasapi.c#L152-L166) 执行Stop/Reset。因而应用看到pause=yes、AO延迟变量被清、设备Stop真正完成，可能是三个不同时间。

局部harness直接从固定源提取6个函数，替换的只有受控时钟/队列/驱动接口及两处C到C++语法适配。5项反例真实编译执行：写入终点0.4s、AO延迟80ms时helper=0.32s；EOF公开属性不可用；AO reset清延迟后helper=0.4s，但驱动Stop仍仅排队；2x速度时原公式=0.24s；未知PTS保持未知。**这些是受控状态反例，0.32不是本机实际声音测量。** 它说明简单删guard可能把写入终点当作当前引擎位置，并不能证明真实范围一定截音或一定精确。

生成器`tool/mpv_terminal_spike.py`核验6份固定源SHA，拒绝覆盖旧proof。原型04的MSVC `/W4`编译与运行exit0，保留1项上游未使用prop参数C4100警告。此前02宏适配编译失败、03补丁CRLF不适用的记录均保留；04改用源等价ternary与LF后通过。没有把harness编译说成完整mpv补丁编译。

## 已可审查的最小诊断补丁

`tool/mpv_terminal_observation.patch`只改外部mpv源码的两个位置，未应用到产品：

1. `player/audio.c`在EOF AO reset前，以同一实际公式保存written PTS、AO delay、speed、计算结果及原始QPC微秒读取区间。不是last-valid轮询，不接收或回填句边界B。
2. `audio/out/ao_wasapi.c`在音频线程的Stop调用前后取QPC，在Stop后、Reset清设备位置前读取IAudioClock位置/频率/关联QPC及HRESULT。所有load/restart/reset都可能经过这里，因此日志phase与AO指针不能单独当作某句完成事件。

补丁对固定原字节`git apply --check`通过，**未完整编译、未运行真实WASAPI补丁**；生成源及日志SHA在`validation/windows-terminal-observability-01-summary.json`。日志是两阶段诊断，不是原子终态API：没有课程/代次绑定，也不能把两个线程之间的空隙抹掉。

## 后续最小终态能力（尚未实现）

建议保留现有libmpv公开ABI，以一个可探测的自定义只读node property提供完整原生收条；不能在Dart拼接两次查询伪造原子性。需要扩展的只有后端测量与投影，Rust继续独占选句、AB、模式、目标及代次规则。

- **身份**：装载/seek/rearm时接受Rust给出的opaque generation/nonce，native只回传；Stop、读时钟和发布必须属于同一nonce、设备实例与reset序列。旧callback、换课、reload、重复EOF不能成为新代证据。不得把B传入测量公式作为答案。
- **真实位置**：WASAPI在Stop成功后、Reset之前取IAudioClock的冻结设备位置、设备频率、关联QPC；同时保存Stop起止QPC。微软说明[Stop冻结流时钟](https://learn.microsoft.com/en-us/windows/win32/api/audioclient/nf-audioclient-iaudioclient-stop)，[GetPosition返回位置与关联QPC，Reset会归零](https://learn.microsoft.com/en-us/windows/win32/api/audioclient/nf-audioclient-iaudioclock-getposition)。S_FALSE时钟质量、失败HRESULT、设备切换要明确不可计量，不能无限重试。
- **映射**：在实际AO提交帧处保留设备frame→媒体PTS的有效片段映射，来自解码/重采样后的真实frame元数据；区分有效内容、尾部padding、速度变化与外接音轨。只能保留尚未播放完的映射，过界、容量耗尽、PTS缺失时使测量失效，不能 clamp 到句末。原始/clean轨都仍使用同一课程时间轴。
- **原子收条**：音频线程构造并发布`{nonce, reset_seq, stop_hr, clock_hr, audio_pts, device_position, clock_frequency, clock_qpc_100ns, stop_begin_qpc, stop_return_qpc, valid, reason}`；客户端只读完整一份，禁止在音频回调中阻塞等待Dart或重新读client API。是否把认证终态位置用于EOF后的audio-pts属性，需后端契约与实测完成后再接，当前产品不替换。
- **时间边界**：成功的真实Stop调用起止可给停止转换的不确定窗口；GetPosition的QPC是读取被冻结位置的时间，不自动等于停止发生时刻。精确actual_engine_stop_QPC仍没有单点证据时，drain只能报告区间诊断，不能把pause确认代理改名当真实时刻。

上述收条是建议的实现边界，当前只有诊断补丁与状态原型。它没有新增一个AB执行器、句长规则或缓存架构，也不使30ms口径自动变为通过。

## 构建可行性与验证路径

当前Flutter Windows插件只下载`mpv-dev-x86_64-20230924-git-652a1dd.7z`预编译DLL；它不会把两个mpv C文件交给本机Visual Studio重编。缓存CMake列出的源为[media-kit/libmpv-win32-video-build](https://github.com/media-kit/libmpv-win32-video-build)，实际配置也记录了对应交叉工具链。当前PATH未发现Meson/MinGW GCC/Ninja/pkg-config，只有已验证可编小型harness的MSVC；未下载完整依赖、未重建FFmpeg/ANGLE链，也没有把未验证构建时间作承诺。

下一步可在单独的源码/输出目录固定同commit和原构建依赖身份，先构建上述两点诊断版DLL，不覆盖原件；核exports/ABI/license/configuration/源与产物SHA后，独占音频窗口重放相同范围媒体，匹配before-reset、真实Stop、冻结设备位置三阶段。只有证明可取得同代真实位置，才做收条扩展与atomic读取；最后重新执行冷热各30、超短音频/EOF启动竞态、切课/换轨/速度/AB旧代隔离，空/错误样本仍不可计量。一次loopback则改用真实Stop窗口做独立诊断，不回改本轮pause代理或旧80ms报告。
