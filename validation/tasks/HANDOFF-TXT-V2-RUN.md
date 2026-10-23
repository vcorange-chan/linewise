# 模块任务：运行一份已准备的自然TXT句级对齐

状态：待资源条件满足，不是立即无条件运行。只需本卡及下列3份小JSON，不读全项目。

- 工作树：D:/Projects/Linewise-ctc-boundary-20261024
- 分支：codex/ctc-sentence-boundary-20261024；固定源码698fb7520e013537acc3b274fa5254be8e086507。
- 目标：走已有生产入口完成一次真实25秒课堂TXT对齐，准确报告课程/全文阅读稿/覆盖；不写新算法。
- 只写该树target/natural-txt-v2-20261024-01/。不得改业务源码、重编安装包、重跑Whisper、调用云API、合并或发布。
- 必读：该私例的preflight.json、runtime-identity.json、resource-preflight.json。请求UUID与脚本已保存，不能生成新的。
- 执行程序已由该SHA编译并放私例bin；没有启动模型。曾因可用内存2.55GiB<3.5GiB而预检退出3，无数据库、无推理。
- 先检查first.execution.json与state.sqlite：若已有，先交回原结果，不重新发推理。
- 默认可用内存须≥3.5GiB。主代理已向用户询问本轮25秒/单CTC后单Silero的低内存例外，当前仍待明确答复；不能拿旧批准或超时当同意。

满足资源条件后的命令（PowerShell）：

    & 'C:/Users/1/Documents/OMP/working/windows-offline-20261022/run-natural-txt-v2-20261024.ps1'

只有用户明确批准上述本轮例外，才可加 -AllowThisLowMemoryExperiment。该开发脚本核原输入/二进制SHA、阻止重复执行、记录OS退出和采样内存，不是用户运行依赖。

完成标准：检查first.stdout.jsonl三条JSON-RPC真实结果；OS退出0不等于业务成功。分别报告任务state、结果material_id、完整原稿及source_coverage、精确句/粗块/未决数量、错误原码。此卡不代签播放或人工听感。

交回：执行/输出/内存记录的路径+退出码+上述摘要；遇错只给首个精确错误和必要相关文件位置，不扫仓库自行扩大修复。由主代理决定后续修复、播放器验证和合并。