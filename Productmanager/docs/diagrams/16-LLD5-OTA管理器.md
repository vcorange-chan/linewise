# 16 · LLD-5 OTA 管理器（LRU / 水位 / 回退）

> 事实源：06 v2 §10.2、§2.5（GetCapabilities 降级）；09 NFR §6。06 §13 图清单 #10。
> OTA 七态机是 pipeline_spec 第二实例（端云共享 spec 首战）；本图画管理器模块结构——磁盘管理、断点续传、原子切换、降级联动。
> U0 核对：ADR-U0-01..08 无 OTA 条目，无变化。
> 当前发布范围（ADR-CODEX-06，2026-10-18）：极客版先用已有本地模型文件选择、校验、私有保存及重启流程；下文自动下载/断点续传/更新回滚为后续设计，不是当前实现或本轮发布门。

## 16.1 结构图

```mermaid
flowchart TB
    subgraph DRV["ota 管理器（端侧 driver，app 内模块或 app 装配的服务）"]
        API["命令面（命令目录 ota 命令族）<br/>check / start / pause / resume / cancel"]
        FSM["七态迁移推进<br/>消费 core::pipeline_spec::ota（纯函数）<br/>自身不拥有迁移定义"]
        PRE["磁盘预检<br/>容量水位 watermark<br/>旧语种模型 LRU 选择"]
        DL["分块下载器<br/>分块落盘 + 续传偏移持久化<br/>进度复用节流契约（percent 单调/终态必达）"]
        VFY["校验器<br/>checksum/签名；损坏→重下"]
        ACT["原子激活器<br/>新模型暂存 → 指针切换 → 失败回滚保旧模型"]
        API --> FSM
        FSM --> PRE --> DL --> VFY --> ACT
    end

    subgraph CORE["core::pipeline_spec"]
        OTASPEC["ota 迁移表（七态主链+失败分支）<br/>自带 golden；端云共享 🔒2"]
    end
    FSM --> OTASPEC

    CDN["模型 OTA CDN<br/>Whisper base~140/small~460/量化 40–150MB<br/>iOS 仅数据文件"]
    DL --> CDN

    FS[("应用私有目录<br/>models/ 内容寻址 · manifest 指针<br/>旧模型保留至激活成功")]
    PRE --> FS
    DL --> FS
    ACT --> FS

    EVT["事件 ▲：ModelStateChanged / ModelDownloadProgress<br/>进事件目录（golden）"]
    FSM --> EVT

    CAP["GetCapabilities 装配注入<br/>穷尽失败→宣告云端 ASR 降级<br/>首启无模型可降级可用"]
    ACT -.激活失败保旧.-> CAP
    DL -.穷尽失败.-> CAP
```

## 16.2 策略表

| 策略 | 规则 |
|---|---|
| 磁盘预检 | Checking 后、Downloading 前：剩余空间 ≥ 模型大小＋水位余量；不足先触发 LRU |
| LRU | 旧语种模型按最近使用淘汰；当前/回滚目标模型不淘汰；与私有目录容量水位、清理策略同册（运维文档 §10.4） |
| 断点续传 | 分块落盘＋续传偏移持久化；任意断点杀进程续跑不重来（验收项） |
| 校验 | checksum/签名失败 → Verifying → Downloading 重下 |
| 原子激活 | 新模型下载到暂存位，manifest 指针单步切换；失败原子回滚——旧模型始终可用（验收项） |
| 失败重试 | Failed → Retrying 退避；穷尽失败不卡死功能：回退云端 ASR |
| 能力联动 | 降级经 GetCapabilities 下发；ModelStateChanged 让壳呈现状态；首启无模型可降级可用 |
| 进度 | ModelDownloadProgress 复用节流契约（percent 单调非减、允许合并、终态必达） |
| iOS 纪律 | 以数据文件下发，不下发可执行代码 |

## 16.3 与任务机/契约的关系

- 同一份 pipeline_spec 机制：ota 迁移表与任务迁移表并列两个实例，trace 受同一 trace checker 偏序约束（🔒2/🔒3）。
- 模型不进安装包、不占 APK/AAB 体积（libmpv 随包 +15–25MB 是另一件事）；模型存 app 私有目录。
- 商业/开源差异：开源版 BYOK/本地 ASR 场景 OTA 失败的回退目标取决于能力宣告（本地无云端权限时呈现显式原因，参考同意门分流）。

> 质疑：Q32（OTA 管理器是 app 内模块还是独立 crate/worker——06 §2.2 九单元未单列 ota crate，本图按"app 装配的端侧服务模块"绘制）；Q33（LRU 水位具体数值与"旧语种"判定窗口文档未定，留运维文档）；Q34（模型 checksum/签名机制（公钥分发）文档未写，图中按存在校验器绘制，机制待补）。
