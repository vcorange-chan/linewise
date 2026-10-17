# Android v1.1.7：固定补丁与静态依赖来源补证

2026-10-18。这里只读追查已盘点的两份 JAR / `libmpv.so`，不重复建立候选库存，不修改包、缓存或构建输入。详细 URL、文本 SHA256、18 份构建文本的 Git blob 核对及 ELF 静态观察见[同名 JSON](android-v1.1.7-recipe-review-20261018-01.json)。未构建、运行播放库、使用 SDK/ADB 或执行模型；本报告不是许可交付通过结论。

## 新证据改变了什么

固定构建源为 [fe8c3ac1a91c09aa6fb1deccbc833f1bafa54768](https://github.com/media-kit/libmpv-android-video-build/tree/fe8c3ac1a91c09aa6fb1deccbc833f1bafa54768)。它的 default 脚本先下载、再应用补丁，之后选择 default FFmpeg 配方。对照固定 Git tree，补丁目录包含：

- [mpv JavaVM 补丁](https://github.com/media-kit/libmpv-android-video-build/blob/fe8c3ac1a91c09aa6fb1deccbc833f1bafa54768/buildscripts/patches/mpv/mpv_lavc_set_java_vm.patch)：给 libmpv 增加公开函数，由它调用静态链接 FFmpeg 的 JNI 环境注册函数。
- [FFmpeg DASH 补丁](https://github.com/media-kit/libmpv-android-video-build/blob/fe8c3ac1a91c09aa6fb1deccbc833f1bafa54768/buildscripts/patches/ffmpeg/dash_base_url_escape.patch)：在替换 BaseURL XML 内容之前处理特殊字符。
- [FFmpeg HLS 补丁](https://github.com/media-kit/libmpv-android-video-build/blob/fe8c3ac1a91c09aa6fb1deccbc833f1bafa54768/buildscripts/patches/ffmpeg/hls_mp4_seek.patch)：seek 时清除当前初始化段标记，以便重新读取 MP4 初始化段。

两份实际库的动态符号表均定义了新增的 `mpv_lavc_set_java_vm`。这与 mpv 的 `dirty` 字符串及固定补丁配方吻合，足以要求后续源码说明保留这份补丁；**不能据此证明实际 dirty 差异仅此一份，也不能仅凭配方证明两个 FFmpeg 补丁已经进入实际机器码**。只提供未修改的 mpv/FFmpeg 上游标签会遗漏已知配方修改。

## 默认依赖：声明、实际代码存在与精确版本分开

[固定依赖表](https://github.com/media-kit/libmpv-android-video-build/blob/fe8c3ac1a91c09aa6fb1deccbc833f1bafa54768/buildscripts/include/depinfo.sh)的 default 路径为：mpv → FFmpeg / libass；FFmpeg → mbedtls / dav1d / libxml2；libass → FreeType / FriBidi / HarfBuzz。下载脚本还下载可选编码器仓库，不能把“下载过”当作“进入默认包”。

本轮按 ELF 结构解析两种 ABI 的已定义动态符号，找到了上述组件的实际函数；未执行函数。原本试查的 `fribidi_log2vis` 不存在，但实际存在另外 16 个 FriBidi 函数，因此单个便利函数缺失不能推出整个组件缺失。两份库的 `DT_NEEDED` 都只列 Android 系统库，不含这些第三方独立动态库；这与固定静态链接配方一致，仍不等于完整静态对象清单。

更强的二进制版本线索是：dav1d 保留 `1.2.0-0-g676a864`；libass 保留完整提交 `e8ad72accd3a84268275a9385beb701c9284e5b3`；FFmpeg 保留 `n6.0`。前两项与声明标签的当前解析对应，libass 为完整提交相等。其他组件的函数存在不能证明其精确 checkout。

| 组件 | 声明 ref 当前解析的固定上游提交 | 已归档的许可入口 |
| --- | --- | --- |
| mpv | `78d43740f52db817d98bcf24fb30a76ab6fa13ff` | [Copyright](https://github.com/mpv-player/mpv/blob/78d43740f52db817d98bcf24fb30a76ab6fa13ff/Copyright)、LICENSE.LGPL |
| FFmpeg n6.0 | `ea3d24bbe3c58b171e55fe2151fc7ffaca3ab3d2` | [LICENSE.md](https://github.com/FFmpeg/FFmpeg/blob/ea3d24bbe3c58b171e55fe2151fc7ffaca3ab3d2/LICENSE.md)、COPYING.LGPLv3、COPYING.GPLv3 |
| mbedtls v3.4.0 | `1873d3bfc2da771672bd8e7e8f41f57e0af77f33` | [LICENSE](https://github.com/Mbed-TLS/mbedtls/blob/1873d3bfc2da771672bd8e7e8f41f57e0af77f33/LICENSE) |
| dav1d 1.2.0 | `676a864a11af2c0522e1f992e770589543894686` | [COPYING](https://github.com/videolan/dav1d/blob/676a864a11af2c0522e1f992e770589543894686/COPYING) |
| libxml2 v2.10.3 | `f507d167f1755b7eaea09fb1a44d29aab828b6d1` | [Copyright](https://github.com/GNOME/libxml2/blob/f507d167f1755b7eaea09fb1a44d29aab828b6d1/Copyright) |
| FreeType VER-2-13-0 | `de8b92dd7ec634e9e2b25ef534c54a3537555c11` | [LICENSE.TXT](https://github.com/freetype/freetype/blob/de8b92dd7ec634e9e2b25ef534c54a3537555c11/LICENSE.TXT)、docs/FTL.TXT、docs/GPLv2.TXT |
| FriBidi v1.0.12 | `6428d8469e536bcbb6e12c7b79ba6659371c435a` | [COPYING](https://github.com/fribidi/fribidi/blob/6428d8469e536bcbb6e12c7b79ba6659371c435a/COPYING) |
| HarfBuzz 7.2.0 | `a321c4fee56b15247c10f9aa3db7e7ccb3b8173b` | [COPYING](https://github.com/harfbuzz/harfbuzz/blob/a321c4fee56b15247c10f9aa3db7e7ccb3b8173b/COPYING) |
| libass 0.17.1 | `e8ad72accd3a84268275a9385beb701c9284e5b3` | [COPYING](https://github.com/libass/libass/blob/e8ad72accd3a84268275a9385beb701c9284e5b3/COPYING) |

这张表是可重新取得的固定源码/许可指针，不冒充 producer 实际 checkout 清单。mpv 的 LGPL 构建选项不能替代对 FFmpeg version3/LGPL3 和其他静态库的核对。FreeType 的顶层文本给出替代许可，并另指内部 zlib、BDF/PCF 和 HarfBuzz 等例外；本报告没有擅自替发行方案选择许可，也没有把一个顶层 COPYING 当成全部文件通知。

## 下一步最小交付动作与仍缺的外部证据

1. 后续补 Android 来源说明时，保存固定 mpv/FFmpeg 基线、上述三份原始补丁及构建配方身份；通知覆盖实际默认依赖，而非仅 Flutter 插件 MIT。按所选交付方案整理相应源码、构建/重新链接材料，不能只列主页链接就宣布完成。
2. 向 producer 补齐实际 checkout、完整 dirty diff、生成的配置/功能清单、静态对象/链接清单和产物关联记录。这决定自动检测的传递依赖及逐文件通知范围；现有公开配方不能补出这些事实。
3. 实际编译工具链仍未知：依赖表声明 NDK 25.2.9519653，bundle 脚本的 strip 路径却指向 27.3.13750724。不能从任一路径倒推真实编译器。此处仅记录差异，不改缓存或升级工具链。
4. 形成正式通知/源码材料后，再在共用打包检查中验证“补丁缺失、来源摘要被改、必要通知遗漏”会拒绝发行。本轮没有修改打包规则，更没有将旧候选的媒体交付风险标为通过。

所有源文本仅新增在专用 `target/android-mpv-source-evidence-01` 中；两份 JAR 读取前后 SHA 相同。没有下载新的二进制、替换播放库或执行 Git 提交。
