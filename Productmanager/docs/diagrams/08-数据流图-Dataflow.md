# 08 · Dataflow 数据流图：主处理流 + 同意门分支 + OTA 流 + 同步 cursor 流

> 当前发布范围（ADR-CODEX-06，2026-10-18）：本轮极客版验收本地模型文件导入、校验、私有保存及重启使用；图中 OTA 下载、断点续传、更新回滚和 CDN 为后续设计，不是当前实现或本轮发布门。后续云端回退也须有真实已配置能力；当前无模型或无可用服务时明确提示，不虚构自动回退。

> 事实源：06 v2 §3.1/§3.5/§3.7、§10.2/§10.4；05 §1；04 §0–§4；09 §9。对应 06 §13 图清单 #6。
> 每步标注契约载体；🔒=不出端边界；②=provider trait；④=LLM 输出校验；⑤=L5 OpenAPI。

## 8.1 主处理流（工序顺序硬约束，不可颠倒）

```mermaid
flowchart TB
    A["① 导入素材（视频/音频 ±字幕）<br/>契约载体：import_material 命令（幂等 key=内容哈希）<br/>§10.4：即全量拷贝至应用私有目录（内容寻址命名）<br/>Android SAF 一次性授权；源文件不持引用<br/>PGS 明确拒绝并提示"]
    A --> B{"有字幕？"}
    B -->|"有（SRT/VTT/ASS/LRC/TXT）"| C["② 解析+编码探测（UTF-8/GBK/UTF-16）<br/>脏字幕线性化（去重叠 cue、按时间重建）<br/>TXT：LLM 划句→forced alignment 反填时间轴<br/>失败→降级阅读稿（显式提示）<br/>🔒 全本地"]
    B -->|"无"| D0["抽轨：libmpv demux 16kHz 单声道 Opus 32kbps 🔒本地"]
    D0 --> GATE{"云端 ASR 命令<br/>同意状态？"}
    GATE -->|"未同意"| G0["返回 LW-CORE-CONSENT-REQUIRED<br/>ViewState.consent.prompt_pending=true<br/>壳渲染同意提示（零自持逻辑）"]
    G0 -->|set_cloud_consent| GATE
    GATE -->|"拒绝且本地可用"| D1["② AsrProvider=本地 whisper.cpp/sherpa-onnx 🔒"]
    GATE -->|"拒绝且本地不可用"| D2["4h 处理阻塞 + 显式呈现原因<br/>（产品决策，非静默失败）"]
    GATE -->|"同意（商业）"| D3["Opus ≈15MB/h 经⑤上云<br/>faster-whisper GPU；音频处理完即删 · 72h TTL"]
    C --> E
    D1 --> E
    D3 --> E
    D0 -.->|"本地路径"| E
    E["③ 碎片（带词级时间戳；SubtitleCue.words 挂点）<br/>契约载体：Fragment / WordSpan 领域类型"]

    E --> F["[工序1] 无损切句：group_fragments（JSON mode，廉价档）<br/>④ 三校验：schema(deny_unknown_fields)+partition 完整+词级 diff 0 增删改<br/>失败重试 ≤2 → 人工"]
    F --> G["min/max 时间戳回填（core 确定性算法，LLM 不算时间）"]
    G --> H["[工序2] 过长句二次切分 resegment（&gt;25s / CJK&gt;24 字 / 拉丁&gt;180 字符）<br/>仍无损，仅拆边界"]
    H --> I["[工序3] 句内受限重写 rewrite_sentence → EditScript(Op v2)<br/>护栏① 规则锁（不可变 token / 句边界锁 / &gt;20% 整句回退）<br/>护栏② verify_equivalence（异构强档；偏离回退+人工标记）<br/>护栏③ diff 可逐句还原；grounded=false 仅角标"]
    I --> J{"需要静音的<br/>Delete/Substitute span"}
    J --> K["mute_spans 计算（core 纯函数，🔒锁1）<br/>词戳齐→精确（30–60ms 保护间隙、连续段合并）<br/>越界→钳制句内；对不齐→只删文本<br/>silence_degraded=true（canonical 事件）"]
    K --> L["media 渲染（只执行归零 volume=0 + 20–50ms fade）<br/>独立新文件 ProcessedAudio{mute_spans,file_path,checksum}<br/>硬不变量：不删时双断言（输出与输入解码域 PCM 样本数相等＋静音段样本全零；不以帧计，容差 ≤1 编码帧归 spike#3）<br/>原始音频永不覆盖；4h 桌面 ≤8min 🔒本地"]
    L --> M["翻译：以清洗版为源<br/>键=(规范化算法版本, 源语言, 目标语言, 句规范化哈希, context:Option——公共域恒 None)<br/>② MtProvider：文本 LLM（ADR-CODEX-08）· NLLB 兜底 · 韩语路由<br/>命中缓存 &lt;50ms；公共缓存万人复用"]
    M --> N["入库 SQLite（双文本/脚本/双音频路径/词戳/时间轴）<br/>③ 迁移链；任务每块落盘"]
    N --> O["统一播放流（ADR-CODEX-10；Rust决定暂停策略）<br/>continuous/intensive=处理版音频+清洗文本<br/>仅句末暂停开关不同；保留位置/当前句/音轨/playing或paused"]
    O --> P["学习/判分：score（core）<br/>免责词表（delete 词）+ 每语种归一化插件<br/>compositionend 后判分（IME 组词期不判）<br/>→ FSRS 调度输入 → srs_queue"]
    P --> Q["SentenceScored 事件 / ViewState fold（事件流，UI 不轮询）"]

    classDef gate fill:#2a1414,stroke:#f85149,color:#e6edf3
    classDef local fill:#0f2417,stroke:#3fb950,color:#e6edf3
    class GATE,G0,D2 gate
    class C,D1,L,K local
```

