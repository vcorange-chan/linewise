# a1ef6130 自用测试候选

固定源码 `a1ef6130af1133e3d07b65122228e9559abb3347`，包含设置异步读取、旧密钥回填隔离、显式暂停恢复及重启后取消/FIFO修复。

| 平台 | 文件 | 当前已验证范围 |
|---|---|---|
| Android arm64 + x86_64 | [APK](../../target/geek-client-source-01/target/geek-release/OMP-geek-android-a1ef6130.apk) | 构建、三项静态、保数据安装及默认启动通过；VTT系统MIME灰置阻塞导入 |
| Windows x64 | 同源构建中，原会话72051 | 不复用旧35a候选结果 |

Android APK 130,258,072 字节，SHA256 `ac040af531fc2b9b883e0b7d3eb0bfc7d2ebe79a869dd8703a917b04b3697f5e`。原构建60052、静态检查12313均实际退出0；946个源码输入、3832个既有文件不变。双ABI/18原生库、ELF与ZIP16KiB、默认库名/AOT、Whisper JNI及官方ORT成员、26文件通知与原开发签名均已核对。

证据：[合并结果](../android-client-candidate-static-20261018-01.json)、[基础检查](../android-client-baseline-static-20261018-01.json)、[ORT检查](../android-client-ort-static-20261018-01.json)、[通知检查](../android-client-notice-static-20261018-01.json)。这些结果只覆盖构建及包内容，不替代安装、真实服务制课、实际模型、播放或性能验收。媒体来源材料8项缺口及开发签名状态保留，未宣称公开分发准备完成。

实机部分结果见 [安装/启动及VTT失败](../android-client-device-smoke-20261018-01.json)：新APK实际SHA匹配，默认界面已就绪，旧课可见。文件存在且已刷新系统索引；VTT被系统标为通用二进制时仍不能从当前筛选器选中，须下一修复候选复验，当前不要求用户反复尝试。按[人工清单](../MANUAL_GEEK_ACCEPTANCE.md)的完整制课、播放、听写及重启验收仍待执行。总进度仍 **41/60＝68.3%**。
