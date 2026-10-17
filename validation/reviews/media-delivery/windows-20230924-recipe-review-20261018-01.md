# Windows 2023-09-24 播放库：固定构建来源追查

2026-10-18，Codex。结论是**进一步定位了 FFmpeg 上游版本，但尚未取得与该产物闭合的历史构建配方及静态依赖 commit**。不据此判断许可交付通过。

原二进制对应、哈希及配置字符串复用既有 `e503f615-packaged-inventory-20261018-01.json`、`e503f615-build-strings-20261018-01.json`，不重新制作一份库存。新增机器可核记录见同名 JSON，33 份官方文本/公开 API 快照保存在 `target/media-windows-recipe-20261018-01/`；固定源码文件额外按 Git blob SHA1 校验内容，另留 SHA256。

## 确认到哪里

| 对象 | 实际证据 | 结论边界 |
| --- | --- | --- |
| 官方发布日期/产物 | [固定发布页](https://github.com/media-kit/libmpv-win32-video-build/releases/tag/2023-09-24)及公开 API：开发档案创建于 2023-09-24T07:51:52Z，最后更新于 07:51:53Z；发布正文指向 mpv `652a1dd90711839acdccc08004056d25514ef2d8` | 本轮不下载或替换档案；沿用原库存的档案→DLL对应 |
| 发布 tag 的真实树 | tag commit 为 `1bcaec8512fde263befaf47432ac59302b56a66d`，目标分支是 `version`；[递归树](https://api.github.com/repos/media-kit/libmpv-win32-video-build/git/trees/1bcaec8512fde263befaf47432ac59302b56a66d?recursive=1)明确 `truncated=false`，只有 11 字节 `version` 文件 | 这个 tag 不是构建源码快照，不能从它推出依赖 commit |
| FFmpeg 版本 | 在原已盘点 DLL 的 offset 25802192 静态读到独立 ASCII 串 `n6.0`；[官方 n6.0](https://api.github.com/repos/FFmpeg/FFmpeg/commits/n6.0)解析到 `ea3d24bbe3c58b171e55fe2151fc7ffaca3ab3d2`，提交日期 2023-02-25 | 固定的是上游版本标签的含义，不代表实际库没有补丁，也不代表所有静态依赖已取得 |

## 为什么没有用“附近的 master”补全版本

按发布时刻检索**当前可达** master 历史，最近提交为 `f5a6f879c9b8bef6a73e52c8c0f35e51636c96e5`（2023-09-24T00:43:57Z）。但其[FFmpeg 配方](https://raw.githubusercontent.com/media-kit/libmpv-win32-video-build/f5a6f879c9b8bef6a73e52c8c0f35e51636c96e5/packages/ffmpeg.cmake)没有 `GIT_TAG`，且启用了 GPL/nonfree；原 DLL 配置明确禁用了这两项。该提交 workflow 使用 `build_x86_64`，原库内嵌前缀却含 `mpv-winbuild-cmake/build64`。它不能直接当作该 DLL 的构建配方。

workflow 还允许运行外部传入的 custom command、恢复源码/工具链缓存并更新 git/submodule；本轮没有拿到当次运行参数、checked-out SHA 或构建日志。日期接近不能替代这些事实。官方 Actions API 对 2023-09-23 至 25 的查询当前返回 0 条；这只说明此刻没有取到记录，不能写成“当年没有执行过构建”。

另有[后续固定提交 b13bb9c](https://github.com/media-kit/libmpv-win32-video-build/commit/b13bb9c702a7897b107cb054e95fef038e0da80b)（2024-02-27）：它的 FFmpeg 配方确实 pin 到上述 n6.0 commit，并使用了与原库方向一致的许可开关。但它**晚于原产物五个月**，配置和源状态也未与原库证明一致，仍只能作为候选。

该后续树列出了 `ffmpeg-dash-base-url-escape.patch`、`ffmpeg-fix-hls-mp4-seek.patch`。两份实际文本和 Git blob 身份已保存，但不能把这两份后续补丁追认为 2023 年产物的补丁集合。其 mpv 本身仍是没有固定 `GIT_TAG` 的 git 来源。

抽样核查同一后续树中的 mbedtls、dav1d、libass、libplacebo、freetype2、libjxl 配方：mbedtls/libjxl 使用 master/main，另四项没有显式 tag；这些声明均不能提供原产物的精确 commit。其他未逐一闭合的静态依赖继续记未知。原配置还同时含先启用、后禁用 libmfx 的参数；不能把“启用字样列表”直接当作完整随包库清单。

## 外部仍缺什么

- 当次产物的 producer workflow/source commit、完整构建参数及 custom command/配方覆盖内容。
- 实际 n6.0 补丁集合、生成的配置头和 configure 结果，能对应原开发档案内 DLL。
- 静态依赖及 submodule 的**实际 checkout commit**、应用的补丁字节，以及最终链接/对应源码清单。当前 master/main 或按日期推测的版本均不替代。

取得这些信息后，才能据实际组件准备随包通知、版权和对应源码取得说明，并补交付检查。现有档案中的头文件也应与 DLL 分别纳入，不把插件自身 MIT 许可或单个 `gpl=false` 开关视作完整答案。

本轮仅公开官方文本/API和本地档案静态读取；没有执行播放库、模型、SDK/设备操作、构建、二进制下载、服务、凭据访问或生产/发布脚本修改。新增文件尚未 Git，交根代理复核。
