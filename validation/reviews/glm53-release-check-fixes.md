# 发布检查遗漏修复交接（GLM-5.3 → Codex 复核）

日期：2026-10-18。依据：`validation/reviews/glm53-release-audit.md` 缺口 W2（Windows 内容门 4 项 vs 实际原生文件集）与 A4（RequireWhisper 只验 .so 存在性）。未触碰 Dart/Rust/Kotlin/产品文档/依赖版本；未创建签名、未改签名政策、未实现模型下载器；未运行完整打包/模型/设备测试；未执行任何 git 操作。

## 修改文件（4 个，均属任务允许范围）

1. **`scripts/release_support.py`（新建，115 行）**
   - 命令 `verify-windows-contents --release-dir <dir> [--manifest <install_manifest.txt>]`。
   - 两个证据层：①功能核心集 9 项（exe、Rust 桥、Flutter 引擎、data、icudtl.dat、libmpv-2.dll、两个 media_kit 插件、secure_storage 插件），每项注明必要性，manifest 缺失也必须过；②Flutter 构建自产的 `install_manifest.txt` 全部条目必须在 release 目录存在（数据驱动，不硬编码开发机文件全集）。
   - exe/dll 做最小 MZ 魔数检查（捕获占位/损坏文件）；manifest 行无法解析为 `runner/(Debug|Release)/...` 时显式失败（格式变化不静默跳过）。
   - 输出 JSON 证明（verified 条目清单/来源）；失败非零退出并列出 missing / not_a_windows_pe_image。

2. **`scripts/build-geek-release.ps1`**
   - 新增 `$releaseSupport` 与通用 `Read-Proof`（原 `Read-MediaProof` 变为其包装，行为不变）。
   - Windows 分支原 4 项 foreach（:58-60）替换为 `verify-windows-contents` 调用（:61-63），manifest 取 `apps/linewise_app/build/windows/x64/install_manifest.txt`（flutter build --release 后自产）。流程其余（notice 复制→压包→archive 复核→manifest）不变。
   - 修复一处语法：throw 拼接（`Read-Proof` 内），ParseFile 通过。

3. **`scripts/verify-android-apk.ps1`**
   - ELF64 校验抽为 `Test-Elf64`（magic/类/字节序/e_machine/程序头表边界/PT_LOAD≥16KiB/至少一个 LOAD），原 ffi 逻辑等价迁入。
   - `-RequireWhisper` 时对 `liblinewise_whisper.so` 执行**同一**校验（存在性→GetEntry 缺失即 throw；ABI 机器码按 `$machines` 表）——即审计 A4 修复。
   - 新增 `Add-Type -AssemblyName System.IO.Compression.FileSystem`（Windows PowerShell 5.1 下 ZipFile 类型默认不可用；PS7 无影响）。

4. **`scripts/test_release_checks.py`（新建，10 用例）**
   - Windows（5）：好夹具过 / 核心缺 libmpv-2.dll 败 / manifest 条目（d3dcompiler_47.dll）在 release 目录缺失败 / 非 PE 的 media_kit 插件败 / 无 manifest 时核心集仍检查。
   - Android（5）：对齐 whisper 过 / 缺 whisper 败 / whisper 错机器码（arm64↔x86_64 双向）败 / whisper 4KiB 对齐败（报 16 KiB）/ x86_64 夹具错 ABI 败。
   - ELF 夹具为测试内构造的最小合法 ELF64（PT_LOAD p_align 可参数化），不依赖仓库二进制。

## 测试结果（本机实跑）

```
py scripts/test_release_checks.py  → Ran 10 tests ... OK
py scripts/test_check_drift.py     → Ran 2 tests ... OK（无回归）
ParseFile(build-geek-release.ps1 / verify-android-apk.ps1) → PARSE OK
```

实文件冒烟（只读）：`verify-windows-contents` 对真实 Debug 构建目录 + 真实 install_manifest.txt：core 9 + manifest 24 条全部 verified，JSON 证明输出正常。

## 已知边界 / 剩余限制（未做，需 Codex/后续批次）

- 未跑 `build-geek-release.ps1` 完整打包（含 flutter/cargo 检查链）；新内容门的 release 路径首次实跑要等下一次正式出包。
- 审计 L1（mpv/FFmpeg notice 缺口）、L2（release 签名 + `--expected-certificate-sha256` 必传化）、S3（-SkipChecks 降级）、S4（mpv 7z 来源钉哈希）按任务限制**未动**，仍开放。
- `install_manifest.txt` 当前仓库内是 Debug 配置产物；release 构建后会被 flutter 重新生成为 Release 路径，解析对两种配置均接受（测试覆盖 Debug 段）。
- 临时 parse-check 脚本已删；工作区新增/修改仅上述 4 文件 + 本报告。

## 给 Codex 的复核点

1. `scripts/build-geek-release.ps1:61-63` 调用参数与 manifest 路径约定。
2. `verify-android-apk.ps1` 中 `Read-EntryBytes`/`Test-Elf64` 与原逻辑等价性（重点：原 throw 文案 `Rust bridge is not the expected...` 现统一为 `Native library is not the expected...`，若下游有文案匹配请指出）。
3. 核心集 9 项是否要与审计报告 W2 的 ANGLE 全套（d3dcompiler_47/libEGL/libGLESv2/vk_swiftshader/vulkan-1/zlib.dll）并入硬核心——当前它们依赖 manifest 层覆盖（装了就该有），未单列硬门。

## Codex 复核与补正（2026-10-18）

以上为 GLM 交接时的原始报告。Codex 独立复跑发现 `powershell.exe -NoProfile` 在当前宿主环境无法解析原脚本已有的 `Get-FileHash`，正常 ELF 夹具因此仍非零退出；改为 .NET SHA-256 流式计算后通过，并非跳过 APK 哈希。另补三项反例：零字节 DLL、无 manifest 时缺 Flutter 应用 assets 目录、Release 目录误用旧 Debug 清单，均明确失败；核心目录因此为 10 项。

Codex 终态：`scripts/test_release_checks.py` **13 项全部通过**。实际现有 Windows Debug 目录与其生成清单只读冒烟通过（清单 24 项），完整 Release 出包仍待执行。本批不变更签名政策、不创建密钥、不把此脚本回归作为正式包或真机验收。
