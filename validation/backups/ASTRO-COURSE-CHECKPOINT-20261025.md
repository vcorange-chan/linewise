# AstroTutorial 制课可回退基线 — 2026-10-25

用户要求：在改成文字联合批请求之前，备份已经实际跑通的制课流程，并同步 GitHub。仓库继续保持私有，不更新已有 v1.0.0 Release。

## 固定点与证据

| 用途 | 源码提交 | 备份引用 | 实际验收范围 |
| --- | --- | --- | --- |
| 完整制课基线 | `4646bb5585c05b4cbf4f27c52dd41e3ab7e7148c` | 分支 `backup/astro-course-complete-20261025`；标签 `checkpoint-astro-course-complete-20261025` | 原始76:47视频由正常GUI导入，GPU Whisper、DeepSeek主处理，完成8/8批、717学习单元、716译文；经过修复和显式恢复，保留局部降级；当轮Kimi实际0调用 |
| 冷重开播放修复 | `2e3f0d3bfc61a1574f4fb47971009057e8e68231` | 标签 `checkpoint-astro-playback-fixed-20261025` | 实际重开上述课程并复测末句播放，无新增模型请求；不等于这次源码又重新完成一遍整课制作 |
| 联合批请求开发前快照 | 产品代码截至 `7bc37a89c03ca37b9dfc5e7e1874849fd9a1392e`；随后仅补本备份记录 | 标签 `checkpoint-before-batch-text-20261025`，最新开发代码同步 `master` | 包含已定向验证的账号共用调度、句级核对回退、设置与实验记录；Kimi主处理新实验仍在运行，不标为整课完成 |

完整制课证据：`validation/astro-whisper-full-course-gui-20261025-01.json`。播放修复证据：`validation/native-cold-position-gui-2e3f0d3-20261025-01.json`。计时基线：`validation/astro-model-role-timing-a-20261025-01.json`。

上述是固定源码、实际开发GUI和课程证据；不是新安装包或人工听感全通过。完整制课旧基线存在冷重播定位缺陷，由后续播放固定点单独提供修复。原件、局部质量标记和缺失的1条译文均保留，不把局部降级写成所有增强通过。

## 本机补充备份

目录：`C:/Users/1/Documents/OMP/backups/linewise-astro-course-20261025/`。

- Git bundle 保存提交和引用；只需按该目录收条选择固定标签恢复。
- `uncommitted-working-tree.patch` 单独保留未验证的Windows任务栏图标修改及其他原有工作区差异，不混入已跑通标签。
- `completed-astro.sqlite` 使用SQLite备份接口保存已经完成的A课程数据。原媒体、ASR原件和模型仍保留在原目录；此数据库副本不是包含全部媒体的便携课程包。
- 本地摘要收条记录上述文件及固定版本。课程数据库、补丁备份、API密钥和实验运行日志不上传GitHub。

正在运行的新Kimi实验不停止、不改任务状态、不更换其固定二进制。后续联合批请求使用新身份和独立验证，不迁移本备份标签。
