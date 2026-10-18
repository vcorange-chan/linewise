# a1ef6130 自用测试候选

固定源码 `a1ef6130af1133e3d07b65122228e9559abb3347`，包含设置异步读取、旧密钥回填隔离、显式暂停恢复及重启后取消/FIFO修复。

| 平台 | 文件 | 当前已验证范围 |
|---|---|---|
| Android arm64 + x86_64 | [APK](../../target/geek-client-source-01/target/geek-release/OMP-geek-android-a1ef6130.apk) | 构建、三项静态、保数据安装及默认启动通过；VTT系统MIME灰置阻塞导入 |
| Windows x64 | [ZIP](../../target/geek-client-source-01/target/geek-release/OMP-geek-windows-x64-a1ef6130.zip) | 同源构建、静态检查、24项原生契约及1项默认库名启动通过；不是完整GUI或真实模型验收 |

Android APK 130,258,072 字节，SHA256 `ac040af531fc2b9b883e0b7d3eb0bfc7d2ebe79a869dd8703a917b04b3697f5e`。原构建60052、静态检查12313均实际退出0；946个源码输入、3832个既有文件不变。双ABI/18原生库、ELF与ZIP16KiB、默认库名/AOT、Whisper JNI及官方ORT成员、26文件通知与原开发签名均已核对。

证据：[合并结果](../android-client-candidate-static-20261018-01.json)、[基础检查](../android-client-baseline-static-20261018-01.json)、[ORT检查](../android-client-ort-static-20261018-01.json)、[通知检查](../android-client-notice-static-20261018-01.json)。这些结果只覆盖构建及包内容，不替代安装、真实服务制课、实际模型、播放或性能验收。媒体来源材料8项缺口及开发签名状态保留，未宣称公开分发准备完成。

Windows ZIP 为 37,852,310 字节，SHA256 `1a0c8a15ffb2975282ab431a6e4a2722cdeced52df30f798545a9a16c48b91c0`。原构建72051、同源headless构建70725、静态及原生验证87770均实际退出0。新ZIP内 `linewise_ffi.dll` 为10,615,296字节，SHA256 `9fa782d2a7d12c89ade4e3b18da50e0211d9e1c9ffa5af8e8bf542ea7041d298`；同源 `linewise-headless.exe` 为9,990,144字节，SHA256 `fd819c5e5a0d588b10d78bad90147561c45cbe8d6823b0e69d4dc450fbdce379`。

Windows证据：[静态收条](../windows-client-candidate-static-20261018-01.json)、[原生及默认加载收条](../windows-client-native-contract-20261018-01.json)。实际结果为24项原生契约＋1项默认库名启动，0失败、0跳过，22个新隔离数据库；946源及3832个保全文件不变。这是新包实际测试，不是移记旧35a结果。语义回复为明确的本机HTTP夹具，保存的识别原件／PCM／模型仅作身份与导入输入；未执行模型推理、真实外部服务、可见EXE完整操作、播放器输出或人工试听，也不代表干净电脑通过。

实机部分结果见 [安装/启动及VTT失败](../android-client-device-smoke-20261018-01.json)：新APK实际SHA匹配，默认界面已就绪，旧课可见。文件存在且已刷新系统索引；VTT被系统标为通用二进制时仍不能从当前筛选器选中，须下一修复候选复验，当前不要求用户反复尝试。按[人工清单](../MANUAL_GEEK_ACCEPTANCE.md)的完整制课、播放、听写及重启验收仍待执行。总进度仍 **41/60＝68.3%**。

最新用户反馈为：Android保存后冷启动，API配置全空，且未见保存成功提示。保存反馈与持久化边界正在排查，不能继续称配置已经确认重启保留。MIME修复固定源 `0fa2526528bf1f4dee7cd8916db4d47a4f19fb15` 的新Android包仍由原会话72742构建，尚未安装；源码控制通过不等于本机选择器已复验通过。
