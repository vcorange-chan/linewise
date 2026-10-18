# Windows 共用安装壳准备

日期：2026-10-19。范围：只读盘点与最小安装壳方案；未编译、安装、下载工具或启动产品。不是可分发安装包验收。

## 初始本机盘点（后续已补齐工具）

已分别用普通和 `require_escalated` 执行只读检查，避免把沙箱目录视图当成工具不存在的依据：

- `Get-Command makensis.exe / ISCC.exe / candle.exe / light.exe / wix.exe` 均未找到。
- 明确检查 Program Files / Program Files (x86) 的 NSIS、Inno Setup 6/7、WiX 3.11/3.14 常见可执行路径，均不存在；这两个目录一级也无 NSIS/Inno/WiX 安装目录。
- 找到 `C:\Program Files\dotnet\dotnet.exe`，但没有找到 WiX 工具；不能据此称有安装器编译能力。
- 未扫描全盘；结论限上述实际查找范围。没有运行安装器、dotnet 或包管理器，没有改系统配置。

## 最省改动方案

使用一份 Inno Setup `.iss` 薄壳，后续由已安装的 `ISCC.exe` 编译成标准安装 EXE。极客版与商业版只传构建参数：`ProductFlavor`、`ProductName`、稳定 `AppId`、`Version`、已经过发布守门的 `PayloadDir`、`OutputDir`。不复制安装探测规则，不另造自解压程序或第二套依赖安装器。

安装阶段安排：

1. 展示标准目录和安装页面，默认当前用户安装目录；不要求管理员权限的配置采用 `PrivilegesRequired=lowest`。安装范围最终按安装助手支持的目标确定。
2. `PrepareToInstall` 从安装包临时提取 `omp-setup.exe` 和它所需的工具载荷，调用助手，等待真实退出。助手复用现有工具、从受信载荷补缺并发布 `omp-runtime.json`；壳不检查 PATH、查注册表、启动 FFmpeg 或自行判断工具版本。
3. 仅助手退出码为 0 时继续复制正式 App、Rust DLL、原生 Whisper worker、ORT DLL 和通知文件并创建快捷方式/卸载入口。助手非零或无法启动则返回可见错误，停在安装准备页，不显示安装成功。不自动关闭用户现有 App。
4. 正式运行阶段读取已安装结果。安装壳不启动模型、调用云 API、要求 Python，也不在安装完成后自动启动 App。
5. 卸载清理由安装器登记的产品文件；不新增删除用户课程、原件、数据库、模型或凭据的动作。

`PrepareToInstall` 可能被再次调用，助手须以已有真实安装结果复用；壳不能仅缓存一次失败/成功布尔值来跳过助手状态。安装助手CLI现固定为`omp-setup.exe --install-root <path> --payload-root <path>`，0表示完整发布依赖路径，非零阻止安装。壳使用PrepareToInstall真实等待退出，不使用忽略结果的[Run]。

## 薄脚本结构

```text
[Setup]     仅产品参数、目录、架构、标准卸载信息
[Files]     已验 payload；临时 helper/工具载荷标记 dontcopy
[Icons]     指向实际产品 EXE
[Code]      PrepareToInstall：ExtractTemporaryFiles → Exec(ewWaitUntilTerminated)
            启动失败/非零：返回助手错误说明；0：返回空字符串
```

后续已补齐官方签名有效的Inno Setup 6.7.3开发编译器，放在target/installer-compiler-20261019-01/compiler。单份.iss、构建包装和Rust助手已经实现，脚本解析及Rust模块回归通过；实际安装EXE编译/安装/升级/失败提示/卸载保留数据仍待固定包验证。当前默认云包只要求App、安装助手和FFmpeg/FFprobe；Whisper/ORT为可选载荷，不阻挡本轮。

## 官方依据

- [事件函数及 PrepareToInstall](https://jrsoftware.org/ishelp/topic_scriptevents.htm)：此钩子用于安装前提依赖，非空返回值阻止继续。
- [Exec](https://jrsoftware.org/ishelp/topic_isxfunc_exec.htm)：等待结束后检查子进程退出码，启动失败与子进程非零分别处理。
- [安装顺序](https://jrsoftware.org/ishelp/topic_installorder.htm)：不要把依赖失败留在已经完成正式安装的阶段，再假定能可靠回滚。
- [当前用户权限模式](https://jrsoftware.org/ishelp/topic_setup_privilegesrequired.htm)：`lowest` 不请求提权。

未改 Rust/CTC 冻结源码、现有发布主脚本或任何旧安装包。