## 8.2 OTA 下载流（并行旁路，§10.2；pipeline_spec 第二实例）

```mermaid
flowchart LR
    O1["能力宣告缺模型<br/>GetCapabilities / ModelStateChanged"] --> O2["Idle→Checking（版本/语种）"]
    O2 --> O3["磁盘预检 + 容量水位 + 旧语种 LRU"]
    O3 --> O4["Downloading（分块落盘+续传偏移持久化）<br/>ModelDownloadProgress 复用节流契约<br/>源：OTA CDN（模型文件，非用户数据）"]
    O4 <--> O5["Paused（断点续传）"]
    O4 --> O6["Verifying（校验损坏→重下）"]
    O6 --> O7["Activating（失败原子回滚保旧模型）"]
    O7 --> O8["Active"]
    O4 -.失败.-> O9["Failed→Retrying"]
    O9 -.穷尽失败.-> O10["能力降级：回退云端 ASR<br/>（经 GetCapabilities 下发；首启无模型可降级可用）"]
```

## 8.3 同步 cursor 流（商业版，§8；LWW 纯逻辑在 core，driver 在 sync crate）

```mermaid
flowchart LR
    S1["本地变更按类别三策略打包：<br/>答题=append-only 事件流（分区键 material_id,sentence_id；<br/>排序键 device_id,local_seq,event_id）；偏好=句级 LWW；修订=版本并存"] --> S2["sync driver 推送（重试幂等）"]
    S2 --> S3["L5：答题事件合并入库（server_seq 仅审计游标）；<br/>偏好按句 updated_at upsert returning 冲突取后写；修订版本并存冲突标人工"]
    S4["设备 since(cursor)"] --> S5["拉增量"]
    S5 --> S6["core LWW 纯逻辑归并 → 本地落盘"]
    S3 -.回写新 cursor.-> S4
```

## 8.4 契约载体与边界一览

| 流阶段 | 命令/查询/事件 | 跨边界 | 数据是否出端 |
|---|---|---|---|
| 导入 | import_material（幂等=内容哈希） | ① | 否（拷贝进私有目录） |
| 抽轨/静音 | start_processing / TaskStageChanged / SilenceDegraded | ②media | **否**（视频字节与静音渲染全本地） |
| ASR | start_processing；consent 门 | ②Asr / ⑤L5 | 本地否；云端仅 Opus（同意后，72h TTL） |
| 切句/重写/校验 | （任务内） | ②Llm（BYOK 或⑤） | 文本经 LLM（BYOK 用户自担/商业⑤） |
| 翻译 | （任务内） | ②Mt | 清洗版句文本；缓存键内容寻址 |
| 入库 | 查询快照 fold | ③ | 否 |
| 判分/复习 | submit_dictation / SentenceScored | 无外部 | 否 |
| OTA | ota 命令族；ModelStateChanged/DownloadProgress | CDN（模型下行） | 用户数据否 |
| 同步 | sync；CloudConsentChanged | ⑤ | 学习记录三策略（答题事件流/偏好/修订，同意后；ADR-U0-04） |

> 销账：Q21 已裁（ADR-U0-05）：export＝学习数据导出（错题/复习 JSON，用户可取文件）；处理产物不打包导出（导入即拷贝私有目录，本就用户可见）；学习总结导出列未来需求登记。M→N 段产物流向注记＝学习数据 JSON 随 export stage 落用户可取文件。仍开放：Q22（切句/重写文本在商业版是否经 L5 中转还是端直连供应商，05 图显示开源 BYOK 直连、商业走 L5，已按此绘制）。
