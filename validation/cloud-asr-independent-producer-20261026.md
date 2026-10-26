# 云端ASR独立生产离线收条（2026-10-26）

独立树：D:/Projects/Linewise-asr-producer-20261026；分支codex/independent-asr-producer-20261026，基线ebb709c。当前真实GUI/课程继续由root观察，本批没有启动App、ASR、模型或远程API，没有读写真实验收DB；测试使用专属D目录里的SQLite与受控provider。

## 变更

- Core新增独立调度枚举；bootstrap新受理的sealed cloud任务冻结`cloud_asr_scheduling_recipe=independent_sealed_deliveries_v1`。原UUID缺省None不升级，原生命令/Whisper RecordedSource不选择此字段。
- 同owned job顺序生产，原件落盘后只传索引/范围/LocalAsrRequest及task/request/raw hashes。通道按需增长、最大冻结delivery_count，既不提前按count分配大数组，也不缓存Subtitle/全文/音频。
- 文字消费只走replay_saved并比较原件receipt，不重复计数或报告ASR；ASR独立到100%。原provider、logical ASR身份、切片原路径、业务pure scope均不变。
- 成功、取消、消费者错误/panic先异步等producer退出信号，再join已退出线程；并行文字分支失败先取消既有token。只在整个owned future被外部直接drop时使用同步cancel/join最后兜底。
- storage既有严格payload白名单新增此typed字段并验证cloud/sealed绑定；不增加表、迁移或改变pure身份。

## 通过的检查

共同features：factory-sqlite,factory-http,factory-native-ctc；CARGO_TARGET_DIR=D:/Projects/Linewise-artifacts/target-manual-structure，TEMP/TMP均D。各agent串行交接；切回本树后刷新本树core源mtime（字节未变），日志确认本树core及path依赖实际重编译。

1. `cargo test -p linewise-bootstrap --features factory-sqlite,factory-http,factory-native-ctc --lib independent_ -- --test-threads=1`：11/11（新8项执行fixture+1项冻结契约，另2项既有同关键词检查）。
2. 加强真实后继queue和pure身份断言后，`cargo test -p linewise-bootstrap --features factory-sqlite,factory-http,factory-native-ctc --lib course_batch_pipeline:: -- --test-threads=1`：48/48，81.02s；包含新producer、旧None cloud、空窗、流式进度、V6接力、原生RecordedSource与取消/恢复。
3. `cargo clippy -p linewise-core -p linewise-storage -p linewise-bootstrap --features factory-sqlite,factory-http,factory-native-ctc --all-targets -- -D warnings`：exit0，27.26s。
4. `git diff --check`：通过。

## 关键证据

- 首个文字请求闸门未释放时，真实SQLite已有6/6 ASR raw，ASR=3,600,000/3,600,000 Completed；放行后消费完成，ASR send仍6次，另外3份joint text raw，总9份。
- 控制第3个ASR已观察取消但暂不退出，拥有者run仍未返回；真实SQLite已排队后继任务，此时claim_next仍None。退出闸门释放后才结束；错误、取消及panic三条路径均成立，没有第4片send。
- 整空20min业务窗不调用文字；完成后重放无新识别。识别全落盘但文字尚未消费的恢复再制课，ASR send仍原4次。
- Unknown原件第一次send后无raw，恢复仍无raw且总send只有1次，未自动重发。
- 新/旧调度的pure业务处理identity完全相同；历史None序列化原字节不变，新UUID才选新调度，未知枚举拒绝。
- 有效4小时44.1k mono PCM的纯坐标fixture计算出超过24段，支持同一独立producer启动；预取消不触碰大音频/服务。没有24硬限制或静默旧流程回退。

高采样率检查是坐标/启动纯fixture，不是真实长音频或厂商性能实验；上述检查只证明源码与离线协议，新包与实际运行由root另行验收。架构边界见docs/cloud-asr-independent-producer.md。
