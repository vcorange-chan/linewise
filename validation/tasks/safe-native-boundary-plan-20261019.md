# Rust 原生边界 safe 化方案（仅方案，未实施）

核对日期：2026-10-19。源码基线：`2c5e7a2e2107ba0d66e9e7f900e141bc794c1b46`。

**建议本轮不改。业务调用已经是 safe Rust；Windows 系统调用和跨语言指针接收仍需要一个受控的 unsafe 边界。将它们移进另一个依赖，可以减少本仓库的 unsafe，却不能消除这些操作的安全责任。**

范围遵守用户“先不改，先想方案”的裁定。本文不新增运行层、队列或协议，不改变已冻结的两端候选，也不安排离线模型工作阻塞首发。

## 1. 当前代码在哪里

| 层 | 已核对位置 | 实际含义 |
| --- | --- | --- |
| 六业务 crate | `linewise-core/src/lib.rs:18`、`linewise-app/src/lib.rs:2`、`linewise-providers/src/lib.rs:10`、`linewise-storage/src/lib.rs:7`、`linewise-media/src/lib.rs:3`、`linewise-bootstrap/src/lib.rs:2`（路径均以 `crates/` 为前缀） | 均有 `#![forbid(unsafe_code)]`，自己的源码不能直接写 unsafe。不是整个程序及所有依赖的无 unsafe 证明。 |
| Windows 边界 | `crates/linewise-windows-process/src/lib.rs:1-4`、`src/windows.rs` | 对外提供 safe 的进程所有权和退出观察接口；内部使用 `windows-sys = 0.61.2`。启用 `deny(unsafe_op_in_unsafe_fn)`。 |
| 生成 FFI | `crates/linewise-ffi/src/frb_generated.rs:1-2,41,63-70` | `flutter_rust_bridge 2.13.0` 生成；`Dart2RustMessageSse::from_wire` 接收跨语言指针、长度及所有权。不能手改生成文件删 unsafe。 |
| 已有 safe 复用 | `crates/linewise-windows-process/src/windows.rs:337-338`；`crates/linewise-bootstrap/src/windows_installation.rs:40-46` | 管道的 `OwnedHandle → File` 已经用 safe 转换；安装依赖版本探测已经使用 safe `std::process::Command`，没有为普通启动另写 WinAPI。 |
| Android JNI | `crates/linewise-ffi/src/native_jvm.rs:29,68,91,124` | 手写 Rust 调用通过 `jni` 的封装；本次检索未见手写 unsafe。不能由此推出 JNI、C++ 或 VM 内部不含不安全操作。 |

检索本仓库 Rust 源码（排除 target）：Windows 文件有 32 个包含 `unsafe` 关键字的源码行，其中一个是 `unsafe extern` 函数指针类型；生成桥有 27 个 unsafe 块。该数字只是定位清单，不代表安全评分，也未展开依赖或宏。

## 2. 哪些可替换，哪些应保留

| 操作 | 可行方向 | 本项目的选择及代价 |
| --- | --- | --- |
| 普通文件、管道读写、参数构造 | 使用 `File`、`Read/Write`、`OwnedHandle` 和 `Command` 等 safe API | 已经大量采用。今后新增普通工具调用继续复用现有 `media::process`，不增加原始句柄调用。 |
| Windows HANDLE 取得及接管 | 可采用提供所有权封装的依赖，把原始 HANDLE 转换集中到其内部 | 当前已集中到 `owned()` 与 `OwnedHandle`。没有在当前依赖中找到可以等价替换整套生命周期协议的现成 safe API；只为减少关键字换依赖，收益有限，另增版本、许可和语义核对成本。 |
| 原子加入 Job、挂起启动、持久化身份后恢复线程 | 必须保留这些能力；未来若找到完整封装可替换边界内部 | `windows.rs:237-375`。不能直接换成普通 `Command::spawn()` 后再分配 Job：这会出现子进程先执行、父进程后补约束的窗口。现有出生身份、取消和恢复规则依赖这个先后关系。 |
| 精确终止、等待、进程出生身份与 PID 复用核验 | 可以保留现有 safe 对外接口，内部继续调用 WinAPI | `windows.rs:392-504,677-744`。不能以 PID 存在、取消已受理或超时替代实际退出，也不能以通用进程枚举信息削弱同一 HANDLE 的身份核验。 |
| 启动周期标识 | 将动态查询独立为更小的私有模块，保留兼容失败结果；后续再评估替代来源 | `windows.rs:513-578` 使用动态解析与函数指针转换，是应优先人工审阅的位置。现有 README 明确 native class 90 不属于稳定公开 Win32 契约。改用估算开机时间或临时 UUID 会改变恢复语义，不能当作 safe 替换。 |
| Dart/Rust 指针转换 | 保留生成桥；改桥协议或生成器才可能改变具体实现 | 指针的有效范围、分配来源和所有权不能凭 safe 函数签名自动证明。自己写一个 safe 函数包住 unsafe，只是增加封装，不是消除风险。手改生成代码会在下次生成时丢失。 |
| 第三方依赖内部的 unsafe | 通过依赖边界、版本锁定与供应链维护控制 | `forbid` 不传递给依赖。用不同库不能自动证明整个程序无 unsafe；本次没有做全依赖安全审计。 |

## 3. 首发之后可执行的最小批次

1. **先保住已有 safe 调用面。** 不让业务 crate 取得裸 HANDLE 或原始跨语言指针；沿用 `OwnedJobChild`、`ProcessCancellation`、`ProcessObservation` 等接口。无需迁移业务入口。
2. **只收紧边界实现。** 逐处核对现有 `SAFETY` 注释对应的有效句柄、长度、对齐、生命周期和唯一释放事实。优先检查 `boot_identity()` 动态解析和 `Attributes` 缓冲/句柄生命周期。发现具体缺陷才修改，不为清零 unsafe 改架构。
3. **若确有 safe 等价实现，再逐项替换。** 验收前提是保留原子入 Job、挂起期间绑定身份、实际退出、子进程域清空、Unicode 管道和 PID 复用保护，不能拿更短代码换掉这些行为。已有进程所有权回归可复用。
4. **生成桥跟随生成器维护。** 升级另立小批次，同时重新生成 Rust/Dart 绑定并验证实际 DLL 与 Android JNI；不在主线整合包构建期间升级。

不建议新增进程代理、JSON 中转服务或另一套沙箱，仅为把本仓库 unsafe 数字降到零。这些方案会增加部署与故障面，并不移除操作系统或跨语言边界。

## 4. 收益、成本与本轮结论

- 当前收益已具备：业务层由编译器禁止直接 unsafe；系统边界集中；句柄由 RAII 管理；普通调用者使用 safe API。
- 后续最值得投入：缩小并审阅危险边界，尤其动态符号与启动属性，而非机械减少行数。
- 本轮成本：若重写进程层或桥接器，需要重验取消/退出/恢复及两端打包，直接影响当前交付；目前未发现必须因此阻塞首发的具体缺陷。
- **本轮只交付本文，不改生产代码、不加依赖、不构建。** 新候选仍按原固定提交构建。此文是静态方案，不是重新运行平台测试或第三方依赖安全审计的通过证明。

依据：仓库 `AGENTS.md`；`DEVELOPMENT.md` 当前用户裁定；上述源码；`crates/linewise-windows-process/README.md` 的所有权、恢复边界与既有验证记录。本次只读取这些本地资料，没有进行网络供应商研究。
