# 09 · Deployment 部署图：Windows / Android 端侧 + L5 拓扑 + OTA CDN

> 当前发布范围（ADR-CODEX-06，2026-10-18）：本轮极客版验收本地模型文件导入、校验、私有保存及重启使用；图中 OTA 下载、断点续传、更新回滚和 CDN 为后续设计，不是当前实现或本轮发布门。后续云端回退也须有真实已配置能力；当前无模型或无可用服务时明确提示，不虚构自动回退。

> 事实源：06 v2 §6/§8、09 NFR §8；06 §13 图清单 #7。
> 端侧 Rust 核心五端可编译（Linux/macOS/iOS 为编译目标，首发 Windows + Android）。
> U0 核对：ADR-U0-01..08 均不涉及部署拓扑，无变化。

```mermaid
flowchart TB
    subgraph WIN["Windows 桌面端（NSIS / MSIX）"]
        WAPP["Flutter UI 壳（同一套 Dart 代码）"]
        WDLL["Rust 动态库 DLL（标准 cargo 产物）<br/>ffi+app+core+providers+storage+media+sync+adapters 静态链接"]
        WMPV["libmpv 随包（+15–25MB/平台）<br/>内置 FFmpeg：demux/静音渲染"]
        WFS[("应用私有目录<br/>SQLite(WAL) · 双音频 · OTA 模型(base140/small460/量化40-150MB)")]
        WKEY["Credential Manager（BYOK key）"]
        WTRAY["Windows 系统托盘任务 · 完成系统通知"]
    end

    subgraph AND["Android 端（APK/AAB · cargo-ndk arm64-v8a，必要时 armeabi-v7a）"]
        AAPP["Flutter UI 壳（同一套 Dart 代码）"]
        ASO[".so（arm64）Rust 核心五端可编译"]
        AMPV["libmpv（cargo-ndk 自编译 FFmpeg<br/>增幅 ≤15MB 退出判据；否则 MediaExtractor 重验）"]
        AFS[("SAF 一次性授权 → 导入时拷贝进私有目录<br/>不依赖持久 URI 权限")]
        AKEY["Android Keystore（BYOK key）"]
        AFC["前台服务 + 通知栏进度"]
    end

    subgraph L5TOPO["L5 云端拓扑（商业版 · 无状态水平扩）"]
        LB["LB / 蓝绿发布"]
        GW1["axum 网关 #1"]
        GW2["axum 网关 #N<br/>tower 限流计量 · X-Request-Id"]
        RQ[["Redis Streams<br/>哨兵→集群<br/>队列/热点缓存/实时特征"]]
        GPU1["faster-whisper GPU worker"]
        GPU2["GPU worker …<br/>KEDA/cron 按队列深度伸缩"]
        PGM[("PostgreSQL 主")]
        PGS2[("从 · 读写分离<br/>按语种分区 → Citus")]
        S3[["S3 兼容（MinIO 起步可平迁）<br/>音频对象 72h TTL 生命周期<br/>删除作业独立监控失败即 page"]]
        OTEL["OpenTelemetry → Loki/Tempo/Grafana"]
    end

    CDN["模型 OTA CDN<br/>Whisper 模型按语种下发（iOS 仅数据文件）"]

    WAPP --- WDLL --- WMPV
    WDLL --- WFS
    WDLL --- WKEY
    WDLL --- WTRAY
    AAPP --- ASO --- AMPV
    ASO --- AFS
    ASO --- AKEY
    ASO --- AFC

    WDLL -. "开源 BYOK 直连（可选）" .-> EXTLLM["外部 LLM/MT 供应商"]
    ASO -. "开源 BYOK 直连（可选）" .-> EXTLLM
    WDLL == "商业：REST /v1（边界⑤）Opus 音频/同步" ==> LB
    ASO == "商业：REST /v1" ==> LB
    WDLL -. OTA .-> CDN
    ASO -. OTA .-> CDN
    CDN -. OTA .-> LB

    LB --> GW1 & GW2
    GW1 & GW2 --> RQ
    RQ --> GPU1 & GPU2
    GW1 & GW2 --> PGM
    PGM --- PGS2
    GPU1 & GPU2 --> S3
    GW1 & GW2 -. tracing/metrics .-> OTEL
    GPU1 & GPU2 -. tracing .-> OTEL
```

## 部署要点

| 主题 | 端侧（Windows/Android） | L5 |
|---|---|---|
| 产物 | DLL（cargo 标准产物）/ .so arm64（cargo-ndk，CI 矩阵） | 网关镜像（无状态蓝绿）+ worker 镜像 |
| 媒体内核 | libmpv 随包 +15–25MB/平台；内部 FFmpeg；不依赖已归档 ffmpeg-kit | — |
| 存储 | 应用私有目录；SQLite 单写者 WAL；素材导入即拷贝（内容寻址命名）；双份 4h 音频 ≈110MB | PG 分区/读写分离；S3 + 72h TTL |
| 密钥 | Credential Manager / Android Keystore；不入日志 | OAuth scope：progress:read/write/billing |
| 后台 | Windows 托盘；Android 前台服务+通知；崩溃自恢复、完成通知 | worker 按队列深度自动伸缩 |
| 观测 | 脱敏诊断包本地导出（商业 opt-in 上报）；silence_degraded 句比例超阈告警 | OTel→Loki/Tempo/Grafana；SLO：P95、缓存命中率、积压、删除成功率 |
| 内存 | Android 400MB 为非阻断优化目标（ADR-CODEX-02），目标真机实测；流式分块避免整片驻留 | — |
| 模型 | 不进安装包，按语种 OTA 存私有目录；LRU 清理；失败回退云端 ASR | — |

> 质疑：Q23（06 §13 写 Windows（DLL），09 §8 分发写 NSIS/MSIX 而 Android 写 APK——与 §13 的 AAB 表述以哪个为商店产物口径，本图并列 AAB/APK）；Q24（MinIO 起步是开发环境还是商业生产自托管，文档未写平迁触发条件）。
