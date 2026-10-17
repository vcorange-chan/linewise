# 极客版自用候选打包记录

源码固定为 `d724b2227bf51adbc8bfbf40b6a25c839c988733`，隔离目录为仓库下 `target/geek-release-source-01`。结束时该 worktree 的 Git 状态干净；原工作区的 `executor_diff.txt` 未修改。精确文件、输入和日志哈希见[机器记录](geek-candidate-d724b222.json)。此记录不修改功能验收进度。

产物位于隔离目录的 `target/geek-release/`：

| 产物 | 字节数 | SHA256 |
| --- | ---: | --- |
| `OMP-geek-windows-x64-d724b222.zip` | 37680753 | `dbed163ce98f33e82207a122e2e2877052089c8515d95ec0bd04781e956fcba0` |
| `OMP-geek-android-d724b222.apk` | 88383369 | `4a2e41b7421295676100a9b72f42db73c42330c8c3dd903db48f5bf3e8bbed72` |
| `manifest-d724b222-Android.json` | 3504 | `263b2198cfaac0b1cfe5ad26c5c6cccfd3d7fbd0c63678bfc22ae33c1bbc239c` |

Windows 实际 Release 编译、核心文件/安装清单检查和 ZIP 内精确许可证字节检查均通过。它完成于工具会话 `16090` 的 Windows 阶段；后续 Android 阶段失败，所以该次 `Both` 命令整体仍为失败，未生成成功的 Both manifest。

Android 随后在同源码的原 C: 路径单独执行，工具会话 `17023` 最终退出码为 0；真实构建 393.3 秒。包内 arm64-v8a 和 x86_64 的 Rust/Whisper 库架构、16KiB LOAD 对齐、精确输入哈希、notice 及公开签名检查均通过。实际 aapt 显示 `debuggable=false`，版本为 `dev.linewise.linewise_app` / `1.0.0(1)`。

Android 为 Release 优化构建，仍使用现有开发证书，公开 SHA256 为 `90672631504565476d74bae8f51b0a2d791a8aedefa7b71c80c8e0653dfe212c`；manifest 如实标记 `debug_signing_certificate=true`、`distribution_identity_confirmed=false`。未复制、读取或更换私钥，本打包任务没有安装应用。

## 构建过程与守门

- 最初 Windows 构建因隔离目录过长触发 MSBuild MAX_PATH。失败生成目录保留，临时 W: 盘符只指向同一隔离源码，未修改系统长路径设置。
- 干净 LF checkout 暴露许可证旧 CRLF 摘要错误；提交 `d724b22` 将共用精确字节门绑定 Git 原件，新增真实 Git blob 的两端正反例。16 项发布检查与 11 项原生身份检查通过。打包文件不做换行归一化后放行。
- 两 ABI JNI 在隔离目录实际重新编译，run `20261017T173321Z-f2a0f79680fb`。固定上游由本机只读共享克隆取得，未使用旧 CMake 产物、overlay、量化工具或模型。旧输入由 builder 归档；最终包使用新输入。
- 第二次 Both 在生成有效 Windows ZIP 后，Android 因 Kotlin 增量缓存跨 C:/W: 根失败。只归档本次 Android 生成目录，Windows/JNI/vendor 均保留；手机端改用 C: 原路径执行单端构建。没有补写 Both 成功记录。

实际打包使用 `-SkipChecks`，官方 Android manifest 如实保留 `checks_skipped=true`。已有[完整客户端回归](../current-client-regression-20261018-07.json)记录同候选源码 Flutter 100 passed / 4 skipped 与 analyze 通过；其中引用的[先前 Rust 回归](../current-regression-20261018-03.json)为 582 passed / 20 ignored 与严格 Clippy 通过。跳过项与忽略项没有记成通过。

## 此记录的边界

两端候选已分别交接运行验证，本记录写入时尚未收到该候选的最终运行结果。旧 07 包的原生库运行证据不能代替本次新库真机验证。完整第三方媒体许可审查尚无完成结论；此处只证明 pinned Whisper notice 的准确打包。外部语义服务质量、人工听辨与长素材模型验收仍由各自证据记录。
