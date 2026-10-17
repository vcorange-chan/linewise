# 96e59923 自用候选包

固定源码：`96e59923e5fa1f97d9800f2bf631ac282d01e318`。这是本轮供验证的候选，六阶段仍为 **41/60（68.3%）**；完整流程、真实语义服务和人工试听尚未全部验收。

| 平台 | 文件 | 字节 | SHA256 |
| --- | --- | ---: | --- |
| Windows x64 | [ZIP](../../target/geek-release-source-01/target/geek-release/OMP-geek-windows-x64-96e59923.zip) | 37,615,402 | `3dc53c494712b2c8055fbccbbdce2ff389e67dda5026151140813a13e9715ccc` |
| Android | [APK](../../target/native-projection-source-01/target/geek-release/OMP-geek-android-96e59923.apk) | 88,432,521 | `f5197594c4cb45482d7576c2a66ca01a2c9e05d25d395aba92bc15744261ad2c` |

本轮修复生成桥接默认库名为 `UNKNOWN` 的缺陷；此前 e503/2cf 的显式 DLL 测试没有覆盖默认加载。新包的默认库名均与 Cargo 实际原生库名一致，发布前后检查通过。旧候选及失败记录保留，不能把旧包的文件检查解释成默认启动已通过。

Windows 新包 12 个 PE 的依赖检查通过，无 Debug CRT。包中 `linewise_ffi.dll` 与原 e503 实测库逐字节相同，137 项 Windows 生产输入及 19 项嵌入输入匹配，因此引用原一次命令的 23 项原生测试；本次没有重跑这 23 项。生产 `launch()` 的独立默认加载测试已实际通过，但完整可见窗口、系统选择器及干净电脑流程仍待验收。VC v14 x64 运行库及本地制课工具要求见 [安装指南](../../GEEK_QUICKSTART.md)。

Android 双 ABI、JNI 源身份、16 KiB、签名和包内文件检查通过；使用开发证书，发行身份尚未确认。新包已保数据更新，默认 Launcher 进入后显示已就绪，原资料库可以读取。后续实际默认界面取消旧任务后，94份原件、游标和链均保持；独立30秒任务真实重现无效时间段，1299B原件已保存，严格拒收且两个原生阶段/前台服务均退出。这是失败原件保全通过，不能写成整课成功。详见 [真机报告](../../crates/linewise-media/android/validation/android-failed-projection-default-20261018-02.json)。API 3 完整桥接仍在独立验证，不由安装成功推断通过。

构建证据：[Android](geek-candidate-96e59923-android-build.json)、[Windows](geek-candidate-96e59923-windows-build.json)。默认加载修复及客户端回归见 [修复记录](../default-loader-startup-fix-20261018-01.json)。媒体对应源/通知交付、长课性能、真实兼容 API 和人工试听仍待收口。

需要用户操作的步骤见 [醒后验收清单](../MANUAL_GEEK_ACCEPTANCE.md)。保持应用数据；旧任务绑定原输入/服务/处理版本，更新程序并不意味着旧任务可以切换新 recipe 继续。
