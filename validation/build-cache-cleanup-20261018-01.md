# 历史编译缓存清理

用户明确授权清理 OMP 无用编译缓存，并要求不影响当前构建。本轮已完成，逐路径收条见 [JSON](build-cache-cleanup-20261018-01.json)。记录 ID 按任务启动日保留；执行 UTC 为 2026-10-18 13:58:43–13:59:48，期间本地日期已跨至 10 月 19 日。

- 仅清理 11 个已退出旧 source clone 内的 129 个生成子目录：Cargo `deps/incremental`，以及 Android 合并/剥离原生库、dex、压缩资源中间件。
- 删除 16,976 个编译文件，逻辑大小 **21,901,154,820 字节（20.397 GiB）**，删除错误 **0**。
- 清理起止 C 盘空闲 **68.441 → 87.813 GiB**，观察到净增 **19.372 GiB**。Windows 编译同时运行，净增包含同期其他磁盘写入，不能作为精确物理回收量。
- 没有整删 clone，没有清理主 `target/debug`、主 Flutter `build/.dart_tool`、当前 Windows `geek-client-source-01` / `W:`、当前 Android `geek-speech-source-01`，没有停止任何进程。
- 全部安装包、manifest、构建收条、验证日志/证据、模型、课程、raw、数据库、源码与其他 AI 未提交更改均不在删除范围；旧 clone 中的 `outputs` 和真实原生测试目录保留。

| 旧 clone | 删除逻辑大小 GiB |
|---|---:|
| native-projection-source-01 | 2.223 |
| geek-release-source-01 | 1.736 |
| geek-services-source-01 | 3.234 |
| session-exit-release-source-01 | 2.075 |
| geek-picker-source-01 | 2.588 |
| geek-notices-source-01 | 1.943 |
| geek-ctc-source-02 | 1.943 |
| shutdown-release-source-01 | 1.736 |
| geek-ctc-source-01 | 1.485 |
| media-memory-profile-source-01 | 0.778 |
| release-readonly-source-01 | 0.656 |

每次递归删除前，用同一原生 PowerShell 解析绝对路径，要求其同时位于主仓库 `target/` 与允许的旧 clone 中；检查祖先/后代均无 reparse/junction，拒绝含安装包、媒体、数据库、日志等保护内容的目录，并重新核对相关构建进程无引用。主代理另行核验 129 条删除路径与当前主保护集合交集为零。

清理后核对：当前 Android 7720 APK 和 manifest、Windows 活动 clone 中旧 a1 的两端包与两份 manifest，共 **6 个文件 SHA-256/大小前后全部一致**；两个活动 clone 仍固定 `7720dcbc978b1aa75a40c186759a2dfbfc737b24`，跟踪源码均 clean。Windows 构建所有者在实际轮询原 session `61305` 时确认同一构建仍在正常编译，没有终态错误；本清理不宣称该构建已经成功。

后续复用两个现行平台缓存，历史验证证据和已发布包继续保留。本轮没有扩大为主仓库或全盘清理，也没有改变产品功能或进度勾选。
