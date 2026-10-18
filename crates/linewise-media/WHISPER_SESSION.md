# Windows 原生 Whisper 块会话

本轮运行时不依赖 Python。`WhisperChunkRuntime` 使用随包的
`linewise-whisper-worker.exe`（固定 whisper.cpp d1be6fde / 1.9.5 CPU），
Windows 与 Android 共用 `native-whisper/shared_engine.hpp` 的 PCM、重采样和推理实现。
模型为用户导入的 GGML `.bin`，不下载模型，不运行 shell/脚本/子模型。

## 共用边界

- 队列、30 秒计划、完整原件、游标 CAS、哈希链、UUID/模型/语言冲突和恢复授权
  仍由 core/storage/bootstrap 统一实现。原生 worker 只按授权窗口执行一次。
- Flutter/headless 共用 `AudioSource` / `AudioPcm` 路径；Dart 不做识别、切句或恢复判断。
- `WhisperConfig.runtime` 新增可选 `whisper_cpp_v1`，旧 None 不序列化，保留旧命令字节和
  `local-whisper-python-v1` 身份解码。新 native 身份为 `local-whisper-cpp-v1`，不冒充旧引擎。
  旧任务可重放已完成 raw；没有结果的旧任务明确报原运行时不可用，不偷偷更换执行配方。
- 本批不做自动模型下载、CUDA 可用性承诺、账号/付费、云未知请求重发或跨块隐含 token 状态。

## 会话与退出凭据

1. 构造无 IO；recipe 绑定原生 worker SHA256、固定 vendor、CPU/greedy、线程数、独立上下文
   和重采样版本。模型 SHA256 另绑定到计划。
2. `prepare` 验证源 PCM/模型 hash/长度/整数帧，以 FILE_SHARE_READ 锁住源、模型和 worker。
   随后仍由既有 `OwnedJobChild` 原子创建受 job 约束的 suspended 进程，禁止额外子进程。
3. 上层先持久绑定实际 coordinator/runner incarnation，再发 `load`。模型只加载一次。
4. 每个 `next` 恰好一个 30 秒原帧窗口。worker 生成完整 v2 raw，SHA256 绑定精确 response
   字节，Flush 后同目录 no-replace 发布，最后才 ACK。Rust 持久游标后才授权下一块。
5. 失败/丢 ACK 后不在该会话重发；共享 coordinator 在实际退出后检查完整 raw，保留已完成前缀。
6. 取消仍通过准确进程 HANDLE；不能把取消受理当退出。`close` 实际 terminate/wait 所有自有
   子进程并 join 有界 reader，外层再 join watcher 才能签 NativeStopProof。
   prepare 后置失败仍持 owner，cleanup wait 失败不得释放或猜测停止。

## 构建与验证边界

离线固定 vendor 已存在时：

```powershell
cmake -S crates/linewise-media/native-whisper -B target/whisper-windows-native -G "Visual Studio 17 2022" -A x64 -DWHISPER_SOURCE_DIR=<repo>/target/vendor/whisper.cpp
cmake --build target/whisper-windows-native --config Release --target linewise-whisper-worker -- /m:1
```

需要 MSVC x64、CMake、Windows SDK（bcrypt/psapi）；静态链接 whisper/ggml。
开发协议夹具仍可显式使用 Python，但只在 Rust `cfg(test)` 内，产品不内嵌脚本。
历史 Python worker 移到 `tests/legacy_whisper_chunk_worker.py`，只供历史协议回归。

新 native 的实际模型、取消/恢复、完整制课及双端包须由对应本轮收条证明；
旧 Python 4h/模型实测是历史证据，不替代新原生模型验收。
