# 2026-10-26 集成候选构建与安装记录

候选源码固定为 `ca67c779c4be6fb57f8c72b0246c13a31466de6c`，产品版本 `1.0.2+5`（Windows安装器 `1.0.2.5`）。本记录只整理既有证据，没有重跑测试、模型或网络请求；当前Release保留，主源码仓库继续私有。

证据根目录（下称B）：`D:/Projects/Linewise-artifacts/working/linewise-v1.0.2-rc.3-20261026-01`。

## 两端正式构建

均使用正式入口 `lib/main.dart`，退出码0；源码构建头一致。时间按原始收条UTC记载，换算本地日期为2026-10-26。

| 平台 | 开始UTC → 结束UTC（2026-10-25） | 实际耗时 | 证据 |
| --- | --- | --- | --- |
| Windows | 21:42:10.635 → 22:02:37.812 | 1227.178秒，20分27.178秒 | B/windows-build-result.json、windows-build.log |
| Android | 22:21:52.952 → 22:53:44.642 | 1911.690秒，31分51.690秒 | B/android-build-result.json、android-build.log |

本轮复用已有定向测试（manifest `checks_skipped=true`，构建收条 `targeted_tests_reused=true`），未宣称重新运行全部测试；强制包内检查保持开启。Windows复用已验GPU worker，本轮未重新编译该worker。

| 成品（B/artifacts/） | 字节数 | SHA-256 |
| --- | ---: | --- |
| Linewise-geek-windows-x64-ca67c779.zip | 597179545 | `89697277c2efd9d1017abc2014233d53b1fd7c37e309e241c172327c3ad7d3d0` |
| Linewise-geek-windows-x64-ca67c779-setup.exe | 563162502 | `7196c9653c97d8dbd26d8257c2857e2b3baf4fa869a41677ec594df354126905` |
| Linewise-geek-android-ca67c779.apk | 145499874 | `cbbb164f8f0bbeb09da12d95c84a2e796a8c6ceeb933c5825701ac37fa5c9cb2` |

证据：B/artifacts/manifest-ca67c779-Windows.json、manifest-ca67c779-Android.json及Windows安装器同名.json；B/windows-package-verified.json另核对87个ZIP条目、正式组件和原生依赖。两端默认加载器验证通过。Android包内ORT 1.22.0的arm64-v8a/x86_64字节与notice检查通过，APK签名验证通过，仍为现有debug证书的候选包。

以上是构建、包内字节/加载器/签名检查，不能等同于Android真机CTC、神经推理或完整制课验收。

## Windows真实安装与模型准备

已安装到 `D:/Apps/Linewise`，`/TASKS=localmodels`。B/windows-install-result.json记录退出码0；安装日志本地08:25:08明确`Installation process succeeded`且无需重启。B/windows-installed-verified.json确认已安装exe、linewise_ffi.dll、data/app.so与此候选的摘要一致。root已完成正式安装启动检查；本记录不以这些安装字节检查代替制课结果。

安装器实际调用共享Rust准备服务，`D:/Apps/Linewise/omp-models.json`发布三项；日志按实际模型格式和摘要校验后记录ready：

| 模型 | 现场结果（本地时间） | 字节数 | SHA-256 |
| --- | --- | ---: | --- |
| Whisper base-q5_1 | 08:23:31 ready，复用已有正式AppData文件，managed=false，未复制权重 | 59707625 | `422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898` |
| 英文CTC | 08:24:51 ready，下载到D:/Apps/Linewise/models/linewise-ctc-ls960-v1/ | 377856217 | `00425739055e2357b9f76ddbaba10d5cb1232cbb6fb263390b084495cf456952` |
| Silero | 08:24:53 ready，下载到D:/Apps/Linewise/models/silero-vad-16k/ | 2327524 | `1a153a22f4509e292a94e67d6f9b85e8deb25b4988682b7e174c65279d8788e3` |

只读复核三文件存在且大小与清单一致，CTC/Silero的MIT许可与source.json齐全，无.part残留。此准备只做兼容格式/摘要检查，不进行模型推理；不将ready等同于真实课程对齐质量通过。

## 此刻尚未完成

- 三个服务组合的全课验证为 **0/3，尚未运行**；后续由root在同一workspace串行启动并补实际结果。本记录不作课程、播放、句界质量或费用请求成功推断。
- **Android安装结果待root补充**。构建成功与包内检查已确认，安装/启动及真机模型执行尚不在本记录验收范围。
- 这里只建立集成候选证据，不改PROGRESS勾选，不替换当前Release，不将主源码仓库公开。
